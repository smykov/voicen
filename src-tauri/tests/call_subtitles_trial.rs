//! T-303 (T001): the subtitles trial window (spec 008 G01; research R4, R11, R12; decisions #462,
//! #509-#511). A window built like the call indicator (`IndicatorThread::build_window`) but
//! resizable and transparent, restyled and shown only through `overlay_class`, clicked through
//! with one clickable control, and a timed Silero step. Windows CI only (decision #5): none of
//! this runs on the Linux dev host (the gate only compile-checks it, `make check-shell-windows`),
//! so the red and green evidence is the `ci.yml` run on `wip/T-303`. The red is by construction:
//! `voicen_lib::call_subtitles_trial` and `overlay_class::set_click_through` do not exist yet,
//! so the file fails to compile until they do (the unresolved import is the red).
//!
//! The harness is `tests/call_indicator.rs`'s (each test file is its own crate): serial tests, a
//! Wry app run with `App::run_return`, a driver thread started on `Ready`, a watchdog that ends
//! the exe with the test's name, a `TestWindow` target in front, a `ForegroundSampler`, SendInput,
//! a `Backdrop` and a `PixelSampler` (the T-270 first-frames pattern). Every fact is a raw Win32
//! value (F-003). Clock readings decide no upper bound (T-201, F-013): waits are
//! `timing_support::eventually` and the Silero time is only printed.
//!
//! The API this file expects of the developer (the exact names; nothing else of the seam is
//! used):
//!
//! ```text
//! voicen_lib::call_subtitles_trial::
//!   LABEL: &str = "call-subtitles-trial"
//!   URL: &str = "call-subtitles-trial"          // WebviewUrl::App(URL), like call_indicator::URL
//!   POLL_INTERVAL: Duration = 50 ms              // R12: the cursor-in-rect poll
//!   build_hidden<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>>
//!       // IndicatorThread::build_window copied: label LABEL, decorations(false), shadow(false),
//!       // resizable(true), transparent(true) (no background_color), always_on_top(true),
//!       // skip_taskbar(true), focused(false), focusable(false), visible(false). Never shown here.
//!   show<R: Runtime>(window: &WebviewWindow<R>, log: &Log) -> bool
//!       // overlay_class::reveal_with + show_no_activate with the trial's StyleSpec (tool window:
//!       // WS_EX_TOOLWINDOW set, WS_EX_APPWINDOW cleared; WS_CAPTION cleared), one
//!       // ShowWindow(SW_SHOWNOACTIVATE); true when the restyle succeeded. No tao call after it.
//!   ClickThroughPoll::start(hwnd: isize, dismiss: impl Fn() -> Option<RECT> + Send + 'static)
//!       -> ClickThroughPoll
//!       // R12: every POLL_INTERVAL reads the cursor (GetCursorPos) and `dismiss()` (the dismiss
//!       // control's rect in screen pixels; None = unknown = stay click-through) and calls
//!       // overlay_class::set_click_through(hwnd, !cursor_in_rect), writing only on a change.
//!       // Drop stops and joins the thread. It calls no other window function.
//! voicen_lib::overlay_class::
//!   set_click_through(hwnd: HWND, on: bool) -> Result<(), Option<i32>>
//!       // the one writer of the click-through bit on a shown overlay-class window: on = a raw
//!       // GWL_EXSTYLE write ORing WS_EX_TRANSPARENT | WS_EX_LAYERED, off = clearing
//!       // WS_EX_TRANSPARENT (WS_EX_LAYERED may stay); every other bit unchanged; idempotent;
//!       // never a tao setter (overlay.md inv. 3), no activation, no show or hide.
//! ```
//!
//! The Wry app is a plain `tauri::Builder::default().any_thread()` on the release context with
//! `set_assets` replaced by a test page (`TrialPage`: a control block at the top left, a text
//! block under it, the rest of the window transparent; a mousedown turns a block `DOWN_RGB`, the
//! page's receipt of a click) and the CSP off. The trial page itself (T002) is not used here.
//! Having no tray, the app's run callback prevents `ExitRequested { code: None }` itself (the
//! product's `on_run_event` does it only while the tray exists), so destroying a test's only
//! window does not end the loop under its driver. A driver's waits go through `Waits`: after
//! the first failed one the later ones return at once, so a red test ends with its own report,
//! not with the watchdog.
#![cfg(windows)]

mod timing_support;
mod win32_support;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{
    AppHandle, Assets, Context, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry,
};
use timing_support::{eventually, holds_for, measure, HANG};
use voicen_core::audio::AudioBuffer;
use voicen_core::diag::Log;
use voicen_core::test_support::TempDir;
use voicen_core::vad::silero_model::SILERO_MODEL;
use voicen_core::vad::SpeechSpans;
use voicen_lib::call_subtitles_trial::{self, ClickThroughPoll, LABEL, POLL_INTERVAL, URL};
use voicen_lib::overlay_class;
use voicen_whisper::SileroDetector;
use win32_support::{
    class_of, foreground, precondition, send, serial, Keys, Shape, TestWindow, VK_MASK, VK_MENU,
};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, GetDC, GetMonitorInfoW, GetPixel, MonitorFromPoint, ReleaseDC, CLR_INVALID,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    MOUSE_EVENT_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, PeekMessageW, RegisterClassW, SetCursorPos,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, TranslateMessage, WindowFromPoint,
    GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, MSG, PM_REMOVE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOZORDER, WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

/// A test identifier: WebView2's profile goes under it, not under the release one.
const IDENTIFIER: &str = "dev.voicen.test.callsubtitlestrial";

/// How long a state is watched after it showed (a bounded negative): a late activation, a late
/// style rewrite, a late hide.
const SETTLE: Duration = Duration::from_secs(2);

/// The driver's report after the loop returned.
const REPORT_WAIT: Duration = Duration::from_secs(20);

/// The exe ends with code 3 if one test's loop has not returned by then.
const WATCHDOG: Duration = Duration::from_secs(240);

/// The control block (the dismiss control of R12), the text block, and what a mousedown turns
/// either to: far from every system colour and from each other, so a pixel of one on screen is the
/// page's paint.
const CTL_RGB: (u8, u8, u8) = (40, 90, 200);
const PAGE_RGB: (u8, u8, u8) = (32, 160, 64);
const DOWN_RGB: (u8, u8, u8) = (200, 40, 40);

/// The backdrop's colour (as the indicator test's): far from white and from the page's colours.
const BACKDROP_RGB: (u8, u8, u8) = (200, 40, 200);

const WHITE: (u8, u8, u8) = (255, 255, 255);

/// Where the page's parts are, as percent of the window's width and height: the control block
/// is 0..20 % across and 0..20 % down, the text block 0..100 % across and 20..50 % down, the rest
/// (from 60 % down) is transparent. Percent so that no size of the window is assumed.
const CTL_AT: (i32, i32) = (10, 10);
const TEXT_AT: (i32, i32) = (50, 35);
const CLEAR_AT: (i32, i32) = (50, 85);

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
                "call_subtitles_trial watchdog: `{test}`: the event loop did not return within \
                 {WATCHDOG:?}; ending the test exe"
            ));
            std::process::exit(3);
        }
    });
    Watchdog(Some(tx))
}

// ---- the app -------------------------------------------------------------------------------

/// The test page: transparent `html` and `body`; a control block ([`CTL_RGB`]) at the top left
/// and a text block (transparent until `text_after`, then [`PAGE_RGB`]; at once when `None`)
/// under it. A mousedown on a block turns that block [`DOWN_RGB`].
struct TrialPage {
    text_after: Option<Duration>,
}

impl TrialPage {
    fn html(&self) -> String {
        let (cr, cg, cb) = CTL_RGB;
        let (pr, pg, pb) = PAGE_RGB;
        let (dr, dg, db) = DOWN_RGB;
        let (text_bg, late) = match self.text_after {
            None => (format!("rgb({pr},{pg},{pb})"), String::new()),
            Some(after) => (
                "transparent".to_string(),
                format!(
                    "setTimeout(function(){{document.getElementById('text').style.background=\
                     'rgb({pr},{pg},{pb})';}},{});",
                    after.as_millis()
                ),
            ),
        };
        format!(
            "<!doctype html><html style=\"background:transparent\"><head>\
             <meta charset=\"utf-8\"></head>\
             <body style=\"margin:0;width:100vw;height:100vh;background:transparent;\
             overflow:hidden\">\
             <div id=\"ctl\" style=\"position:absolute;left:0;top:0;width:20vw;height:20vh;\
             background:rgb({cr},{cg},{cb})\"></div>\
             <div id=\"text\" style=\"position:absolute;left:0;top:20vh;width:100vw;height:30vh;\
             background:{text_bg}\"></div>\
             <script>['ctl','text'].forEach(function(id){{\
             document.getElementById(id).addEventListener('mousedown',function(){{\
             document.getElementById(id).style.background='rgb({dr},{dg},{db})';}});}});\
             {late}</script></body></html>"
        )
    }
}

impl Assets<Wry> for TrialPage {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        key.as_ref()
            .ends_with(".html")
            .then(|| Cow::Owned(self.html().into_bytes()))
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "a panic without a message".to_string())
}

/// Ends the loop with `code` from inside a main-thread task.
fn end_loop(handle: &AppHandle<Wry>, code: i32) {
    let inner = handle.clone();
    let _ = handle.run_on_main_thread(move || inner.exit(code));
}

/// Runs one Wry app over `page` (serial, with a watchdog), starts `driver` on `Ready` and returns
/// its report. The driver's panic ends the loop and is re-raised here.
#[track_caller]
fn run<T: Send + 'static>(
    name: &'static str,
    page: impl Assets<Wry> + 'static,
    driver: impl FnOnce(AppHandle<Wry>, Arc<Log>) -> T + Send + 'static,
) -> T {
    let _serial = serial();
    let _watchdog = watchdog(name);
    let dir = TempDir::new();
    let log = voicen_lib::diag::start(dir.path().join("logs"), Box::new(|_| {}));
    let mut context: Context<Wry> = tauri::generate_context!(test = true);
    context.config_mut().identifier = IDENTIFIER.to_string();
    context.config_mut().app.security.csp = None;
    // Plain `cargo test` has no `custom-protocol` feature, so `WebviewUrl::App` resolves against
    // `build.dev_url`: without this the window would load WebView2's error page, never `page`.
    context.config_mut().build.dev_url = None;
    context.set_assets(Box::new(page));
    let app = tauri::Builder::default()
        .any_thread()
        .build(context)
        .expect("the Wry app builds");
    let (tx, rx) = mpsc::channel();
    let mut driver = Some(driver);
    let code = app.run_return(move |handle, event| {
        // The product keeps its loop when its last window is destroyed only because it has a
        // tray (`on_run_event` prevents `ExitRequested { code: None }` while the tray exists).
        // This bare app has none, so tauri-runtime-wry 2.12.1 (lib.rs, `Destroyed` of the last
        // window) would end the loop under the driver when a test destroys its only window (the
        // variant test destroys the production window, then builds the variant on a loop that
        // is gone). `end_loop`'s `exit(0)` is `ExitRequested { code: Some(0) }` and still ends it.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = &event
        {
            api.prevent_exit();
        }
        if matches!(event, RunEvent::Ready) {
            if let Some(driver) = driver.take() {
                let handle = handle.clone();
                let log = Arc::clone(&log);
                let tx = tx.clone();
                thread::spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        driver(handle.clone(), log)
                    }));
                    let result = result.map_err(|p| panic_text(p.as_ref()));
                    end_loop(&handle, 0);
                    let _ = tx.send(result);
                });
            }
        }
    });
    match rx.recv_timeout(REPORT_WAIT) {
        Ok(Ok(report)) => report,
        Ok(Err(message)) => panic!("T-303 `{name}`: the driver failed: {message}"),
        Err(err) => panic!(
            "T-303 `{name}`: the driver sent no report ({err}); run_return code {code} (the loop \
             ended before the driver finished)"
        ),
    }
}

/// The waits of one driver, in order. Once one has failed, every later wait returns `false` at
/// once: one failure costs one `HANG` (120 s), not one per later step, so a red driver ends with
/// its own report instead of the 240 s [`WATCHDOG`] (which ends the whole exe with only its own
/// line and runs none of the file's later tests). `failed` names the first wait that failed.
#[derive(Debug, Default)]
struct Waits {
    failed: Option<&'static str>,
}

impl Waits {
    fn until(&mut self, step: &'static str, cond: impl FnMut() -> bool) -> bool {
        if self.failed.is_some() {
            return false;
        }
        let held = eventually(cond);
        if !held {
            self.failed = Some(step);
        }
        held
    }
}

// ---- raw Win32 facts -----------------------------------------------------------------------

fn to_hwnd(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

fn window_raw(window: &WebviewWindow<Wry>) -> isize {
    window.hwnd().expect("the window's handle").0 as isize
}

fn is_visible(raw: isize) -> bool {
    // SAFETY: IsWindowVisible only reads the window's style bit.
    unsafe { IsWindowVisible(to_hwnd(raw)) }.as_bool()
}

fn ex_style(raw: isize) -> u32 {
    // SAFETY: GetWindowLongPtrW reads the window's extended style; no message is sent.
    (unsafe { GetWindowLongPtrW(to_hwnd(raw), GWL_EXSTYLE) }) as u32
}

fn style(raw: isize) -> u32 {
    // SAFETY: GetWindowLongPtrW reads the window's style; no message is sent.
    (unsafe { GetWindowLongPtrW(to_hwnd(raw), GWL_STYLE) }) as u32
}

/// The raw facts of the trial window's overlay-class shape at one moment. Click-through is not
/// part of it (it changes on purpose).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Facts {
    hwnd: isize,
    visible: bool,
    noactivate: bool,
    topmost: bool,
    toolwindow: bool,
    appwindow: bool,
    captioned: bool,
    owned: bool,
    top_level: bool,
}

fn facts(raw: isize) -> Facts {
    let ex = ex_style(raw);
    let hwnd = to_hwnd(raw);
    Facts {
        hwnd: raw,
        visible: is_visible(raw),
        noactivate: ex & WS_EX_NOACTIVATE.0 != 0,
        topmost: ex & WS_EX_TOPMOST.0 != 0,
        toolwindow: ex & WS_EX_TOOLWINDOW.0 != 0,
        appwindow: ex & WS_EX_APPWINDOW.0 != 0,
        captioned: style(raw) & WS_CAPTION.0 == WS_CAPTION.0,
        // SAFETY: both calls only read the window's relations; no message is sent.
        owned: unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.is_invalid()),
        top_level: unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd,
    }
}

/// What a shown trial window lacks of the overlay-class shape: visible, non-activating, topmost,
/// a tool window without APPWINDOW (no taskbar entry, out of Alt+Tab), undecorated, unowned
/// top-level.
fn shape_errors(f: &Facts) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !f.visible {
        missing.push("not visible");
    }
    if !f.noactivate {
        missing.push("no WS_EX_NOACTIVATE (focusable(false))");
    }
    if !f.topmost {
        missing.push("no WS_EX_TOPMOST");
    }
    if !f.toolwindow {
        missing.push("no WS_EX_TOOLWINDOW (listed in Alt+Tab)");
    }
    if f.appwindow {
        missing.push("WS_EX_APPWINDOW set (taskbar entry)");
    }
    if f.captioned {
        missing.push("WS_CAPTION set (decorated)");
    }
    if f.owned {
        missing.push("owned");
    }
    if !f.top_level {
        missing.push("not top-level");
    }
    missing
}

fn window_rect(raw: isize) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a writable local; a stale handle gives an error.
    unsafe { GetWindowRect(to_hwnd(raw), &mut rect) }
        .ok()
        .map(|()| rect)
}

fn width(rect: &RECT) -> i32 {
    rect.right - rect.left
}

fn height(rect: &RECT) -> i32 {
    rect.bottom - rect.top
}

/// The point at `(px, py)` percent of `rect`.
fn at(rect: &RECT, (px, py): (i32, i32)) -> POINT {
    POINT {
        x: rect.left + width(rect) * px / 100,
        y: rect.top + height(rect) * py / 100,
    }
}

/// The dismiss control's rect in screen pixels (the page's control block, as the product's
/// poll is told it): 0..20 % across and 0..20 % down of the window.
fn ctl_rect(rect: &RECT) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.left + width(rect) * 20 / 100,
        bottom: rect.top + height(rect) * 20 / 100,
    }
}

/// The primary monitor's work area and full rect (physical pixels).
fn primary_monitor() -> MONITORINFO {
    // SAFETY: any point; the primary monitor is the default.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info` is writable with its size set.
    precondition(
        "monitor_info",
        unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool(),
        "GetMonitorInfoW on the primary monitor failed",
    );
    info
}

fn inside(outer: &RECT, inner: &RECT) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

/// The top-level window a click at `p` reaches.
fn hit_root(p: POINT) -> isize {
    // SAFETY: any point; the result is a handle or null.
    let hit = unsafe { WindowFromPoint(p) };
    // SAFETY: GetAncestor only reads the window tree.
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    root.0 as isize
}

fn screen_pixel(p: POINT) -> Option<(u8, u8, u8)> {
    // SAFETY: the screen DC, released below on this thread.
    let dc = unsafe { GetDC(None) };
    // SAFETY: a DC from GetDC; any point (outside gives CLR_INVALID).
    let colour = unsafe { GetPixel(dc, p.x, p.y) };
    // SAFETY: the DC GetDC returned on this thread.
    unsafe { ReleaseDC(None, dc) };
    (colour.0 != CLR_INVALID).then(|| {
        let [r, g, b, _] = colour.0.to_le_bytes();
        (r, g, b)
    })
}

fn near(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    const TOLERANCE: u8 = 24;
    a.0.abs_diff(b.0) <= TOLERANCE
        && a.1.abs_diff(b.1) <= TOLERANCE
        && a.2.abs_diff(b.2) <= TOLERANCE
}

/// Whether the screen at `p` shows `rgb` now (one read, no wait: waits go through [`Waits`], and
/// a `holds_for` over it stays bounded by its own span).
fn pixel_near(p: POINT, rgb: (u8, u8, u8)) -> bool {
    screen_pixel(p).is_some_and(|c| near(c, rgb))
}

fn mouse(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn move_cursor(p: POINT) {
    // SAFETY: a plain screen point.
    let moved = unsafe { SetCursorPos(p.x, p.y) }.is_ok();
    precondition(
        "sendinput",
        moved,
        format!("SetCursorPos({}, {}) failed", p.x, p.y),
    );
}

fn mouse_button(down: bool) {
    let flags = if down {
        MOUSEEVENTF_LEFTDOWN
    } else {
        MOUSEEVENTF_LEFTUP
    };
    let inserted = send(&[mouse(flags)]);
    precondition(
        "sendinput",
        inserted == 1,
        format!("SendInput inserted {inserted} of 1 mouse event"),
    );
}

/// A left click at `p`.
fn click(p: POINT) {
    move_cursor(p);
    mouse_button(true);
    mouse_button(false);
}

/// A left-button drag from `from` by `(dx, dy)` in steps.
fn drag(from: POINT, dx: i32, dy: i32) {
    move_cursor(from);
    mouse_button(true);
    for step in 1..=10 {
        move_cursor(POINT {
            x: from.x + dx * step / 10,
            y: from.y + dy * step / 10,
        });
        thread::sleep(Duration::from_millis(20));
    }
    mouse_button(false);
}

// ---- the foreground ------------------------------------------------------------------------

/// The sample count and every window other than the target seen in front.
type Sampled = (u64, Vec<(isize, String)>);

/// Samples `GetForegroundWindow` every 5 ms on its own thread and keeps every window other than
/// `target` it saw in front (with its class), until stopped; it takes one last sample after the
/// stop is seen, so the state at `stop` is always sampled. Without it a stop set inside the 5 ms
/// sleep ended the thread with no sample of a foreground change the caller had just observed
/// (T-303 round 3: CI run 51680848698, `away: []` with the target's focus losses recorded).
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
            let sample = |samples: &mut u64, away: &mut Vec<(isize, String)>| {
                let now = foreground();
                *samples += 1;
                if now.0 as isize != target && !away.iter().any(|(h, _)| *h == now.0 as isize) {
                    away.push((now.0 as isize, class_of(now)));
                }
            };
            while !stop_thread.load(Ordering::SeqCst) {
                sample(&mut samples, &mut away);
                thread::sleep(Duration::from_millis(5));
            }
            // The last sample: taken after `stop`, so it sees the foreground as it was when
            // the caller stopped the sampler.
            sample(&mut samples, &mut away);
            (samples, away)
        });
        ForegroundSampler {
            stop,
            thread: Some(thread),
        }
    }

    fn stop(mut self) -> Sampled {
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

/// A target window in front (asserted loudly by `front`) and a sampler on it.
struct Front {
    target: TestWindow,
    raw: isize,
    losses_before: usize,
    sampler: ForegroundSampler,
}

fn front() -> Front {
    let target = TestWindow::open(Shape::TopLevel);
    target.front();
    let raw = target.hwnd().0 as isize;
    let losses_before = target.focus_losses().len();
    let sampler = ForegroundSampler::start(raw);
    Front {
        target,
        raw,
        losses_before,
        sampler,
    }
}

/// What the foreground did while a `Front` was sampled.
#[derive(Debug, Default)]
struct ForegroundFacts {
    samples: u64,
    away: Vec<(isize, String)>,
    focus_losses: Vec<(u32, usize)>,
}

impl Front {
    fn finish(self) -> ForegroundFacts {
        self.finish_awaiting_loss(false).0
    }

    /// T-332: [`Front::finish`], then, when `await_loss`, one bounded positive wait
    /// (`eventually`, so at most [`HANG`]) for a focus loss of the target recorded after
    /// `losses_before`. For a target that has just lost the foreground: the one read of
    /// `finish` is ordered after a drain of the target's thread that began after it
    /// (`TestWindow::focus_losses`), but a deactivation Windows queued only after that read
    /// is still missed by it. Hands back the facts with `focus_losses` as read after the wait,
    /// the losses of the first read (the one `finish` makes) and whether the wait saw a loss
    /// (`None`: the wait was not made). The failure branch reads them so: empty at the first
    /// read and non-empty after the wait is the late queueing; empty after the whole bound
    /// means Windows sent the target nothing, and T-332's root cause is wrong.
    fn finish_awaiting_loss(
        self,
        await_loss: bool,
    ) -> (ForegroundFacts, Vec<(u32, usize)>, Option<bool>) {
        let (samples, away) = self.sampler.stop();
        let losses_before = self.losses_before;
        let new_losses = |target: &TestWindow| {
            target
                .focus_losses()
                .get(losses_before..)
                .map(<[_]>::to_vec)
                .unwrap_or_default()
        };
        let first_read = new_losses(&self.target);
        let awaited = if await_loss {
            Some(eventually(|| !new_losses(&self.target).is_empty()))
        } else {
            None
        };
        let focus_losses = if awaited == Some(true) {
            new_losses(&self.target)
        } else {
            first_read.clone()
        };
        (
            ForegroundFacts {
                samples,
                away,
                focus_losses,
            },
            first_read,
            awaited,
        )
    }
}

/// The one foreground verdict of every test here: the target was in front at every sample and
/// lost neither focus nor activation. `Err` says what happened. T001 failure branch: the same
/// verdict must be `Err` for a variant that takes the foreground
/// (`a_variant_that_takes_the_foreground_fails_the_foreground_verdict`).
fn foreground_kept(fg: &ForegroundFacts) -> Result<(), String> {
    if fg.samples == 0 {
        return Err("the sampler never ran".to_string());
    }
    if !fg.away.is_empty() {
        return Err(format!(
            "the foreground left the target ({} samples); in front meanwhile: {:?}",
            fg.samples, fg.away
        ));
    }
    if !fg.focus_losses.is_empty() {
        return Err(format!(
            "the target lost focus or activation: {:?}",
            fg.focus_losses
        ));
    }
    Ok(())
}

// ---- a backdrop and a pixel sampler (T-270's) ----------------------------------------------

unsafe extern "system" fn backdrop_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the message unchanged to the default procedure, which paints the class
    // brush on WM_ERASEBKGND.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A visible, non-activating, solid-colour top-level window on its own pumping thread (the trial
/// window is topmost, so it paints above it).
struct Backdrop {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Backdrop {
    #[track_caller]
    fn open(rect: RECT, rgb: (u8, u8, u8)) -> Backdrop {
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let thread = thread::spawn(move || backdrop_thread(rect, rgb, &tx, &stop_thread));
        match rx.recv_timeout(REPORT_WAIT) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => panic!("premise: the backdrop window was not created: {err}"),
            Err(err) => panic!("premise: the backdrop thread did not answer: {err}"),
        }
        Backdrop {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn make_backdrop(rect: RECT, (r, g, b): (u8, u8, u8)) -> windows::core::Result<HWND> {
    // SAFETY: the process's own module handle.
    let module = unsafe { GetModuleHandleW(None) }?;
    let instance = HINSTANCE(module.0);
    // SAFETY: a plain brush; the class keeps it for the life of the process.
    let brush = unsafe {
        CreateSolidBrush(COLORREF(
            u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16,
        ))
    };
    let class = WNDCLASSW {
        lpfnWndProc: Some(backdrop_proc),
        hInstance: instance,
        hbrBackground: brush,
        lpszClassName: w!("VoicenT303Backdrop"),
        ..WNDCLASSW::default()
    };
    // SAFETY: a valid class description; a second registration of the name fails and the first
    // one (the same colour, every backdrop of this file) stays.
    let _ = unsafe { RegisterClassW(&class) };
    // SAFETY: the class above, static strings, no owner; WS_EX_NOACTIVATE keeps the foreground
    // where it is.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("VoicenT303Backdrop"),
            w!(""),
            WS_POPUP | WS_VISIBLE,
            rect.left,
            rect.top,
            width(&rect),
            height(&rect),
            None,
            None,
            Some(instance),
            None,
        )
    }
}

fn backdrop_thread(
    rect: RECT,
    rgb: (u8, u8, u8),
    tx: &mpsc::Sender<Result<(), String>>,
    stop: &AtomicBool,
) {
    let hwnd = match make_backdrop(rect, rgb) {
        Ok(hwnd) => hwnd,
        Err(err) => {
            let _ = tx.send(Err(err.to_string()));
            return;
        }
    };
    let _ = tx.send(Ok(()));
    while !stop.load(Ordering::SeqCst) {
        let mut msg = MSG::default();
        // SAFETY: `msg` is valid and writable; this thread's own queue.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    // SAFETY: the window this thread created, destroyed once on its own thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// One screen sample: the colour read, `None` when the point is off-screen.
type Rgb = Option<(u8, u8, u8)>;

/// Reads the pixel at one point every 2 ms on its own thread and keeps every sample, until
/// stopped.
struct PixelSampler {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Rgb>>>,
    thread: Option<JoinHandle<()>>,
}

impl PixelSampler {
    fn start(point: POINT) -> PixelSampler {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (stop_thread, seen_thread) = (Arc::clone(&stop), Arc::clone(&seen));
        let thread = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                let sample = screen_pixel(point);
                seen_thread
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(sample);
                thread::sleep(Duration::from_millis(2));
            }
        });
        PixelSampler {
            stop,
            seen,
            thread: Some(thread),
        }
    }

    /// The newest sample's colour.
    fn latest(&self) -> Option<(u8, u8, u8)> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .copied()
            .flatten()
    }

    fn stop(mut self) -> Vec<Rgb> {
        self.halt();
        std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PixelSampler {
    fn drop(&mut self) {
        self.halt();
    }
}

// ---- a built, shown trial window -----------------------------------------------------------

/// The trial window built through the production `build_hidden` and shown through the
/// production `show`, with its handle read once.
fn open_trial(handle: &AppHandle<Wry>, log: &Log) -> (WebviewWindow<Wry>, isize) {
    let window = call_subtitles_trial::build_hidden(handle).expect("the trial window builds");
    assert_eq!(window.label(), LABEL, "the trial window's label");
    let raw = window_raw(&window);
    assert!(
        !is_visible(raw),
        "premise: build_hidden showed the window (only `show` may)"
    );
    assert!(
        call_subtitles_trial::show(&window, log),
        "`show` reported a failed restyle"
    );
    (window, raw)
}

// ==== the shape and the show keep the foreground ==============================================

#[test]
fn the_trial_window_has_the_overlay_class_shape_and_the_show_keeps_the_foreground() {
    // T001 / invariant: built hidden, restyled and shown only through overlay_class; no action
    // on it changes GetForegroundWindow. With a TestWindow in front (asserted loudly) the window
    // is built and shown: visible, topmost, a tool window without APPWINDOW, undecorated, unowned
    // top-level, non-activating; the facts hold for SETTLE (nothing rewrites the styles or hides
    // it); the target is in front at every 5 ms sample and got no focus loss. Bite:
    // `focusable(true)` or a missing `focusable(false)` (no WS_EX_NOACTIVATE, an activating
    // show), a tao `show()` / `set_focus()` / `set_always_on_top` on the shown window, WS_EX_APPWINDOW
    // left set, decorations kept, the window shown by `build_hidden` itself.
    let report = run(
        "the_trial_window_has_the_overlay_class_shape_and_the_show_keeps_the_foreground",
        TrialPage { text_after: None },
        move |handle, log| {
            let front = front();
            let (_window, raw) = open_trial(&handle, &log);
            let first = facts(raw);
            let stable = holds_for(SETTLE, || facts(raw) == first);
            (first, stable, front.finish())
        },
    );
    let (first, stable, fg) = report;
    timing_support::report(&format!(
        "T-303 shape: {first:?}, stable {stable}, foreground {:?}",
        foreground_kept(&fg)
    ));
    assert_eq!(
        shape_errors(&first),
        Vec::<&str>::new(),
        "the shown trial window lacks its shape: {first:?}"
    );
    assert!(
        stable,
        "within {SETTLE:?} the trial window's facts changed: {first:?}"
    );
    assert_eq!(foreground_kept(&fg), Ok(()), "the show took the foreground");
}

// ==== (1) edge resize =========================================================================

#[test]
fn an_edge_resize_changes_the_size_and_leaves_the_foreground_and_the_ex_style() {
    // T001 (1): with click-through off, a SendInput drag on the right edge and then on the bottom
    // edge (the native hit-test of an undecorated, resizable window) changes the window's size by
    // about the drag; the extended style is the same before and after (tao rewrote nothing, the
    // overlay-class shape still holds); the target keeps the foreground at every sample and loses
    // no focus. Bite: `resizable(false)` (the size stays), a resize that activates the window
    // (foreground verdict), a style rewrite on the resize (ex-style differs), WS_EX_TRANSPARENT
    // left on (the drag lands on the target below).
    let report = run(
        "an_edge_resize_changes_the_size_and_leaves_the_foreground_and_the_ex_style",
        TrialPage { text_after: None },
        move |handle, log| {
            let front = front();
            let (_window, raw) = open_trial(&handle, &log);
            overlay_class::set_click_through(to_hwnd(raw), false).expect("click-through off");
            let ex_before = ex_style(raw);
            let before = window_rect(raw).expect("the trial window's rect");
            let monitor = primary_monitor().rcWork;
            let room = inside(&monitor, &before) && before.right + 120 < monitor.right;
            let mut waits = Waits::default();
            // The right edge: 2 px inside it, half way down.
            let right_edge = POINT {
                x: before.right - 2,
                y: before.top + height(&before) / 2,
            };
            let hit_right = hit_root(right_edge);
            drag(right_edge, 80, 0);
            let wider = waits.until("the right-edge drag widened the window", || {
                window_rect(raw).is_some_and(|r| width(&r) >= width(&before) + 40)
            });
            let mid = window_rect(raw).expect("rect after the right edge");
            // The bottom edge: 2 px inside it, half way across.
            drag(
                POINT {
                    x: mid.left + width(&mid) / 2,
                    y: mid.bottom - 2,
                },
                0,
                60,
            );
            let taller = waits.until("the bottom-edge drag heightened the window", || {
                window_rect(raw).is_some_and(|r| height(&r) >= height(&mid) + 30)
            });
            let after = window_rect(raw).expect("rect after the bottom edge");
            let ex_after = ex_style(raw);
            let shape = facts(raw);
            (
                (room, monitor),
                (wider, taller, waits),
                (before, mid, after),
                (hit_right, raw),
                (ex_before, ex_after),
                shape,
                front.finish(),
            )
        },
    );
    let (
        (room, monitor),
        (wider, taller, waits),
        (before, mid, after),
        (hit_right, raw),
        (ex_before, ex_after),
        shape,
        fg,
    ) = report;
    timing_support::report(&format!(
        "T-303 edge resize: before {before:?}, after right {mid:?}, after bottom {after:?}, \
         ex-style {ex_before:#x} -> {ex_after:#x}, hit at the right edge {hit_right:#x} (trial \
         {raw:#x}), first failed wait {:?}, foreground {:?}",
        waits.failed,
        foreground_kept(&fg)
    ));
    assert!(
        room,
        "premise: no room on the primary work area {monitor:?} to widen the window: {before:?}"
    );
    assert!(
        wider,
        "the right-edge drag did not widen the window: before {before:?}, after {mid:?}; the \
         top-level window at the drag's start was {hit_right:#x} (the trial window is {raw:#x})"
    );
    assert!(
        taller,
        "the bottom-edge drag did not heighten the window: before {mid:?}, after {after:?}"
    );
    assert_eq!(
        ex_after, ex_before,
        "the edge resize changed the extended style (tao rewrote GWL_EXSTYLE): {ex_before:#x} -> \
         {ex_after:#x}"
    );
    assert_eq!(
        shape_errors(&shape),
        Vec::<&str>::new(),
        "after the resize the window lost its shape: {shape:?}"
    );
    assert_eq!(
        foreground_kept(&fg),
        Ok(()),
        "the edge resize took the foreground ({fg:?})"
    );
}

// ==== (2) click-through with a clickable control ==============================================

#[test]
fn click_through_passes_clicks_off_the_control_and_the_control_takes_its_click_without_the_foreground(
) {
    // T001 (2), R12: with click-through on (WS_EX_TRANSPARENT | WS_EX_LAYERED set by
    // `overlay_class::set_click_through`) and the product's `ClickThroughPoll` running, told the
    // control block's rect: (a) at the text block a hit test reaches the window below (the
    // target, moved under the text block) and a click there never reaches the page (its pixel
    // stays); (b) with the cursor moved into the control's rect the poll clears WS_EX_TRANSPARENT,
    // the hit test then reaches the trial window, a click reaches the page (the control's pixel
    // turns DOWN_RGB); (c) the foreground is the target at every sample throughout and no focus
    // is lost; (d) with the cursor moved out the bit is back on and every other extended-style
    // bit is what it was. Bite: a poll that never clears the bit (the click never arrives), one
    // that never sets it back, `WS_EX_TRANSPARENT` never set (the hit test reaches the trial
    // window off the control), a toggle through a tao setter or one that rewrites other bits
    // (ex-style differs), a click-through window that takes the activation.
    let report = run(
        "click_through_passes_clicks_off_the_control_and_the_control_takes_its_click_without_the_foreground",
        TrialPage { text_after: None },
        move |handle, log| {
            let front = front();
            let (_window, raw) = open_trial(&handle, &log);
            let rect = window_rect(raw).expect("the trial window's rect");
            // The window below: the target, over the trial window's area.
            let below = front.target.hwnd();
            // SAFETY: a window of this process; no activation, no z-order change.
            let placed = unsafe {
                SetWindowPos(
                    below,
                    None,
                    rect.left - 40,
                    rect.top - 40,
                    width(&rect) + 80,
                    height(&rect) + 80,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            }
            .is_ok();
            front.target.front();
            overlay_class::set_click_through(to_hwnd(raw), true).expect("click-through on");
            let ex_on = ex_style(raw);
            let poll = ClickThroughPoll::start(raw, move || window_rect(raw).map(|r| ctl_rect(&r)));
            let (text, ctl) = (at(&rect, TEXT_AT), at(&rect, CTL_AT));
            let mut waits = Waits::default();
            move_cursor(text);
            let painted = waits.until("the page's blocks painted", || {
                pixel_near(text, PAGE_RGB) && pixel_near(ctl, CTL_RGB)
            });
            let seen = (screen_pixel(text), screen_pixel(ctl));
            let on_off_control =
                waits.until("WS_EX_TRANSPARENT on with the cursor off the control", || {
                    ex_style(raw) & WS_EX_TRANSPARENT.0 != 0
                });
            let hit_off_control = hit_root(text);
            click(text);
            let page_untouched =
                holds_for(Duration::from_millis(500), || pixel_near(text, PAGE_RGB));
            move_cursor(ctl);
            let cleared = waits.until("WS_EX_TRANSPARENT cleared in the control", || {
                ex_style(raw) & WS_EX_TRANSPARENT.0 == 0
            });
            let ex_off = ex_style(raw);
            let hit_on_control = hit_root(ctl);
            click(ctl);
            let received = waits.until("the control's click reached the page", || {
                pixel_near(ctl, DOWN_RGB)
            });
            let ctl_after = screen_pixel(ctl);
            move_cursor(text);
            let restored = waits.until("WS_EX_TRANSPARENT back on off the control", || {
                ex_style(raw) & WS_EX_TRANSPARENT.0 != 0
            });
            let ex_back = ex_style(raw);
            let kept = holds_for(SETTLE, || foreground().0 as isize == front.raw);
            drop(poll);
            (
                (placed, rect),
                (painted, seen, ctl_after),
                on_off_control,
                (hit_off_control, below.0 as isize),
                page_untouched,
                (cleared, ex_on, ex_off),
                (hit_on_control, raw),
                received,
                (restored, ex_back),
                (kept, waits),
                front.finish(),
            )
        },
    );
    let (
        (placed, rect),
        (painted, seen, ctl_after),
        on_off_control,
        (hit_off_control, below),
        page_untouched,
        (cleared, ex_on, ex_off),
        (hit_on_control, raw),
        received,
        (restored, ex_back),
        (kept, waits),
        fg,
    ) = report;
    timing_support::report(&format!(
        "T-303 click-through: window {rect:?} {raw:#x}, below {below:#x}, pixels (text, control) \
         {seen:?}, control after its click {ctl_after:?}, ex-style on {ex_on:#x} off {ex_off:#x} \
         back {ex_back:#x}, hit off the control {hit_off_control:#x}, hit on it \
         {hit_on_control:#x}, first failed wait {:?}, foreground {:?}",
        waits.failed,
        foreground_kept(&fg)
    ));
    assert!(
        placed,
        "premise: the target could not be moved under the window"
    );
    assert!(
        painted,
        "premise: the page's blocks are not painted with click-through on (text, control read \
         {seen:?}, want {PAGE_RGB:?} and {CTL_RGB:?}; ex-style {ex_on:#x})"
    );
    assert!(
        ex_on & WS_EX_TRANSPARENT.0 != 0 && ex_on & WS_EX_LAYERED.0 != 0,
        "set_click_through(true) did not set WS_EX_TRANSPARENT | WS_EX_LAYERED: {ex_on:#x}"
    );
    assert!(
        on_off_control,
        "with the cursor off the control the poll did not leave WS_EX_TRANSPARENT on"
    );
    assert_eq!(
        hit_off_control, below,
        "with click-through on, a point on the text block reaches {hit_off_control:#x}, not the \
         window below {below:#x} (the trial window is {raw:#x})"
    );
    assert!(
        page_untouched,
        "a click off the control reached the page although click-through was on"
    );
    assert!(
        cleared,
        "with the cursor in the control's rect the poll did not clear WS_EX_TRANSPARENT within \
         the hang bound (POLL_INTERVAL {POLL_INTERVAL:?}): {ex_off:#x}"
    );
    assert_eq!(
        ex_off,
        ex_on & !WS_EX_TRANSPARENT.0,
        "clearing click-through changed an extended-style bit other than WS_EX_TRANSPARENT: \
         {ex_on:#x} -> {ex_off:#x}"
    );
    assert_eq!(
        hit_on_control, raw,
        "with WS_EX_TRANSPARENT cleared (ex-style {ex_off:#x}) a point on the control reaches \
         {hit_on_control:#x}, not the trial window {raw:#x}"
    );
    assert!(
        received,
        "the click on the dismiss control did not reach the page (its mousedown pixel never \
         showed; read {ctl_after:?}, want {DOWN_RGB:?})"
    );
    assert!(
        restored,
        "with the cursor moved out of the control's rect the poll did not set WS_EX_TRANSPARENT \
         back: {ex_back:#x}"
    );
    assert_eq!(
        ex_back, ex_on,
        "after leaving the control the extended style is not what it was with click-through on"
    );
    assert!(
        kept,
        "after the control's click the target is not the foreground window ({fg:?})"
    );
    assert_eq!(
        foreground_kept(&fg),
        Ok(()),
        "a click-through click or the control's click took the foreground"
    );
}

#[test]
fn set_click_through_flips_only_the_transparent_bit_and_is_idempotent() {
    // T001 (2), invariant "every click-through change a raw WS_EX_TRANSPARENT | WS_EX_LAYERED
    // write inside overlay_class.rs": on sets both bits, off clears WS_EX_TRANSPARENT; every
    // other bit of the extended style, the window's visibility and its facts stay; twice in a row
    // is the same as once; the foreground is unchanged. Bite: a toggle that clears or sets
    // another bit (WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TOOLWINDOW), one that hides or shows
    // the window, a non-idempotent XOR instead of set/clear, a toggle that activates the window.
    let report = run(
        "set_click_through_flips_only_the_transparent_bit_and_is_idempotent",
        TrialPage { text_after: None },
        move |handle, log| {
            let front = front();
            let (_window, raw) = open_trial(&handle, &log);
            let hwnd = to_hwnd(raw);
            let mut steps = Vec::new();
            for on in [true, true, false, false, true, false] {
                let result = overlay_class::set_click_through(hwnd, on);
                steps.push((on, result, ex_style(raw), facts(raw)));
            }
            (steps, front.finish())
        },
    );
    let (steps, fg) = report;
    let rest = |ex: u32| ex & !(WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0);
    let base = rest(steps[0].2);
    for (on, result, ex, shape) in &steps {
        assert_eq!(*result, Ok(()), "set_click_through({on}) failed");
        assert_eq!(
            ex & WS_EX_TRANSPARENT.0 != 0,
            *on,
            "set_click_through({on}): WS_EX_TRANSPARENT is {:#x}",
            ex & WS_EX_TRANSPARENT.0
        );
        if *on {
            assert!(
                ex & WS_EX_LAYERED.0 != 0,
                "set_click_through(true) left WS_EX_LAYERED off: {ex:#x}"
            );
        }
        assert_eq!(
            rest(*ex),
            base,
            "set_click_through({on}) changed another bit: {ex:#x}"
        );
        assert_eq!(
            shape_errors(shape),
            Vec::<&str>::new(),
            "set_click_through({on}) broke the shape: {shape:?}"
        );
    }
    assert_eq!(foreground_kept(&fg), Ok(()), "a toggle took the foreground");
}

#[test]
fn the_click_through_poll_runs_every_50_ms() {
    // R12: the cursor-in-rect poll is 50 ms. Pinned as the shell's constant (no clock reading
    // decides anything here, T-201). Bite: another interval.
    assert_eq!(POLL_INTERVAL, Duration::from_millis(50));
}

// ==== (3) transparency and topmost ============================================================

#[test]
fn the_transparent_window_shows_the_backdrop_through_and_never_white_from_the_first_frame() {
    // T001 (3), the T-270 first-frames pattern over a coloured backdrop: the page's text block
    // appears late (1 s after load); two points are sampled every 2 ms from before the show:
    // (A) in the text block: from the first sample that is not the backdrop on, no sample is
    // near white, and it settles on the page's colour; (B) in the transparent part of the
    // window: every sample is the backdrop's colour (the window is see-through from the first
    // frame, no white or black surface at any time). Bite: `transparent(true)` missing (white
    // or black at B), a `background_color` that is opaque, a page surface painted before its
    // first frame, a shown window with no WS_EX_LAYERED / DWM composition for the alpha.
    let report = run(
        "the_transparent_window_shows_the_backdrop_through_and_never_white_from_the_first_frame",
        TrialPage {
            text_after: Some(Duration::from_millis(1000)),
        },
        move |handle, log| {
            let work = primary_monitor().rcWork;
            let _backdrop = Backdrop::open(work, BACKDROP_RGB);
            let window =
                call_subtitles_trial::build_hidden(&handle).expect("the trial window builds");
            let raw = window_raw(&window);
            let rect = window_rect(raw).expect("the trial window's rect");
            let (a, b) = (at(&rect, TEXT_AT), at(&rect, CLEAR_AT));
            let mut waits = Waits::default();
            let backdrop_up = inside(&work, &rect)
                && waits.until("the backdrop under both points", || {
                    pixel_near(a, BACKDROP_RGB) && pixel_near(b, BACKDROP_RGB)
                });
            let (sa, sb) = (PixelSampler::start(a), PixelSampler::start(b));
            let shown = call_subtitles_trial::show(&window, &log);
            let held_a = waits.until("the text block painted", || {
                sa.latest().is_some_and(|p| near(p, PAGE_RGB))
            }) && holds_for(SETTLE, || sa.latest().is_some_and(|p| near(p, PAGE_RGB)));
            let held_b = holds_for(SETTLE, || {
                sb.latest().is_some_and(|p| near(p, BACKDROP_RGB))
            });
            (
                rect,
                work,
                backdrop_up,
                shown,
                held_a,
                held_b,
                sa.stop(),
                sb.stop(),
            )
        },
    );
    let (rect, work, backdrop_up, shown, held_a, held_b, samples_a, samples_b) = report;
    timing_support::report(&format!(
        "T-303 first frames: {} samples at the text block, {} at the transparent part",
        samples_a.len(),
        samples_b.len()
    ));
    assert!(
        backdrop_up,
        "premise: the backdrop is not under both sample points, or the window {rect:?} is outside \
         the work area {work:?}"
    );
    assert!(shown, "`show` reported a failed restyle");
    let first = samples_a
        .iter()
        .position(|p| p.is_some_and(|p| !near(p, BACKDROP_RGB)));
    assert!(
        first.is_some(),
        "premise: the text block never painted in {} samples",
        samples_a.len()
    );
    assert!(
        held_a,
        "premise: the text block's colour {PAGE_RGB:?} never held (last sample {:?})",
        samples_a.last()
    );
    let white_a = samples_a[first.unwrap_or(0)..]
        .iter()
        .filter(|p| p.is_some_and(|p| near(p, WHITE)))
        .count();
    assert_eq!(
        white_a,
        0,
        "the text block's area showed white after its first frame (first non-backdrop sample \
         {first:?} of {}: {:?})",
        samples_a.len(),
        first.and_then(|i| samples_a.get(i))
    );
    let opaque_b: Vec<&Rgb> = samples_b
        .iter()
        .filter(|p| !p.is_some_and(|p| near(p, BACKDROP_RGB)))
        .collect();
    let first_opaque_b = samples_b
        .iter()
        .position(|p| !p.is_some_and(|p| near(p, BACKDROP_RGB)));
    assert!(
        held_b && opaque_b.is_empty(),
        "the transparent part of the window did not show the backdrop {BACKDROP_RGB:?} through \
         (held for {SETTLE:?}: {held_b}): {} of {} samples were something else, the first at \
         sample {first_opaque_b:?}: {:?}, the last {:?}",
        opaque_b.len(),
        samples_b.len(),
        opaque_b.first(),
        opaque_b.last()
    );
}

/// Turns the target into a borderless window covering the whole primary monitor (a full-screen
/// browser's shape), on the window's own thread's behalf (style and position writes only).
fn make_borderless_fullscreen(hwnd: HWND) -> bool {
    let monitor = primary_monitor().rcMonitor;
    // SAFETY: a window of this process; a style write and a frame change, no activation.
    let wrote = unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize) };
    // SAFETY: the same window; no activation, no z-order change.
    let placed = unsafe {
        SetWindowPos(
            hwnd,
            None,
            monitor.left,
            monitor.top,
            width(&monitor),
            height(&monitor),
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER,
        )
    }
    .is_ok();
    wrote != 0 && placed
}

#[test]
fn the_trial_window_stays_topmost_over_a_borderless_full_screen_window() {
    // T001 (3), R11: the shown window (click-through off, so a hit test sees it) stays on top of
    // a borderless full-screen window that is then brought to the foreground (the shape of a
    // full-screen browser): it keeps WS_EX_TOPMOST, a hit test at its centre reaches it, and the
    // full-screen window, not the trial window, is the foreground at every sample. Bite: a
    // window without `always_on_top` / WS_EX_TOPMOST (the hit test reaches the full-screen
    // window), a topmost flag a later restyle clears, a window that takes the foreground back.
    let report = run(
        "the_trial_window_stays_topmost_over_a_borderless_full_screen_window",
        TrialPage { text_after: None },
        move |handle, log| {
            let (_window, raw) = open_trial(&handle, &log);
            overlay_class::set_click_through(to_hwnd(raw), false).expect("click-through off");
            let rect = window_rect(raw).expect("the trial window's rect");
            let full = front();
            let covered = make_borderless_fullscreen(full.target.hwnd());
            full.target.front();
            let centre = at(&rect, (50, 50));
            let screen = primary_monitor().rcMonitor;
            let under = inside(&screen, &rect);
            let kept = holds_for(SETTLE, || {
                foreground().0 as isize == full.raw
                    && ex_style(raw) & WS_EX_TOPMOST.0 != 0
                    && hit_root(centre) == raw
            });
            let hit = hit_root(centre);
            let topmost = ex_style(raw) & WS_EX_TOPMOST.0 != 0;
            (
                covered,
                under,
                kept,
                hit,
                raw,
                topmost,
                full.raw,
                full.finish(),
            )
        },
    );
    let (covered, under, kept, hit, raw, topmost, full, fg) = report;
    timing_support::report(&format!(
        "T-303 topmost: trial {raw:#x}, full-screen {full:#x}, hit at the centre {hit:#x}, \
         topmost {topmost}, held {kept}, foreground {:?}",
        foreground_kept(&fg)
    ));
    assert!(covered, "premise: the target could not be made full-screen");
    assert!(
        under,
        "premise: the trial window is not on the primary monitor"
    );
    assert!(topmost, "the trial window lost WS_EX_TOPMOST");
    assert_eq!(
        hit, raw,
        "above a full-screen foreground window a hit test at the trial window's centre reaches \
         {hit:#x}, not the trial window (the full-screen window is {full:#x})"
    );
    assert!(
        kept,
        "the trial window did not stay on top of the full-screen window for {SETTLE:?} (or the \
         full-screen window left the foreground: {fg:?})"
    );
    assert_eq!(
        foreground_kept(&fg),
        Ok(()),
        "the trial window took the foreground back"
    );
}

// ==== (4) failure branch ======================================================================

#[test]
fn a_variant_that_takes_the_foreground_fails_the_foreground_verdict() {
    // T001 failure branch (Acceptance: "a variant that takes the foreground window fails its
    // trial test"). The same `foreground_kept` verdict every test above ends with is `Ok` for the
    // production window and `Err` for a variant built without `focusable(false)` and activated
    // (`focusable(true)`, `show`, `set_focus`; when this process holds no foreground rights the
    // activation goes through the injected-Alt path `bring_to_front` uses, as the other
    // shell tests do): the verdict names the foreign window in front and the target's focus
    // loss. The test drives the variant itself, as the production code cannot. Bite: a verdict
    // that ignores `away`, one that ignores the target's focus losses, a sampler that never
    // runs, `foreground_kept` returning `Ok(())` at once.
    // T-332: the target's losses are read through the drain barrier (`TestWindow::focus_losses`)
    // and then, only when the variant took the foreground (`took`), waited for once more, for
    // at most `HANG` (`Front::finish_awaiting_loss`); the last assertion is unchanged. Its two
    // waits for `took` can already use the 240 s `WATCHDOG`, so a variant that did not take the
    // foreground is not waited for. The report line prints both full `ForegroundFacts` (the
    // verdict stops at `away`, so it never showed the losses); the last assertion's message shows
    // the losses at the first read and after the wait: empty then non-empty is the late
    // queueing, empty after the whole bound means Windows sent the target nothing (then T-332's
    // root cause is wrong).
    let report = run(
        "a_variant_that_takes_the_foreground_fails_the_foreground_verdict",
        TrialPage { text_after: None },
        move |handle, log| {
            // The production window first: clean.
            let front_ok = front();
            let (window, _raw) = open_trial(&handle, &log);
            let production = holds_for(Duration::from_millis(500), || {
                foreground().0 as isize == front_ok.raw
            });
            let production_fg = front_ok.finish();
            window.destroy().expect("destroy the production window");

            // The variant: focusable, activated.
            let front_bad = front();
            let bad = WebviewWindowBuilder::new(
                &handle,
                "call-subtitles-trial-variant",
                WebviewUrl::App(URL.into()),
            )
            .decorations(false)
            .shadow(false)
            .resizable(true)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(true)
            .focusable(true)
            .visible(false)
            .build()
            .expect("the variant builds");
            let bad_raw = window_raw(&bad);
            bad.show().expect("the variant shows");
            let _ = bad.set_focus();
            let took = eventually(|| foreground().0 as isize == bad_raw) || {
                // No foreground rights for this process: the injected-Alt path.
                let mut alt = Keys::press(&[VK_MENU]);
                // SAFETY: a live window of this process.
                let _ = unsafe { SetForegroundWindow(to_hwnd(bad_raw)) };
                let in_front = eventually(|| foreground().0 as isize == bad_raw);
                let _ = send(&[
                    win32_support::key(VK_MASK, false),
                    win32_support::key(VK_MASK, true),
                ]);
                alt.release(&[VK_MENU]);
                in_front
            };
            let (bad_fg, bad_first_read, bad_loss_awaited) = front_bad.finish_awaiting_loss(took);
            (
                production,
                production_fg,
                took,
                bad_raw,
                bad_fg,
                bad_first_read,
                bad_loss_awaited,
            )
        },
    );
    let (production, production_fg, took, bad_raw, bad_fg, bad_first_read, bad_loss_awaited) =
        report;
    timing_support::report(&format!(
        "T-303 failure branch: production verdict {:?}, facts {production_fg:?}; variant \
         {bad_raw:#x} took the foreground {took}, verdict {:?}, facts {bad_fg:?}; the variant's \
         losses at the first read {bad_first_read:?}, a loss came within the wait \
         {bad_loss_awaited:?}",
        foreground_kept(&production_fg),
        foreground_kept(&bad_fg)
    ));
    assert!(
        production,
        "premise: the production window did not keep the target in front ({production_fg:?})"
    );
    assert_eq!(
        foreground_kept(&production_fg),
        Ok(()),
        "the verdict is not clean for the production window"
    );
    assert!(
        took,
        "premise: the focusable variant did not take the foreground"
    );
    let verdict = foreground_kept(&bad_fg);
    assert!(
        verdict.is_err(),
        "the foreground verdict passed a variant that took the foreground: {bad_fg:?}"
    );
    assert!(
        bad_fg.away.iter().any(|(h, _)| *h == bad_raw),
        "the verdict does not name the variant window in front: {bad_fg:?}"
    );
    // The variant's losses after the wait: the facts' own list, named for the message.
    let bad_after_wait = &bad_fg.focus_losses;
    assert!(
        !bad_fg.focus_losses.is_empty(),
        "the target recorded no focus loss when the variant took the foreground: losses at the \
         first read {bad_first_read:?}, after one bounded wait ({HANG:?}) {bad_after_wait:?}; a \
         loss came within the wait: {bad_loss_awaited:?} (`None`: the wait was not made). Empty \
         after the whole bound: Windows sent the target nothing (T-332)"
    );
}

// ==== (5) the Silero detection step, timed ====================================================

/// `VOICEN_SILERO_TEST_MODEL` names the directory the CI fetch step filled (`ci.yml` "Fetch the
/// Silero VAD model (T-043)", before "Test the shell").
const MODEL_VAR: &str = "VOICEN_SILERO_TEST_MODEL";

/// 16 kHz mono s16le speech (the id phrase of voicen-whisper's Silero clips, 2.7 s).
const SPEECH: &[u8] =
    include_bytes!("../../crates/voicen-whisper/tests/clips/speech-id-phrase.s16le");

const SAMPLE_RATE: usize = 16_000;

/// The cutter's step (R4): a 2 s window.
const WINDOW_SAMPLES: usize = 2 * SAMPLE_RATE;

fn model_path() -> PathBuf {
    let dir = std::env::var_os(MODEL_VAR).unwrap_or_else(|| {
        panic!("{MODEL_VAR} is not set: the CI fetch step must fetch the Silero model before this test (a missing model is a failure, never a skip)")
    });
    let path = Path::new(&dir).join(SILERO_MODEL.file_name);
    assert!(
        path.is_file(),
        "{MODEL_VAR} has no {} (the fetch step did not run or failed)",
        SILERO_MODEL.file_name
    );
    path
}

#[test]
fn the_time_of_one_speech_detection_step_over_two_seconds_is_printed() {
    // T001 (5), R4, #511: `SileroDetector::open` on the CI-fetched model (a missing model is a
    // failure), `speech_spans` over a 2 s 16 kHz cut of the id-phrase clip, timed with
    // `timing_support::measure` over a few runs and printed as a `subtitles-detect-timing:` line
    // (budget 50 ms per track; print only, no ceiling, F-013). The step must really run: every
    // run returns spans, and the same spans. Bite: a missing model passing as a skip, a step
    // that returns no spans for speech (an empty buffer, a wrong cut), a line never printed.
    let samples: Vec<i16> = SPEECH
        .as_chunks::<2>()
        .0
        .iter()
        .take(WINDOW_SAMPLES)
        .map(|&b| i16::from_le_bytes(b))
        .collect();
    assert_eq!(
        samples.len(),
        WINDOW_SAMPLES,
        "the clip is shorter than 2 s"
    );
    let audio = AudioBuffer::from_16k_mono(samples);
    let detector = SileroDetector::open(&model_path())
        .unwrap_or_else(|e| panic!("opening the fetched Silero model failed: {e:?}"));
    let mut runs = Vec::new();
    let mut first_spans = None;
    for _ in 0..5 {
        let (spans, took) = measure(|| detector.speech_spans(&audio));
        let spans = spans.unwrap_or_else(|e| panic!("speech_spans failed: {e:?}"));
        assert!(!spans.is_empty(), "no speech span in 2 s of the id phrase");
        match &first_spans {
            None => first_spans = Some(spans),
            Some(first) => assert_eq!(&spans, first, "the same audio gave different spans"),
        }
        runs.push(took);
    }
    let cpus = thread::available_parallelism().map_or(0, |n| n.get());
    timing_support::report(&format!(
        "subtitles-detect-timing: {:.2} s window, runs {runs:?}, budget 50 ms per track (printed, \
         no ceiling), available parallelism {cpus}",
        WINDOW_SAMPLES as f64 / SAMPLE_RATE as f64
    ));
}
