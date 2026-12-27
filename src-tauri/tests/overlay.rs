//! T-057: the overlay window on tauri's real Wry runtime (WebView2), driven from a
//! libtest thread. Windows CI only (decision #5). Acceptance 1 and 2 (shell half);
//! analysis red-test table rows 2, 3 and 4.
//!
//! The harness is `tests/lifecycle.rs`'s (T-052), repeated here because each test
//! file is its own crate:
//! - the loop runs with `Builder::any_thread` and `App::run_return`, never `run`
//!   (`run` ends in `process::exit`); the single-instance plugin is never registered;
//! - each test builds its own app with `build_app` (so the overlay thread and the
//!   tray are the ones `run()` gets) and calls `voicen_lib::on_run_event` from the
//!   loop callback; a driver thread, started on `Ready`, acts and reports; the test
//!   asserts after `run_return` returned;
//! - the loop is only ended from inside a main-thread task (`end_loop`); a driver
//!   that panics (a loud runner precondition included) still ends the loop, and the
//!   test re-raises its message;
//! - a watchdog ends the exe non-zero, with the test's name, if a loop never
//!   returns; the tests are serialised (one WebView2 profile, one foreground).
//!
//! The overlay is reached only the way `run()` reaches it: through
//! `dictation::ShellIndicator::new(app)`, the session's `Indicator`. Every fact is a
//! raw Win32 value (F-003): `IsWindowVisible`, `GWL_EXSTYLE`, `GetForegroundWindow`,
//! the target window's own messages. An overlay build or show is decided through the
//! overlay thread's receipt (`overlay::settled`, a hang bound only; T-173), the facts
//! read after it; every other wait polls against a Windows-sized budget (F-005; runner
//! run B showed ~1 s scheduling gaps).
//!
//! Runner capabilities (`docs/decisions/windows-ci-runner.md`): the target window is
//! brought to the front through `win32_support::bring_to_front` (fact
//! `foreground_again`, re-measured by the probe step of the same job; `sendinput`
//! ok in runs A and B), which asserts it loudly, so "the target stays in front"
//! never passes vacuously.
//!
//! The app identifier is a test one; each test has its own `TempDir`; no keys.
//!
//! T-067 (decisions #86; `docs/decisions/overlay.md` §3): the overlay is
//! click-through (`WS_EX_TRANSPARENT | WS_EX_LAYERED`), out of Alt+Tab
//! (`WS_EX_TOOLWINDOW`, no `WS_EX_APPWINDOW`, unowned top-level) and shown without
//! activation. `Facts` carries these bits, so every overlay test checks the shape of
//! every window it sees ([`shape_errors`]). The two T-067 tests that read the screen
//! serve a test page (`DrawnPage`: an opaque body of [`PAGE_RGB`]) instead of the
//! empty `noop_assets`, so "drawn" and "the click passes through painted content"
//! are facts about pixels the WebView really painted.
#![cfg(windows)]

mod helper_windows;
mod timing_support;
mod win32_support;

use std::any::Any;
use std::borrow::Cow;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tauri::test::{mock_context, noop_assets};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{App, AppHandle, Assets, Context, Manager, RunEvent, WindowEvent, Wry};
use timing_support::{eventually, eventually_tight, holds_for, measure, now, HANG};
use voicen_core::diag::Log;
use voicen_core::i18n;
use voicen_core::local_models::catalog::MODELS;
use voicen_core::local_models::service::LocalModels;
use voicen_core::local_models::store::ModelStore;
use voicen_core::platform::Indicator;
use voicen_core::recording::OverlayState;
use voicen_core::secrets::{CredentialStore, FakeCredentialStore};
use voicen_core::settings::LoadOutcome;
use voicen_core::test_support::local_models::FakeDisk;
use voicen_core::test_support::TempDir;
use voicen_core::timeouts::Timeouts;
use voicen_lib::dictation::ShellIndicator;
use voicen_lib::overlay::Settled;
use voicen_lib::settings_ipc::load_settings;
use win32_support::{class_of, foreground, Shape, TestWindow};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetDC, GetPixel, GetSysColor, ReleaseDC, CLR_INVALID, COLOR_WINDOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, SetWindowPos, ShowWindow, WindowFromPoint,
    GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, WS_CAPTION,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};

/// The overlay window's label (spec 001 contracts/ipc.md: the page at `/overlay`
/// in the window labelled `overlay`).
const LABEL: &str = "overlay";

/// A test identifier: WebView2's profile goes under it, not under the release one.
const IDENTIFIER: &str = "dev.voicen.test.overlay";

/// How long the driver waits on a channel for a main-thread task or for the driver's report
/// after the loop returned (Windows-sized, F-005). The overlay's removal (a handle gone, the
/// label freed) is an `eventually` up to `timing_support::HANG` (T-201). It is not sized for,
/// and must not be raised for, a cold WebView2 build (T-173, os-answer-deadline-race): an
/// overlay build is decided through the overlay's receipt in `shown`.
const BUDGET: Duration = Duration::from_secs(20);

/// A hang bound, not a budget (T-173): how long the overlay's receipt may take. It only
/// ends a build that never finishes; it must exceed a cold WebView2 build (about 40 s
/// seen, F-019) and stay below `WATCHDOG`.
const OVERLAY_HANG: Duration = Duration::from_secs(120);

/// How long a state is watched after it showed, so a late activation, a late
/// second window or a late `SW_SHOW` is seen (a bounded negative).
const SETTLE: Duration = Duration::from_secs(2);

/// How long a blocked main-thread task waits for its release.
const HOLD: Duration = Duration::from_secs(10);

/// The exe ends with code 3 if one test's loop has not returned by then.
const WATCHDOG: Duration = Duration::from_secs(240);

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends the exe with code 3 unless dropped within `WATCHDOG`.
struct Watchdog(Option<mpsc::Sender<()>>);

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.0.take();
    }
}

fn watchdog(test: &'static str) -> Watchdog {
    let (tx, rx) = mpsc::channel::<()>();
    thread::spawn(move || {
        if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(WATCHDOG) {
            timing_support::report(&format!(
                "overlay watchdog: `{test}`: the event loop did not return within \
                 {WATCHDOG:?}; ending the test exe"
            ));
            std::process::exit(3);
        }
    });
    Watchdog(Some(tx))
}

fn no_keys() -> Arc<dyn CredentialStore> {
    Arc::new(FakeCredentialStore::new())
}

fn idle_models() -> Arc<LocalModels> {
    let (models, cleanup) = LocalModels::open(
        TempDir::new().path().join("models"),
        FakeDisk::with_available(u64::MAX),
        Timeouts::default(),
        MODELS,
    );
    cleanup.expect("cleanup over a missing models dir");
    Arc::new(models)
}

/// The app's log under the test's own dir, so a failure can show what it logged.
fn test_log(dir: &Path) -> Arc<Log> {
    voicen_lib::diag::start(dir.join("logs"), Box::new(|_| {}))
}

/// The lines the app logged under `dir` so far (none when nothing was written).
fn logged(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("logs").join("voicen.log"))
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The app as `run()` builds it (`build_app`), on the real Wry runtime, on a loaded
/// settings.json (so `Ready` opens no settings window: the overlay is the only
/// window the test makes the app show).
fn wry_app(dir: &Path) -> (App<Wry>, LoadOutcome) {
    wry_app_with(dir, mock_context(noop_assets()))
}

/// The colour of the test page's body (`DrawnPage`): far from every system window
/// colour, so a pixel of it on screen is the overlay's paint and nothing else.
const PAGE_RGB: (u8, u8, u8) = (32, 160, 64);

/// T-067: an asset provider whose every `.html` key is one page with an opaque
/// [`PAGE_RGB`] body (tauri's resolver tries `/overlay`, then `/overlay.html`), so the
/// overlay window paints known pixels. The real pill page needs the built UI, which
/// the shell tests do not have.
struct DrawnPage;

impl DrawnPage {
    fn html() -> String {
        let (r, g, b) = PAGE_RGB;
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"></head>\
             <body style=\"margin:0;width:100vw;height:100vh;background:rgb({r},{g},{b})\">\
             </body></html>"
        )
    }
}

impl Assets<Wry> for DrawnPage {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        key.as_ref()
            .ends_with(".html")
            .then(|| Cow::Owned(DrawnPage::html().into_bytes()))
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// [`wry_app`] whose overlay page is [`DrawnPage`].
fn wry_app_drawn(dir: &Path) -> (App<Wry>, LoadOutcome) {
    wry_app_with(dir, mock_context(DrawnPage))
}

fn wry_app_with(dir: &Path, mut context: Context<Wry>) -> (App<Wry>, LoadOutcome) {
    let log = test_log(dir);
    let load = || {
        load_settings(
            dir.to_path_buf(),
            no_keys(),
            Arc::new(voicen_core::autostart::FakeAutostart::new()),
            Arc::new(ModelStore::new(dir.join("models"), MODELS)),
            None,
            &log,
        )
    };
    let (_, first) = load();
    assert!(
        matches!(first, LoadOutcome::FirstRun(_)),
        "premise: {first:?}"
    );
    let (service, outcome) = load();
    assert!(
        matches!(outcome, LoadOutcome::Loaded(_)),
        "premise: {outcome:?}"
    );
    context.config_mut().identifier = IDENTIFIER.to_string();
    let app = voicen_lib::build_app(
        tauri::Builder::default().any_thread(),
        context,
        service,
        idle_models(),
        log,
    )
    .expect("the Wry app builds");
    (app, outcome)
}

/// The text of a caught panic.
fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "a panic without a message".to_string())
}

/// Runs the loop with `on_run_event` (as `run()` does) and starts `driver` on its own
/// thread once `Ready` was handled. The driver's panic (a failed precondition
/// included) is caught, the loop is ended, and the test re-raises it. Returns
/// `run_return`'s code and the driver's report.
#[track_caller]
fn run_with_driver<T: Send + 'static>(
    app: App<Wry>,
    outcome: LoadOutcome,
    driver: impl FnOnce(AppHandle<Wry>) -> T + Send + 'static,
) -> (i32, T) {
    run_with_driver_hooked(app, outcome, |_, _| {}, driver)
}

/// [`run_with_driver`] whose run callback first hands every event to `hook`, on the main
/// thread, as tauri's own callback does it: for a window's `Destroyed` that is after
/// tauri freed the label and before the window's own listeners ran (T-224).
#[track_caller]
fn run_with_driver_hooked<T: Send + 'static>(
    app: App<Wry>,
    outcome: LoadOutcome,
    mut hook: impl FnMut(&AppHandle<Wry>, &RunEvent) + 'static,
    driver: impl FnOnce(AppHandle<Wry>) -> T + Send + 'static,
) -> (i32, T) {
    let (tx, rx) = mpsc::channel();
    let mut driver = Some(driver);
    let code = app.run_return(move |handle, event| {
        hook(handle, &event);
        let ready = matches!(event, RunEvent::Ready);
        voicen_lib::on_run_event(handle, event, &outcome, false);
        if ready {
            if let Some(driver) = driver.take() {
                let handle = handle.clone();
                let tx = tx.clone();
                thread::spawn(move || {
                    let result = panic::catch_unwind(AssertUnwindSafe(|| driver(handle.clone())));
                    let result = result.map_err(|p| panic_text(p.as_ref()));
                    end_loop(&handle, 0);
                    let _ = tx.send(result);
                });
            }
        }
    });
    match rx.recv_timeout(BUDGET) {
        Ok(Ok(report)) => (code, report),
        Ok(Err(message)) => panic!("{message}"),
        Err(err) => panic!("the driver sent no report ({err}); run_return code {code}"),
    }
}

/// Ends the loop with `code` from inside a main-thread task; on a loop that has
/// already ended the task is never run.
fn end_loop(handle: &AppHandle<Wry>, code: i32) {
    let inner = handle.clone();
    let _ = handle.run_on_main_thread(move || inner.exit(code));
}

/// What the driver saw of one published overlay state: the overlay thread's receipt and,
/// read once after it, whether the label's window is visible (T-173).
#[derive(Debug, Default, Clone, Copy)]
struct Shown {
    /// The receipt (`None`: not settled within `OVERLAY_HANG`, the build still running).
    receipt: Option<Settled>,
    /// The window labelled `overlay` was visible when the receipt came.
    visible: bool,
}

impl Shown {
    /// The thread settled on the state without a failed answer and the overlay is visible.
    fn ok(&self) -> bool {
        self.receipt.is_some_and(|r| !r.failed) && self.visible
    }
}

/// Whether the newest published state shows the overlay, decided through the overlay
/// thread's receipt (`overlay::settled`), never through a wall-clock ceiling on the
/// window build (T-173, os-answer-deadline-race): the thread stores it only after the
/// build (and its one `ShowWindow`) or the emit returned, so the window is read once,
/// then.
fn shown(handle: &AppHandle<Wry>) -> Shown {
    let (receipt, took) = measure(|| voicen_lib::overlay::settled(handle, OVERLAY_HANG));
    timing_support::report(&format!("overlay: receipt {receipt:?} after {took:?}"));
    Shown {
        receipt,
        visible: receipt.is_some() && overlay_hwnd(handle).is_some_and(is_visible),
    }
}

fn to_hwnd(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

/// The raw handle of the window labelled `overlay`, if tauri has one.
fn overlay_hwnd(handle: &AppHandle<Wry>) -> Option<isize> {
    handle
        .get_webview_window(LABEL)
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
}

fn is_window(raw: isize) -> bool {
    // SAFETY: IsWindow only checks the handle.
    unsafe { IsWindow(Some(to_hwnd(raw))) }.as_bool()
}

fn is_visible(raw: isize) -> bool {
    // SAFETY: IsWindowVisible only reads the window's style bit.
    unsafe { IsWindowVisible(to_hwnd(raw)) }.as_bool()
}

fn ex_style(raw: isize) -> u32 {
    // SAFETY: GetWindowLongPtrW reads the window's extended style; no message is sent.
    let value = unsafe { GetWindowLongPtrW(to_hwnd(raw), GWL_EXSTYLE) };
    value as u32
}

fn style(raw: isize) -> u32 {
    // SAFETY: GetWindowLongPtrW reads the window's style; no message is sent.
    let value = unsafe { GetWindowLongPtrW(to_hwnd(raw), GWL_STYLE) };
    value as u32
}

/// The raw facts of the overlay window at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Facts {
    hwnd: isize,
    visible: bool,
    noactivate: bool,
    topmost: bool,
    /// T-067: click-through needs both `WS_EX_TRANSPARENT` and `WS_EX_LAYERED`.
    transparent: bool,
    layered: bool,
    /// T-067: out of Alt+Tab: `WS_EX_TOOLWINDOW` set and `WS_EX_APPWINDOW` clear (an
    /// APPWINDOW tool window is listed again), unowned, top-level.
    toolwindow: bool,
    appwindow: bool,
    owned: bool,
    top_level: bool,
    /// T-247: tao sets `WS_CAPTION` on every top-level window; the shared overlay-class
    /// helper clears it (decisions #347), as it does for the call indicator.
    captioned: bool,
}

fn facts(raw: isize) -> Facts {
    let ex = ex_style(raw);
    let hwnd = to_hwnd(raw);
    Facts {
        hwnd: raw,
        visible: is_visible(raw),
        noactivate: ex & WS_EX_NOACTIVATE.0 != 0,
        topmost: ex & WS_EX_TOPMOST.0 != 0,
        transparent: ex & WS_EX_TRANSPARENT.0 != 0,
        layered: ex & WS_EX_LAYERED.0 != 0,
        toolwindow: ex & WS_EX_TOOLWINDOW.0 != 0,
        appwindow: ex & WS_EX_APPWINDOW.0 != 0,
        // SAFETY: both calls only read the window's relations; no message is sent.
        owned: unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.is_invalid()),
        top_level: unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd,
        captioned: style(raw) & WS_CAPTION.0 == WS_CAPTION.0,
    }
}

/// What a shown overlay window lacks of its required shape (T-057 invariant 3 and
/// T-067's invariant): non-activating, topmost, click-through, a tool window without
/// APPWINDOW, unowned and top-level. Empty when the shape is whole.
fn shape_errors(f: &Facts) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !f.noactivate {
        missing.push("no WS_EX_NOACTIVATE");
    }
    if !f.topmost {
        missing.push("no WS_EX_TOPMOST");
    }
    if !f.transparent {
        missing.push("no WS_EX_TRANSPARENT (not click-through)");
    }
    if !f.layered {
        missing.push("no WS_EX_LAYERED (not click-through)");
    }
    if !f.toolwindow {
        missing.push("no WS_EX_TOOLWINDOW (listed in Alt+Tab)");
    }
    if f.appwindow {
        missing.push("WS_EX_APPWINDOW set (listed in Alt+Tab and the taskbar)");
    }
    if f.owned {
        missing.push("owned (the install smoke and these tests count unowned windows only)");
    }
    if !f.top_level {
        missing.push("not top-level");
    }
    if f.captioned {
        missing.push("WS_CAPTION set (decorated; the shared helper clears it, T-247)");
    }
    missing
}

/// The screen rectangle of `raw` (physical pixels: tao makes the process
/// per-monitor DPI aware).
fn window_rect(raw: isize) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a writable local; a stale handle gives an error.
    unsafe { GetWindowRect(to_hwnd(raw), &mut rect) }
        .ok()
        .map(|()| rect)
}

fn centre(rect: &RECT) -> POINT {
    POINT {
        x: rect.left / 2 + rect.right / 2,
        y: rect.top / 2 + rect.bottom / 2,
    }
}

fn contains(rect: &RECT, p: POINT) -> bool {
    rect.left <= p.x && p.x < rect.right && rect.top <= p.y && p.y < rect.bottom
}

/// The top-level window a click at `p` would reach (`WindowFromPoint`, then its
/// `GA_ROOT`: the WebView2 child windows count as the overlay), with its class.
fn hit_root(p: POINT) -> (isize, String) {
    // SAFETY: any point; the result is a handle or null.
    let hit = unsafe { WindowFromPoint(p) };
    // SAFETY: GetAncestor only reads the window tree.
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    (root.0 as isize, class_of(root))
}

/// Moves `target` (without activating it or changing its z-order) so it covers
/// `over` with a margin: whatever is not the overlay at the overlay's area is then
/// the target.
fn cover(target: isize, over: &RECT) -> bool {
    const MARGIN: i32 = 40;
    // SAFETY: a live window of this process whose thread pumps; the flags keep the
    // activation and the z-order.
    unsafe {
        SetWindowPos(
            to_hwnd(target),
            None,
            over.left - MARGIN,
            over.top - MARGIN,
            over.right - over.left + 2 * MARGIN,
            over.bottom - over.top + 2 * MARGIN,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    }
    .is_ok()
}

/// The screen pixel at `p` as `(r, g, b)`; `None` when the screen cannot be read
/// (`CLR_INVALID`).
fn screen_pixel(p: POINT) -> Option<(u8, u8, u8)> {
    // SAFETY: the screen DC, released below on this thread.
    let dc = unsafe { GetDC(None) };
    // SAFETY: a DC from GetDC; any point (outside gives CLR_INVALID).
    let colour = unsafe { GetPixel(dc, p.x, p.y) };
    // SAFETY: the DC GetDC returned on this thread.
    unsafe { ReleaseDC(None, dc) };
    (colour.0 != CLR_INVALID).then(|| rgb(colour.0))
}

/// A COLORREF (`0x00BBGGRR`) as `(r, g, b)`.
fn rgb(colorref: u32) -> (u8, u8, u8) {
    let [r, g, b, _] = colorref.to_le_bytes();
    (r, g, b)
}

/// True when every channel of `a` is within `tolerance` of `b`'s.
fn near(a: (u8, u8, u8), b: (u8, u8, u8), tolerance: u8) -> bool {
    a.0.abs_diff(b.0) <= tolerance
        && a.1.abs_diff(b.1) <= tolerance
        && a.2.abs_diff(b.2) <= tolerance
}

/// The colour an EDIT window paints its empty client area with (the target).
fn window_colour() -> (u8, u8, u8) {
    // SAFETY: a valid system colour index.
    rgb(unsafe { GetSysColor(COLOR_WINDOW) })
}

/// Every visible, unowned, top-level window of this process but `except` and the
/// framework helper windows, decided by the install smoke's own rule
/// (`helper_windows::is_helper`: a visible-helper class of
/// `scripts/ci/helper-windows.txt` AND the four helper ex-style bits, T-065); tool
/// windows count.
fn shown_windows(except: &[isize]) -> Vec<(isize, String)> {
    unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut pid = 0u32;
        // SAFETY: `pid` is a writable local; the call only reads the window's owner.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        // SAFETY: both calls only read the window's state; no message is sent.
        let shown = pid == std::process::id()
            && unsafe { IsWindowVisible(hwnd) }.as_bool()
            && unsafe { GetWindow(hwnd, GW_OWNER) }.is_err();
        if shown {
            // SAFETY: `found` is the `Vec` that `shown_windows` passes, alive and not
            // otherwise touched for the whole `EnumWindows` call.
            unsafe { (*(found.0 as *mut Vec<isize>)).push(hwnd.0 as isize) };
        }
        BOOL::from(true)
    }
    let mut found: Vec<isize> = Vec::new();
    // SAFETY: the callback writes only to `found`, and only during this call.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut found as *mut Vec<isize> as isize),
        )
    }
    .expect("EnumWindows");
    found
        .into_iter()
        .filter(|raw| !except.contains(raw))
        .map(|raw| (raw, class_of(to_hwnd(raw))))
        .filter(|(raw, class)| !helper_windows::is_helper(class, ex_style(*raw)))
        .collect()
}

/// The sample count and every window other than the target seen in front (with
/// its class).
type Sampled = (u64, Vec<(isize, String)>);

/// Samples `GetForegroundWindow` every 5 ms on its own thread and keeps every sample
/// that was not `target` (with its class), until stopped.
struct ForegroundSampler {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Sampled>>,
}

impl ForegroundSampler {
    fn start(target: isize) -> ForegroundSampler {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut samples = 0u64;
            let mut away: Vec<(isize, String)> = Vec::new();
            while !stop_thread.load(Ordering::SeqCst) {
                let now = foreground();
                samples += 1;
                if now.0 as isize != target && !away.iter().any(|(h, _)| *h == now.0 as isize) {
                    away.push((now.0 as isize, class_of(now)));
                }
                thread::sleep(Duration::from_millis(5));
            }
            (samples, away)
        });
        ForegroundSampler {
            stop,
            thread: Some(thread),
        }
    }

    /// The number of samples and every window other than the target seen in front.
    fn stop(mut self) -> (u64, Vec<(isize, String)>) {
        self.stop.store(true, Ordering::SeqCst);
        self.thread
            .take()
            .map(|t| t.join().unwrap_or_default())
            .unwrap_or_default()
    }
}

impl Drop for ForegroundSampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn message() -> OverlayState {
    OverlayState::Message {
        id: i18n::NOTICE_NO_SPEECH,
        params: Vec::new(),
        until: now() + Duration::from_secs(3),
    }
}

/// Warning lines the app logged (any kind): an overlay build or emit failure is a
/// typed warning (analysis design), never silent.
fn warnings(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| l.contains("warning"))
        .cloned()
        .collect()
}

#[derive(Debug, Default)]
struct StateStep {
    state: &'static str,
    /// The receipt for the state and the overlay's visibility read after it (T-173).
    shown: Shown,
    facts: Facts,
    /// Every sample of the overlay's facts during `SETTLE` after it showed matched
    /// the first (still visible, same window, styles kept).
    stable: bool,
}

#[derive(Debug, Default)]
struct ShowReport {
    target: isize,
    steps: Vec<StateStep>,
    foreground_samples: u64,
    /// Windows other than the target that were in front while the overlay showed.
    foreground_away: Vec<(isize, String)>,
    /// The target's focus or activation losses while the overlay showed.
    focus_losses: Vec<(u32, usize)>,
    hidden_gone: bool,
    hidden_label_freed: bool,
    log: Vec<String>,
}

#[test]
fn recording_processing_and_message_show_the_overlay_while_the_target_keeps_the_foreground() {
    // Acceptance 1 (FR-04, NFR-03, spec 001 FR-008), invariants 2 and 3: with a target
    // window in front (asserted loudly by `front`), Recording, Processing and Message
    // published through the session's `Indicator` show one overlay window: visible,
    // WS_EX_NOACTIVATE and WS_EX_TOPMOST, the same window for all three (later states
    // are emits). The target stays the foreground window at every 5 ms sample and gets
    // no WM_KILLFOCUS / WA_INACTIVE / inactive WM_NCACTIVATE. Hidden destroys the
    // window: the handle is gone and tauri freed the label. Bite: `set_overlay` left a
    // no-op (no window), a window built without `focusable(false)` (no NOACTIVATE) or
    // with `focused(true)`, a `show()`/`set_focus()`/tao setter on the visible window
    // (SW_SHOW activates), a rebuild per state, or Hidden only hiding the window.
    let _serial = serial();
    let _watchdog = watchdog(
        "recording_processing_and_message_show_the_overlay_while_the_target_keeps_the_foreground",
    );
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());
    let logs_of = dir.path().to_path_buf();

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let target = TestWindow::open(Shape::TopLevel);
        target.front();
        let target_raw = target.hwnd().0 as isize;
        let losses_before = target.focus_losses().len();
        let sampler = ForegroundSampler::start(target_raw);
        let indicator = ShellIndicator::new(&handle);
        let mut report = ShowReport {
            target: target_raw,
            ..ShowReport::default()
        };
        for (name, state) in [
            ("Recording", OverlayState::Recording),
            ("Processing", OverlayState::Processing),
            ("Message", message()),
        ] {
            indicator.set_overlay(&state);
            let mut step = StateStep {
                state: name,
                ..StateStep::default()
            };
            step.shown = shown(&handle);
            if let Some(raw) = overlay_hwnd(&handle) {
                step.facts = facts(raw);
                let first = step.facts;
                step.stable = holds_for(SETTLE, || facts(raw) == first);
            }
            let stop = !step.shown.ok();
            report.steps.push(step);
            if stop {
                break;
            }
        }
        let (samples, away) = sampler.stop();
        report.foreground_samples = samples;
        report.foreground_away = away;
        report.focus_losses = target
            .focus_losses()
            .get(losses_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let last = report.steps.last().map(|s| s.facts.hwnd).unwrap_or(0);
        indicator.set_overlay(&OverlayState::Hidden);
        report.hidden_label_freed = eventually(|| handle.get_webview_window(LABEL).is_none());
        report.hidden_gone = last != 0 && eventually(|| !is_window(last));
        report.log = logged(&logs_of);
        report
    });

    let steps = &report.steps;
    for step in steps {
        assert!(
            step.shown.ok(),
            "{}: no visible `{LABEL}` window after the overlay receipt (`overlay::settled`, \
             hang bound {OVERLAY_HANG:?}; receipt None: still building) after set_overlay: \
             {:?}; the app's log: {:#?}; report: {report:#?}",
            step.state,
            step.shown,
            report.log
        );
        assert!(
            step.facts.noactivate,
            "{}: the overlay has no WS_EX_NOACTIVATE (GWL_EXSTYLE): {step:?}",
            step.state
        );
        assert!(
            step.facts.topmost,
            "{}: the overlay has no WS_EX_TOPMOST (GWL_EXSTYLE): {step:?}",
            step.state
        );
        // T-067: every shown state has the whole shape (click-through, out of
        // Alt+Tab); `stable` below then holds it for SETTLE.
        assert_eq!(
            shape_errors(&step.facts),
            Vec::<&str>::new(),
            "{}: the shown overlay lacks its shape: {step:?}",
            step.state
        );
        assert!(
            step.stable,
            "{}: within {SETTLE:?} after it showed the overlay changed (hidden, rebuilt or \
             its styles rewritten): {step:?}",
            step.state
        );
    }
    assert_eq!(steps.len(), 3, "states shown: {report:#?}");
    let first = steps[0].facts.hwnd;
    assert!(
        steps.iter().all(|s| s.facts.hwnd == first),
        "the overlay window was rebuilt between states (a later state must be an emit to \
         the live window): {steps:#?}"
    );
    assert!(
        report.foreground_samples > 0,
        "premise: the foreground sampler ran: {report:#?}"
    );
    assert!(
        report.foreground_away.is_empty(),
        "the target lost the foreground while the overlay showed; in front instead: {:?} \
         (target {:#x})",
        report.foreground_away,
        report.target
    );
    assert!(
        report.focus_losses.is_empty(),
        "the target got focus/activation-loss messages while the overlay showed \
         ((message, wParam): 0x8 WM_KILLFOCUS, 0x6 WM_ACTIVATE, 0x86 WM_NCACTIVATE): {:?}",
        report.focus_losses
    );
    assert!(
        report.hidden_gone && report.hidden_label_freed,
        "Hidden did not destroy the overlay within {HANG:?} (NFR-03: no window while \
         Hidden): {report:#?}"
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[derive(Debug, Default)]
struct RapidReport {
    /// The first Recording, decided through the receipt (T-173).
    first: Shown,
    /// Pauses between Hidden and Recording, in ms, in the order run.
    pauses_ms: Vec<u64>,
    /// The overlay after the rapid pairs, decided through the receipt (T-173).
    after_pairs: Shown,
    /// The old window was gone (`IsWindow` false) before the last Recording.
    old_gone_before_last: bool,
    /// The receipt for the last Recording.
    last: Shown,
    /// Exactly the label's window was shown when the last receipt came.
    one_at_receipt: bool,
    stayed_one: bool,
    shown: Vec<(isize, String)>,
    label_hwnd: Option<isize>,
    label_facts: Facts,
    new_warnings: Vec<String>,
    log: Vec<String>,
}

#[test]
fn hidden_then_recording_at_once_leaves_exactly_one_visible_overlay() {
    // Acceptance 2 (failure branch): a sub-0.3 s tap then a new press publishes
    // Recording -> Hidden -> Recording. `destroy()` is only posted and tauri frees the
    // label only on Destroyed (manager/window.rs:70-71), so a rebuild before it fails
    // with "label already exists". Run back to back with pauses from 0 to 400 ms, and
    // once more with Recording sent the moment the old handle is gone (before tauri
    // may have handled Destroyed). Afterwards exactly one visible overlay window
    // exists (the label's, WS_EX_NOACTIVATE), it stays one for `SETTLE`, and the app
    // logged no warning (a failed build is a typed warning). Bite: a build issued on
    // the state change instead of after Destroyed, a build error swallowed with no
    // rebuild (no window), or two windows.
    let _serial = serial();
    let _watchdog = watchdog("hidden_then_recording_at_once_leaves_exactly_one_visible_overlay");
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());
    let logs_of = dir.path().to_path_buf();

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let indicator = ShellIndicator::new(&handle);
        let mut report = RapidReport::default();
        indicator.set_overlay(&OverlayState::Recording);
        report.first = shown(&handle);
        if !report.first.ok() {
            report.log = logged(&logs_of);
            return report;
        }
        let warnings_before = warnings(&logged(&logs_of)).len();
        for pause in [0u64, 0, 1, 2, 5, 10, 20, 50, 100, 200, 400] {
            indicator.set_overlay(&OverlayState::Hidden);
            thread::sleep(Duration::from_millis(pause));
            indicator.set_overlay(&OverlayState::Recording);
            report.pauses_ms.push(pause);
        }
        // Once more, Recording the moment the old window's handle is gone.
        report.after_pairs = shown(&handle);
        if report.after_pairs.ok() {
            let old = overlay_hwnd(&handle).unwrap_or(0);
            indicator.set_overlay(&OverlayState::Hidden);
            report.old_gone_before_last = eventually_tight(|| !is_window(old));
            indicator.set_overlay(&OverlayState::Recording);
        }
        let one_visible = |handle: &AppHandle<Wry>| {
            let shown = shown_windows(&[]);
            shown.len() == 1 && overlay_hwnd(handle) == Some(shown[0].0)
        };
        report.last = shown(&handle);
        report.one_at_receipt = report.last.ok() && one_visible(&handle);
        report.stayed_one = report.one_at_receipt && holds_for(SETTLE, || one_visible(&handle));
        report.shown = shown_windows(&[]);
        report.label_hwnd = overlay_hwnd(&handle);
        report.label_facts = report.label_hwnd.map(facts).unwrap_or_default();
        let lines = logged(&logs_of);
        report.new_warnings = warnings(&lines)
            .get(warnings_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        report.log = lines;
        report
    });

    assert!(
        report.first.ok(),
        "Recording showed no visible `{LABEL}` window after the overlay receipt \
         (`overlay::settled`, hang bound {OVERLAY_HANG:?}; receipt None: still building) \
         (nothing to rebuild): {:?}; the app's log: {:#?}",
        report.first,
        report.log
    );
    assert!(
        report.after_pairs.ok(),
        "after the Hidden -> Recording pairs (pauses {:?} ms) no visible `{LABEL}` window \
         came with the overlay receipt (hang bound {OVERLAY_HANG:?}): {:?}; the app's log: \
         {:#?}",
        report.pauses_ms,
        report.after_pairs,
        report.log
    );
    assert!(
        report.old_gone_before_last,
        "premise: Hidden did not destroy the overlay within {HANG:?}: {report:#?}"
    );
    assert!(
        report.one_at_receipt && report.stayed_one,
        "after Hidden then Recording at once (pauses {:?} ms) the shown windows of the \
         process are {:?} (want exactly the `{LABEL}` window {:?} when the overlay \
         receipt came, and for {SETTLE:?} after; receipt: {:?}); the app's log: {:#?}",
        report.pauses_ms,
        report.shown,
        report.label_hwnd,
        report.last,
        report.log
    );
    assert!(
        report.label_facts.visible && report.label_facts.noactivate,
        "the rebuilt overlay is not a visible WS_EX_NOACTIVATE window: {:?}",
        report.label_facts
    );
    // T-067: a rebuild gets the same shape as the first build.
    assert_eq!(
        shape_errors(&report.label_facts),
        Vec::<&str>::new(),
        "the rebuilt overlay lacks its shape: {:?}",
        report.label_facts
    );
    assert!(
        report.new_warnings.is_empty(),
        "the app logged warnings during Hidden -> Recording (a failed overlay build, e.g. \
         \"label already exists\"): {:#?}",
        report.new_warnings
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[derive(Debug, Default)]
struct GoneReport {
    /// The first Recording, decided through the receipt (T-173).
    first: Shown,
    /// The window destroyed from outside the overlay thread was gone and its label
    /// freed.
    outside_gone: bool,
    /// The receipt for the newer shown state (T-173).
    newer: Shown,
    /// After the newer shown state: exactly the label's window, visible, when its
    /// receipt came and for SETTLE after.
    one_after_newer: bool,
    shown_after_newer: Vec<(isize, String)>,
    /// T-067: the facts of the window rebuilt after the outside destroy.
    rebuilt_facts: Facts,
    /// Hidden then destroys that window (the reducer owns it; not stuck Destroying).
    hidden_gone: bool,
    /// The receipt for that Recording (T-173).
    again: Shown,
    /// And Recording after it shows one again.
    one_after_hidden_and_recording: bool,
    new_warnings: Vec<String>,
    log: Vec<String>,
}

/// What the run-event hook saw at the overlay's outside `Destroyed` (T-224).
#[derive(Debug, Default, Clone, Copy)]
struct GapFacts {
    /// The hook ran for the overlay's `Destroyed` after the driver armed it.
    ran: bool,
    /// tauri no longer knew the label `overlay` at that moment (it frees it before the
    /// window's own listeners, which is where the overlay thread learns of the loss).
    label_free: bool,
    /// The receipt after a Processing published in that gap, waited for at most
    /// `SETTLE` while the main thread was held (a hold, not a verdict): `Some` means
    /// the overlay thread settled on that state while the main thread was held.
    receipt_in_gap: Option<Settled>,
}

#[derive(Debug, Default)]
struct GapReport {
    first: Shown,
    gap: GapFacts,
    /// The receipt for the state published in the gap, read after the main thread was
    /// released.
    newer: Shown,
    /// Exactly the label's window is shown, visible (receipt came, and `SETTLE` after).
    one_after_gap: bool,
    shown_after_gap: Vec<(isize, String)>,
    new_warnings: Vec<String>,
    log: Vec<String>,
}

#[test]
fn a_shown_state_published_in_the_gap_before_the_overlays_destroyed_listener_rebuilds_the_overlay()
{
    // T-224 (T-173 r1#1): tauri frees the label `overlay` before the window's own
    // `Destroyed` listener runs (the run callback comes first), and the overlay thread
    // learns of a lost window only from that listener. A shown state taken in that gap
    // is answered with an Emit to a window tauri no longer has: `emit_to` returns Ok,
    // the receipt settles `{seq, window: true}` on the stale handle, and the late
    // Destroyed then arrives with no newer state: no overlay at all. Here the run-event
    // hook, on the main thread at the outside destroy's `Destroyed` (label freed,
    // listeners not yet run), publishes Processing and holds the main thread until the
    // receipt covers it or `SETTLE` passed. After the release the overlay must exist
    // and be visible, and the receipt must say so.
    // Bite: no label probe on the overlay's wake (red: "receipt {seq, window: true} but
    // no overlay window"); a probe that asks `IsWindow` instead of the label (the
    // build then fails with "label already exists", a warning, no window); a probe that
    // ignores the newest state (the late Destroyed rebuilds nothing).
    let _serial = serial();
    let _watchdog = watchdog(
        "a_shown_state_published_in_the_gap_before_the_overlays_destroyed_listener_rebuilds_the_overlay",
    );
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());
    let logs_of = dir.path().to_path_buf();
    let armed = Arc::new(AtomicBool::new(false));
    let gap = Arc::new(Mutex::new(GapFacts::default()));

    let hook = {
        let armed = Arc::clone(&armed);
        let gap = Arc::clone(&gap);
        move |handle: &AppHandle<Wry>, event: &RunEvent| {
            let RunEvent::WindowEvent {
                label,
                event: WindowEvent::Destroyed,
                ..
            } = event
            else {
                return;
            };
            if label != LABEL || !armed.swap(false, Ordering::SeqCst) {
                return;
            }
            let label_free = handle.get_webview_window(LABEL).is_none();
            ShellIndicator::new(handle).set_overlay(&OverlayState::Processing);
            // Holds the main thread: unfixed the thread settles at once (an Emit to the
            // gone window); fixed it asks for a build, which waits for this thread.
            let receipt_in_gap = voicen_lib::overlay::settled(handle, SETTLE);
            *gap.lock().unwrap_or_else(PoisonError::into_inner) = GapFacts {
                ran: true,
                label_free,
                receipt_in_gap,
            };
        }
    };

    let driver_gap = Arc::clone(&gap);
    let (code, report) = run_with_driver_hooked(app, outcome, hook, move |handle| {
        let indicator = ShellIndicator::new(&handle);
        let mut report = GapReport::default();
        indicator.set_overlay(&OverlayState::Recording);
        report.first = shown(&handle);
        if !report.first.ok() {
            report.log = logged(&logs_of);
            return report;
        }
        let warnings_before = warnings(&logged(&logs_of)).len();
        armed.store(true, Ordering::SeqCst);
        if let Some(window) = handle.get_webview_window(LABEL) {
            let _ = window.destroy();
        }
        // The hook has finished (its hold included) when `ran` is set.
        let ran = || {
            driver_gap
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .ran
        };
        let _ = eventually(ran);
        report.gap = *driver_gap.lock().unwrap_or_else(PoisonError::into_inner);
        // The receipt for the state published in the gap, read once the main thread runs.
        report.newer = shown(&handle);
        let one_visible = |handle: &AppHandle<Wry>| {
            let shown = shown_windows(&[]);
            shown.len() == 1 && overlay_hwnd(handle) == Some(shown[0].0)
        };
        report.one_after_gap =
            report.newer.ok() && one_visible(&handle) && holds_for(SETTLE, || one_visible(&handle));
        report.shown_after_gap = shown_windows(&[]);
        let lines = logged(&logs_of);
        report.new_warnings = warnings(&lines)
            .get(warnings_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        report.log = lines;
        report
    });

    assert!(
        report.first.ok(),
        "Recording showed no visible `{LABEL}` window after the overlay receipt: {:?}; \
         the app's log: {:#?}",
        report.first,
        report.log
    );
    assert!(
        report.gap.ran && report.gap.label_free,
        "premise: the run-event hook must see the overlay's Destroyed with the label already \
         freed by tauri: {:?}",
        report.gap
    );
    assert!(
        report.one_after_gap,
        "receipt {:?} (in the gap, main thread held: {:?}) but no overlay window: the shown \
         windows are {:?} (want exactly the `{LABEL}` window, visible, when the receipt came \
         and for {SETTLE:?} after); the app's log: {:#?}",
        report.newer, report.gap.receipt_in_gap, report.shown_after_gap, report.log
    );
    assert!(
        report.new_warnings.is_empty(),
        "the app logged warnings while the overlay was rebuilt (a build against a label \
         tauri still held, e.g. \"label already exists\"): {:#?}",
        report.new_warnings
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[test]
fn an_overlay_destroyed_from_outside_is_rebuilt_by_a_newer_shown_state() {
    // T-057 review 1 findings 1 and 2 (FR-04): the overlay can go without a Hidden
    // (Alt+Tab then Alt+F4; here `destroy()` from the driver thread). Its Destroyed
    // is one the reducer did not ask for. Then a newer shown state is published at
    // once (it may reach the overlay thread in the same wake as that Destroyed):
    // exactly one visible overlay window follows and stays; Hidden then destroys it
    // and Recording shows one again; no warning is logged. Bite: the shell keeping
    // the stale handle / the reducer staying Live (the newer state an Emit to a gone
    // window: no overlay; the next Hidden a Destroy that waits forever), or the
    // newest state handed to the reducer before the Destroyed (no overlay until the
    // next state).
    let _serial = serial();
    let _watchdog = watchdog("an_overlay_destroyed_from_outside_is_rebuilt_by_a_newer_shown_state");
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());
    let logs_of = dir.path().to_path_buf();

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let indicator = ShellIndicator::new(&handle);
        let mut report = GoneReport::default();
        let one_visible = |handle: &AppHandle<Wry>| {
            let shown = shown_windows(&[]);
            shown.len() == 1 && overlay_hwnd(handle) == Some(shown[0].0)
        };
        indicator.set_overlay(&OverlayState::Recording);
        report.first = shown(&handle);
        if !report.first.ok() {
            report.log = logged(&logs_of);
            return report;
        }
        let warnings_before = warnings(&logged(&logs_of)).len();
        let old = overlay_hwnd(&handle).unwrap_or(0);
        if let Some(window) = handle.get_webview_window(LABEL) {
            let _ = window.destroy();
        }
        report.outside_gone =
            eventually(|| !is_window(old) && handle.get_webview_window(LABEL).is_none());
        // At once: the overlay thread may see the Destroyed and this state together.
        indicator.set_overlay(&OverlayState::Processing);
        report.newer = shown(&handle);
        report.one_after_newer =
            report.newer.ok() && one_visible(&handle) && holds_for(SETTLE, || one_visible(&handle));
        report.shown_after_newer = shown_windows(&[]);
        if report.one_after_newer {
            let rebuilt = overlay_hwnd(&handle).unwrap_or(0);
            report.rebuilt_facts = facts(rebuilt);
            indicator.set_overlay(&OverlayState::Hidden);
            report.hidden_gone =
                eventually(|| !is_window(rebuilt) && handle.get_webview_window(LABEL).is_none());
            indicator.set_overlay(&OverlayState::Recording);
            report.again = shown(&handle);
            report.one_after_hidden_and_recording = report.again.ok()
                && one_visible(&handle)
                && holds_for(SETTLE, || one_visible(&handle));
        }
        let lines = logged(&logs_of);
        report.new_warnings = warnings(&lines)
            .get(warnings_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        report.log = lines;
        report
    });

    assert!(
        report.first.ok(),
        "Recording showed no visible `{LABEL}` window after the overlay receipt \
         (`overlay::settled`, hang bound {OVERLAY_HANG:?}; receipt None: still building): \
         {:?}; the app's log: {:#?}",
        report.first,
        report.log
    );
    assert!(
        report.outside_gone,
        "premise: `destroy()` from outside did not remove the overlay within {HANG:?}: \
         {report:#?}"
    );
    assert!(
        report.one_after_newer,
        "after the overlay was destroyed from outside, a newer Processing left the shown \
         windows {:?} (want exactly the `{LABEL}` window when the overlay receipt came, \
         and for {SETTLE:?} after; receipt: {:?}); the app's log: {:#?}",
        report.shown_after_newer, report.newer, report.log
    );
    // T-067: the rebuild after an outside destroy gets the same shape.
    assert_eq!(
        shape_errors(&report.rebuilt_facts),
        Vec::<&str>::new(),
        "the overlay rebuilt after an outside destroy lacks its shape: {:?}",
        report.rebuilt_facts
    );
    assert!(
        report.hidden_gone,
        "Hidden did not destroy the rebuilt overlay within {HANG:?}: {report:#?}"
    );
    assert!(
        report.one_after_hidden_and_recording,
        "Recording after Hidden showed no single overlay (the lifecycle is stuck): \
         {report:#?}"
    );
    assert!(
        report.new_warnings.is_empty(),
        "the app logged warnings after the overlay was destroyed from outside: {:#?}",
        report.new_warnings
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[derive(Debug, Default)]
struct BlockedReport {
    main_blocked: bool,
    released_by_driver: bool,
    /// The receipt after the release and the overlay's visibility read then (T-173).
    shown_after_release: Shown,
}

#[test]
fn set_overlay_returns_while_the_main_thread_is_blocked() {
    // Invariant 1 (dictation-session.md: the session calls `set_overlay` under its
    // lock, so it must not wait for another thread). The main thread is held in a
    // task until the driver releases it; the driver's `set_overlay(Recording)`
    // returns before that release, and once released the overlay shows. Green with
    // the no-op `set_overlay` only on its first half; the second half is red until
    // the overlay exists. Bite: a window built (or a payload emitted through a
    // main-thread call) inside `set_overlay`: `create_window` off the main thread
    // blocks on `rx.recv()` (runtime-wry lib.rs:300-336), so it returns only after
    // the held task gave up.
    let _serial = serial();
    let _watchdog = watchdog("set_overlay_returns_while_the_main_thread_is_blocked");
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());

    let (code, report) = run_with_driver(app, outcome, |handle| {
        let indicator = ShellIndicator::new(&handle);
        let (blocked_tx, blocked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (seen_tx, seen_rx) = mpsc::channel();
        let _ = handle.run_on_main_thread(move || {
            let _ = blocked_tx.send(());
            let released = release_rx.recv_timeout(HOLD).is_ok();
            let _ = seen_tx.send(released);
        });
        let main_blocked = blocked_rx.recv_timeout(BUDGET).is_ok();
        indicator.set_overlay(&OverlayState::Recording);
        let _ = release_tx.send(());
        let released_by_driver = seen_rx.recv_timeout(HOLD + BUDGET).unwrap_or(false);
        let shown_after_release = shown(&handle);
        BlockedReport {
            main_blocked,
            released_by_driver,
            shown_after_release,
        }
    });

    assert!(
        report.main_blocked,
        "premise: the main thread ran the blocking task: {report:?}"
    );
    assert!(
        report.released_by_driver,
        "set_overlay returned only after the blocked main thread gave up (it waited for \
         the main thread): {report:?}"
    );
    assert!(
        report.shown_after_release.ok(),
        "the overlay did not show once the main thread was released (decided through the \
         overlay receipt, hang bound {OVERLAY_HANG:?}): {report:?}"
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

// ---- T-067: click-through, out of Alt+Tab, shown without activation ------------------

#[derive(Debug, Default)]
struct ClickThroughReport {
    target: isize,
    /// The receipt for Recording and the overlay's visibility read after it (T-173).
    shown: Shown,
    facts: Facts,
    /// Every sample of the overlay's facts during `SETTLE` matched the first.
    stable: bool,
    overlay_rect: Option<RECT>,
    centre: POINT,
    /// The target was moved under the overlay and its rectangle holds the centre.
    covered: bool,
    /// The top-level window a click at the overlay's centre reaches, right after
    /// the target covered it, with its class.
    hit: (isize, String),
    /// The click reached the target at every sample during `SETTLE`.
    hit_stable: bool,
    foreground_samples: u64,
    foreground_away: Vec<(isize, String)>,
    focus_losses: Vec<(u32, usize)>,
    hidden_gone: bool,
    log: Vec<String>,
}

#[test]
fn the_overlay_is_click_through_out_of_alt_tab_and_shown_without_activation() {
    // T-067 Acceptance 1, 2, 3 and 6 (decisions #86): with a target window in front,
    // Recording shows the overlay with WS_EX_TRANSPARENT, WS_EX_LAYERED and
    // WS_EX_TOOLWINDOW set, WS_EX_APPWINDOW clear (NOACTIVATE and TOPMOST kept),
    // unowned and top-level (the Alt+Tab check by style: the switcher's list has no
    // API); the target, moved under the overlay without activation, is what a click
    // at the overlay's centre reaches (WindowFromPoint -> GA_ROOT), at every sample
    // for SETTLE; the target stays the foreground window at every 5 ms sample and
    // gets no focus/activation-loss message; the facts hold for SETTLE (no late
    // rewrite). Bite: the T-057 build (visible through tao, no raw bits: red on every
    // new bit, APPWINDOW and the hit test); APPWINDOW left set; LAYERED without
    // TRANSPARENT (still hit); the bits written but the window shown with tauri
    // `show()` / `set_ignore_cursor_events` (tao rewrites GWL_EXSTYLE from its flags,
    // dropping TOOLWINDOW, and SW_SHOW activates); an owner window (Alt+Tab by
    // owner, but the window stops counting as unowned).
    let _serial = serial();
    let _watchdog =
        watchdog("the_overlay_is_click_through_out_of_alt_tab_and_shown_without_activation");
    let dir = TempDir::new();
    let (app, outcome) = wry_app_drawn(dir.path());
    let logs_of = dir.path().to_path_buf();

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let target = TestWindow::open(Shape::TopLevel);
        target.front();
        let target_raw = target.hwnd().0 as isize;
        let losses_before = target.focus_losses().len();
        let sampler = ForegroundSampler::start(target_raw);
        let indicator = ShellIndicator::new(&handle);
        let mut report = ClickThroughReport {
            target: target_raw,
            ..ClickThroughReport::default()
        };
        indicator.set_overlay(&OverlayState::Recording);
        report.shown = shown(&handle);
        if let Some(raw) = overlay_hwnd(&handle).filter(|_| report.shown.ok()) {
            report.facts = facts(raw);
            report.overlay_rect = window_rect(raw);
            if let Some(rect) = report.overlay_rect {
                report.centre = centre(&rect);
                report.covered = cover(target_raw, &rect)
                    && window_rect(target_raw).is_some_and(|t| contains(&t, report.centre));
                report.hit = hit_root(report.centre);
                let at = report.centre;
                report.hit_stable = holds_for(SETTLE, || hit_root(at).0 == target_raw);
            }
            let first = report.facts;
            report.stable = holds_for(SETTLE, || facts(raw) == first);
        }
        let (samples, away) = sampler.stop();
        report.foreground_samples = samples;
        report.foreground_away = away;
        report.focus_losses = target
            .focus_losses()
            .get(losses_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let last = report.facts.hwnd;
        indicator.set_overlay(&OverlayState::Hidden);
        report.hidden_gone = last != 0 && eventually(|| !is_window(last));
        report.log = logged(&logs_of);
        report
    });

    assert!(
        report.shown.ok(),
        "Recording showed no visible `{LABEL}` window after the overlay receipt \
         (`overlay::settled`, hang bound {OVERLAY_HANG:?}; receipt None: still building): \
         {:?}; the app's log: {:#?}",
        report.shown,
        report.log
    );
    assert_eq!(
        shape_errors(&report.facts),
        Vec::<&str>::new(),
        "the shown overlay is not click-through / out of Alt+Tab: {:?}",
        report.facts
    );
    assert!(
        report.covered,
        "premise: the target could not be moved under the overlay (overlay {:?}, centre \
         {:?}): {report:#?}",
        report.overlay_rect, report.centre
    );
    assert_eq!(
        report.hit.0, report.target,
        "a click at the overlay's centre {:?} reaches {:?}, not the target {:#x} under it \
         (the overlay takes the click)",
        report.centre, report.hit, report.target
    );
    assert!(
        report.hit_stable,
        "within {SETTLE:?} a click at the overlay's centre stopped reaching the target: \
         {report:#?}"
    );
    assert!(
        report.stable,
        "within {SETTLE:?} after it showed the overlay changed (hidden, rebuilt or its \
         styles rewritten): {report:#?}"
    );
    assert!(
        report.foreground_samples > 0,
        "premise: the foreground sampler ran: {report:#?}"
    );
    assert!(
        report.foreground_away.is_empty(),
        "the target lost the foreground while the overlay showed; in front instead: {:?} \
         (target {:#x})",
        report.foreground_away,
        report.target
    );
    assert!(
        report.focus_losses.is_empty(),
        "the target got focus/activation-loss messages while the overlay showed \
         ((message, wParam): 0x8 WM_KILLFOCUS, 0x6 WM_ACTIVATE, 0x86 WM_NCACTIVATE): {:?}",
        report.focus_losses
    );
    assert!(
        report.hidden_gone,
        "Hidden did not destroy the click-through overlay within {HANG:?}: {report:#?}"
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[derive(Debug, Default)]
struct DrawnReport {
    /// The receipt for Recording and the overlay's visibility read after it (T-173).
    shown: Shown,
    facts: Facts,
    centre: POINT,
    covered: bool,
    /// The screen could be read (`GetPixel` gave no `CLR_INVALID`).
    readable: bool,
    /// The page's colour was on screen at the overlay's centre within `HANG`.
    drawn: bool,
    last_pixel: Option<(u8, u8, u8)>,
    target_colour: (u8, u8, u8),
    log: Vec<String>,
}

#[test]
fn the_click_through_overlay_still_paints_its_page() {
    // T-067 guard (analysis hypothesis 5): a WS_EX_LAYERED window may not be drawn at
    // all without layered attributes. With the target window moved under the overlay,
    // the screen pixel at the overlay's centre becomes the test page's colour
    // (PAGE_RGB, opaque) within HANG, not the target's COLOR_WINDOW. Green with the
    // T-057 build (not layered); must stay green with the click-through bits. Bite:
    // LAYERED set and never composed (no SetLayeredWindowAttributes where the system
    // needs it): the target shows through, the pixel is COLOR_WINDOW.
    let _serial = serial();
    let _watchdog = watchdog("the_click_through_overlay_still_paints_its_page");
    let dir = TempDir::new();
    let (app, outcome) = wry_app_drawn(dir.path());
    let logs_of = dir.path().to_path_buf();

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let target = TestWindow::open(Shape::TopLevel);
        target.front();
        let target_raw = target.hwnd().0 as isize;
        let indicator = ShellIndicator::new(&handle);
        let mut report = DrawnReport {
            target_colour: window_colour(),
            ..DrawnReport::default()
        };
        indicator.set_overlay(&OverlayState::Recording);
        report.shown = shown(&handle);
        if let Some(raw) = overlay_hwnd(&handle).filter(|_| report.shown.ok()) {
            report.facts = facts(raw);
            if let Some(rect) = window_rect(raw) {
                report.centre = centre(&rect);
                report.covered = cover(target_raw, &rect)
                    && window_rect(target_raw).is_some_and(|t| contains(&t, report.centre));
                let at = report.centre;
                report.readable = true;
                report.drawn = eventually(|| {
                    let pixel = screen_pixel(at);
                    report.readable &= pixel.is_some();
                    report.last_pixel = pixel;
                    pixel.is_some_and(|p| near(p, PAGE_RGB, 24))
                });
            }
        }
        let last = report.facts.hwnd;
        indicator.set_overlay(&OverlayState::Hidden);
        let _ = last != 0 && eventually(|| !is_window(last));
        report.log = logged(&logs_of);
        report
    });

    assert!(
        report.shown.ok(),
        "Recording showed no visible `{LABEL}` window after the overlay receipt \
         (`overlay::settled`, hang bound {OVERLAY_HANG:?}; receipt None: still building): \
         {:?}; the app's log: {:#?}",
        report.shown,
        report.log
    );
    assert!(
        report.covered,
        "premise: the target could not be moved under the overlay: {report:#?}"
    );
    assert!(
        report.readable,
        "premise: GetPixel on the screen DC returned CLR_INVALID (no readable interactive \
         desktop; docs/decisions/windows-ci-runner.md `session`/`desktop` facts): \
         {report:#?}"
    );
    assert!(
        report.drawn,
        "the overlay's page (rgb{PAGE_RGB:?}) never showed at its centre {:?} within \
         {HANG:?}; last pixel {:?} (the target's COLOR_WINDOW is rgb{:?}): a layered \
         window that is not composed. Facts: {:?}",
        report.centre, report.last_pixel, report.target_colour, report.facts
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

/// The words of a log line after its timestamp and level.
fn message_words(line: &str) -> Vec<&str> {
    line.split_whitespace().skip(2).collect()
}

#[test]
fn show_click_through_on_a_destroyed_window_returns_false_and_writes_one_overlay_failed_line() {
    // T-067 Acceptance 4 (failure branch; FR-20, #45): the style write of
    // `overlay::show_click_through` cannot be applied to a window that is gone
    // (GetWindowLongPtrW / SetWindowLongPtrW fail with ERROR_INVALID_WINDOW_HANDLE,
    // 1400). It returns false, writes exactly one line `warning kind=overlay_failed
    // os_code=1400` (no handle, no OS text) and nothing else, shows no window, and
    // the target in front keeps the foreground and its focus. Bite: true returned on
    // the failure (the thread would think the bits hold); the error swallowed (no
    // line); one line per failed call (two or three lines); the code lost
    // (`os_code` missing: the ambiguous 0 of SetWindowLongPtrW not resolved with
    // SetLastError(0)/GetLastError) or a stale one; error text in the line.
    let _serial = serial();
    let dir = TempDir::new();
    let log = test_log(dir.path());

    let dead = {
        let gone = TestWindow::open(Shape::TopLevel);
        gone.hwnd()
    };
    assert!(
        !is_window(dead.0 as isize),
        "premise: the dropped test window {dead:?} still exists"
    );
    let target = TestWindow::open(Shape::TopLevel);
    target.front();
    let target_raw = target.hwnd().0 as isize;
    let losses_before = target.focus_losses().len();
    let shown_before = shown_windows(&[]);
    let lines_before = logged(dir.path()).len();
    let sampler = ForegroundSampler::start(target_raw);

    let applied = voicen_lib::overlay::show_click_through(dead, &log);

    let foreground_kept = holds_for(SETTLE, || foreground().0 as isize == target_raw);
    let (samples, away) = sampler.stop();
    let new_lines: Vec<String> = logged(dir.path())
        .get(lines_before..)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let focus_losses: Vec<(u32, usize)> = target
        .focus_losses()
        .get(losses_before..)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let shown_after = shown_windows(&[]);

    assert!(
        !applied,
        "show_click_through on a destroyed window reported the bits applied"
    );
    assert_eq!(
        new_lines.len(),
        1,
        "want exactly one log line for the failed style write: {new_lines:#?}"
    );
    assert_eq!(
        message_words(&new_lines[0]),
        vec!["warning", "kind=overlay_failed", "os_code=1400"],
        "{:?}",
        new_lines[0]
    );
    assert!(samples > 0, "premise: the foreground sampler ran");
    assert!(
        foreground_kept && away.is_empty(),
        "the target lost the foreground during the failed show; in front instead: {away:?} \
         (target {target_raw:#x})"
    );
    assert!(
        focus_losses.is_empty(),
        "the target got focus/activation-loss messages during the failed show: \
         {focus_losses:?}"
    );
    assert_eq!(
        shown_after, shown_before,
        "the failed show changed the process's shown windows"
    );
}

/// What the driver saw of one `overlay::reveal_with` call on a hidden window.
#[derive(Debug, Default)]
struct RevealReport {
    /// The window was built and is hidden (premise).
    hidden_before: bool,
    shown_before: Vec<(isize, String)>,
    revealed: Option<bool>,
    /// The window stayed hidden for `SETTLE` after the call.
    hidden_held: bool,
    shown_after: Vec<(isize, String)>,
    new_lines: Vec<String>,
}

#[test]
fn reveal_with_a_handle_error_leaves_the_window_hidden_and_writes_one_overlay_failed_line() {
    // T-172 (T-067 r1#2; FR-20, #45): the `hwnd()` error branch of the overlay's
    // reveal. `overlay::reveal_with` gets a freshly built, hidden webview window and a
    // reader that fails its one call with an OS error (1400). It returns false, writes
    // exactly one line `warning kind=overlay_failed os_code=1400` (no handle, no text)
    // and leaves the window hidden: no show of any kind. The window has its own label
    // (not `overlay`), so the overlay thread and its receipt are not involved. Bite:
    // the error swallowed (no line), two lines (one per call or one more from a caller),
    // a fallback `window.show()` (visible, a new shown window), true returned.
    let _serial = serial();
    let _watchdog = watchdog(
        "reveal_with_a_handle_error_leaves_the_window_hidden_and_writes_one_overlay_failed_line",
    );
    let dir = TempDir::new();
    let (app, outcome) = wry_app(dir.path());
    // Its own log: the app's lines (and its overlay thread's) are not counted.
    let probe_dir = dir.path().join("probe");

    let (code, report) = run_with_driver(app, outcome, move |handle| {
        let mut report = RevealReport::default();
        let log = test_log(&probe_dir);
        let window = tauri::WebviewWindowBuilder::new(
            &handle,
            "reveal-probe",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .visible(false)
        .build()
        .expect("premise: the hidden probe window builds");
        let raw = window
            .hwnd()
            .expect("premise: the probe window has a handle");
        report.hidden_before = !is_visible(raw.0 as isize);
        report.shown_before = shown_windows(&[]);
        let lines_before = logged(&probe_dir).len();

        // Fails its one call (the n-th = the first), like a real `hwnd()` error.
        let failing = |_: &tauri::WebviewWindow<Wry>| -> tauri::Result<HWND> {
            Err(tauri::Error::Io(std::io::Error::from_raw_os_error(1400)))
        };
        report.revealed = Some(voicen_lib::overlay::reveal_with(&window, failing, &log));

        report.hidden_held = holds_for(SETTLE, || !is_visible(raw.0 as isize));
        report.shown_after = shown_windows(&[]);
        report.new_lines = logged(&probe_dir)
            .get(lines_before..)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        report
    });

    assert!(
        report.hidden_before,
        "premise: the probe window was visible before the call: {report:#?}"
    );
    assert_eq!(
        report.revealed,
        Some(false),
        "reveal_with reported the window shown after a handle error: {report:#?}"
    );
    assert_eq!(
        report.new_lines.len(),
        1,
        "want exactly one log line for the unreadable handle: {:#?}",
        report.new_lines
    );
    assert_eq!(
        message_words(&report.new_lines[0]),
        vec!["warning", "kind=overlay_failed", "os_code=1400"],
        "{:?}",
        report.new_lines[0]
    );
    assert!(
        report.hidden_held,
        "the probe window became visible after a handle error (for {SETTLE:?}): {report:#?}"
    );
    assert_eq!(
        report.shown_after, report.shown_before,
        "the failed reveal changed the process's shown windows"
    );
    assert_eq!(code, 0, "run_return code after end_loop(0)");
}

#[test]
fn show_click_through_with_a_failed_restyle_on_a_live_window_still_shows_it_without_activation() {
    // T-172 (T-067 r1#3; FR-20, #45): the restyle (style read, write or SetWindowPos)
    // fails on a window that exists. `overlay::show_click_through_with` returns false,
    // writes exactly one line `warning kind=overlay_failed os_code=5` and still shows
    // the window, without activating it: the target in front keeps the foreground and
    // its focus. The restyle is a fake failing its one call (a real style write cannot
    // be made to fail on a live window of this process, T-067 review 1 #3). Bite: no
    // show on Err (the window stays hidden), `SW_SHOW` (activates: the target loses the
    // foreground), no line or two lines, true returned.
    let _serial = serial();
    let dir = TempDir::new();
    let log = test_log(dir.path());

    // A live top-level window of this process, hidden: the stand-in for the overlay
    // window that `reveal` hands over hidden.
    let stand_in = TestWindow::open(Shape::TopLevel);
    let stand_in_raw = stand_in.hwnd().0 as isize;
    // SAFETY: the handle names the live test window; hiding it sends no activation.
    let _was_visible = unsafe { ShowWindow(stand_in.hwnd(), SW_HIDE) };
    assert!(
        holds_for(SETTLE, || !is_visible(stand_in_raw)),
        "premise: the stand-in window is hidden"
    );
    let target = TestWindow::open(Shape::TopLevel);
    target.front();
    let target_raw = target.hwnd().0 as isize;
    let losses_before = target.focus_losses().len();
    let shown_before = shown_windows(&[]);
    let lines_before = logged(dir.path()).len();
    let sampler = ForegroundSampler::start(target_raw);

    // Fails its one call; a second call would panic the test (not a quiet `Err`).
    let mut calls = 0u32;
    let failing = |_: HWND| -> Result<(), Option<i32>> {
        calls += 1;
        assert_eq!(calls, 1, "the restyle was called twice");
        Err(Some(5))
    };
    let applied = voicen_lib::overlay::show_click_through_with(stand_in.hwnd(), failing, &log);

    let foreground_kept = holds_for(SETTLE, || foreground().0 as isize == target_raw);
    let (samples, away) = sampler.stop();
    let visible = is_visible(stand_in_raw);
    let new_lines: Vec<String> = logged(dir.path())
        .get(lines_before..)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let focus_losses: Vec<(u32, usize)> = target
        .focus_losses()
        .get(losses_before..)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let shown_after = shown_windows(&[]);

    assert!(
        !applied,
        "show_click_through_with reported the bits applied after a failed restyle"
    );
    assert_eq!(
        new_lines.len(),
        1,
        "want exactly one log line for the failed restyle: {new_lines:#?}"
    );
    assert_eq!(
        message_words(&new_lines[0]),
        vec!["warning", "kind=overlay_failed", "os_code=5"],
        "{:?}",
        new_lines[0]
    );
    assert!(
        visible,
        "the window was not shown after a failed restyle (a live window is still shown)"
    );
    let mut want_shown = shown_before.clone();
    want_shown.push((stand_in_raw, class_of(stand_in.hwnd())));
    want_shown.sort();
    let mut got_shown = shown_after.clone();
    got_shown.sort();
    assert_eq!(
        got_shown, want_shown,
        "the show changed the shown windows by more than the stand-in"
    );
    assert!(samples > 0, "premise: the foreground sampler ran");
    assert!(
        foreground_kept && away.is_empty(),
        "the target lost the foreground to the shown window (an activating show); in front \
         instead: {away:?} (target {target_raw:#x})"
    );
    assert!(
        focus_losses.is_empty(),
        "the target got focus/activation-loss messages during the show: {focus_losses:?}"
    );
}

// ==== T-332: the drain barrier of `TestWindow::focus_losses` ==================================

#[test]
fn a_focus_loss_read_does_not_return_while_the_targets_pump_is_held_and_then_holds_the_loss() {
    // T-332 (rca), Acceptance 2: the Investigation's red test, in `overlay.rs` (spec 008 T004
    // removes the trial). A test window's focus losses are recorded by its own window
    // procedure, which runs only when its thread (`t006-test-window`) pumps; nothing ordered
    // `TestWindow::focus_losses` after that pump, so a reader could see an empty list while
    // the deactivation was still queued on the target's thread (`Front::finish` in
    // call_subtitles_trial.rs read `focus_losses: []` right after `away` named the variant:
    // runs 51862766542 and 51921903933). Proves: a read does not return while the target's
    // pump is held, and after the release it holds the loss. The target in front (brought
    // there after the second window exists: a window created visible may take the foreground
    // on creation, and the one deactivation the hold delays must be the one the second
    // window's `front` causes, so that a read which takes the list first and waits after it
    // returns the stale `[]`), its pump held (`TestWindow::hold_pump`: the gate its thread
    // takes around each drain); the second test window is brought to the front (it pumps on
    // its own gate, so `bring_to_front` gets its Alt key-up, and the switch completes without
    // the target's pump); a reader thread calls `focus_losses`; it must stay unanswered for
    // SETTLE (a bounded negative, sized by the bite: far above two pump cycles, 2 x 5 ms, so
    // a barrier that sleeps them and then reads is caught too; below Windows' 5 s "not
    // responding" threshold); released, the read must hold the loss. Today's read returns
    // `[]` at once: red at `stayed`, every time.
    // Bite: the wait skipped -> red at `stayed`; the list read before the wait -> the reader
    // stays but returns the stale `[]`: red at the loss; a barrier bound shorter than SETTLE
    // -> the reader panics inside the hold, re-raised here with its text. The hold is released
    // before the target drops (the guard borrows the window: with the hold still taken at
    // drop, the target's join would wait for a drain that never comes). No tauri loop runs
    // here; the whole-test hang guard `watch_for_hang` covers the joins.
    let _serial = serial();
    let _guard = timing_support::watch_for_hang(
        "a_focus_loss_read_does_not_return_while_the_targets_pump_is_held_and_then_holds_the_loss",
    );
    // Behind an `Arc` so the reader thread shares it (`TestWindow` is `Send + Sync`).
    let target = Arc::new(TestWindow::open(Shape::TopLevel));
    // Opened before the target is brought to the front, so that a foreground taken on
    // creation deactivates the target before `losses_before`: else the stale list a
    // read-first barrier returns would already hold a loss, and that bite would pass.
    let second = TestWindow::open(Shape::TopLevel);
    target.front();
    let losses_before = target.focus_losses().len();
    let (tx, rx) = mpsc::channel::<Vec<(u32, usize)>>();
    // The list the reader answered while the pump was held (`None`: it stayed unanswered).
    let mut answered_during_hold: Option<Vec<(u32, usize)>> = None;
    let (stayed, watch, switched, reader) = {
        // The hold, from here to the end of this block.
        let _hold = target.hold_pump();
        second.front();
        let switched = foreground() == second.hwnd();
        let reader_target = Arc::clone(&target);
        // The channel's only sender: a reader that ended without answering shows as
        // `Disconnected`, which is not "still waiting".
        let reader = thread::spawn(move || {
            let _ = tx.send(reader_target.focus_losses());
        });
        let (stayed, watch) = measure(|| {
            holds_for(SETTLE, || match rx.try_recv() {
                Err(TryRecvError::Empty) => true,
                Ok(list) => {
                    answered_during_hold = Some(list);
                    false
                }
                Err(TryRecvError::Disconnected) => false,
            })
        });
        (stayed, watch, switched, reader)
    };
    // Released. A reader that panicked inside the hold is re-raised here, with its text.
    if let Err(payload) = reader.join() {
        panic!(
            "T-332: the reader thread ended in a panic while the target's pump was held: {}",
            panic_text(payload.as_ref())
        );
    }
    let losses_after: Vec<(u32, usize)> = match answered_during_hold.as_ref() {
        Some(list) => list.clone(),
        // The reader ended after its `send`, so its list is in the channel.
        None => rx
            .try_recv()
            .expect("the reader's list: it ended after sending it"),
    };
    let new_losses: Vec<(u32, usize)> = losses_after
        .get(losses_before..)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    timing_support::report(&format!(
        "T-332: second window in front with the target's pump held: {switched}; the read of \
         the target's focus losses unanswered for {SETTLE:?} while the pump was held: {stayed} \
         (the watch lasted {watch:?}; answered during the hold: {answered_during_hold:?}); \
         after the release: {new_losses:?} (the whole list: {losses_after:?}; before: \
         {losses_before})"
    ));
    assert!(
        switched,
        "premise: the second test window is not in front after `front` with the target's pump \
         held: in front {:#x}, second {:#x}",
        foreground().0 as isize,
        second.hwnd().0 as isize
    );
    assert!(
        stayed,
        "T-332: `focus_losses` returned while the target's pump was held (the watch lasted \
         {watch:?} of {SETTLE:?}; it answered with {answered_during_hold:?}): the reader saw \
         the list before the target's thread (t006-test-window) had handled its deactivation, \
         which Windows queued when the second window took the foreground. A read must return \
         only after a drain of the target's thread that started after the call",
    );
    assert!(
        !new_losses.is_empty(),
        "T-332: after the release the read holds no focus loss of the target (before: \
         {losses_before}; the reader's whole list: {losses_after:?}): the second window {:#x} \
         took the foreground from it (in front: {switched}), so a deactivation was queued for \
         its thread; a read that waits and then returns the list it took before the wait is the \
         same defect",
        second.hwnd().0 as isize
    );
}

#[test]
fn a_focus_loss_read_of_a_target_whose_pump_never_runs_again_fails_after_one_hang_naming_its_thread(
) {
    // T-332 (rca), Acceptance 5, second clause, at the seam: "a target that never records a
    // loss still fails the test within a fixed bound" (the record's bound: one HANG, 120 s).
    // A target whose pump never runs again records nothing; a read of its focus losses must
    // neither hang for good nor return an empty list as a normal answer: it fails after one
    // HANG, naming the stuck thread. The target's pump is held from before the read to the
    // end of the test (`TestWindow::hold_pump`; the guard is dropped before the target, so
    // the target's join returns); a reader thread calls `focus_losses`; the test thread joins
    // it, blocking: the whole-test hang guard `watch_for_hang` (2 x HANG) covers a read that
    // never returns. The reader must have panicked, and its text must name `t006-test-window`.
    // Today's read returns `[]` at once: red at `is_err`, every time. After the fix this test
    // is green and costs one HANG (about 120 s) per Windows run: the price of pinning the
    // bound. Bite: a wait without a bound -> the join never returns and the hang guard ends
    // the exe (its HANG line, code 101); the bound reached but the empty list returned -> red
    // at `is_err`; a panic that does not name the thread -> red at the text.
    let _serial = serial();
    let _guard = timing_support::watch_for_hang(
        "a_focus_loss_read_of_a_target_whose_pump_never_runs_again_fails_after_one_hang_naming_its_thread",
    );
    let target = Arc::new(TestWindow::open(Shape::TopLevel));
    // From here to the end of the test the target's thread completes no drain.
    let _hold = target.hold_pump();
    let reader_target = Arc::clone(&target);
    let reader = thread::spawn(move || reader_target.focus_losses());
    let (joined, took) = measure(|| reader.join());
    let returned = joined.as_ref().ok();
    // `as_ref()` passes the payload, not its `Box`: a `Box` is `Any` too, so the plain call
    // reads the helper's fallback text (run 52049816253, red at the thread-name check).
    let text = joined
        .as_ref()
        .err()
        .map(|payload| panic_text(payload.as_ref()));
    timing_support::report(&format!(
        "T-332: a read of the focus losses of a target whose pump never runs again: panicked \
         {}, after {took:?}; panic text: {text:?}; returned: {returned:?}",
        joined.is_err()
    ));
    let text = text.unwrap_or_default();
    assert!(
        joined.is_err(),
        "T-332: a read of the focus losses of a target whose pump never runs again returned \
         {returned:?} as a normal answer after {took:?}: it must fail within one HANG \
         ({HANG:?}), naming the stuck thread",
    );
    assert!(
        text.contains("t006-test-window"),
        "T-332: the read failed after {took:?} but its panic does not name the stuck target \
         thread `t006-test-window`: {text}",
    );
}
