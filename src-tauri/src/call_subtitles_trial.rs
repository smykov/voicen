//! The subtitles trial window (T-303, spec 008 G01; research R11, R12; decisions #462,
//! #509-#511). Throwaway: it exists only behind the hidden launch argument
//! `--subtitles-trial` (`LaunchArgs::subtitles_trial`, read once by `lib.rs`) and is removed
//! in T004.
//!
//! - [`build_hidden`] builds the window like the call indicator
//!   (`call_indicator::IndicatorThread::build_window`), but resizable and transparent, and
//!   never shows it.
//! - [`show`] restyles and shows it only through `overlay_class` (one
//!   `ShowWindow(SW_SHOWNOACTIVATE)`); no tao setter runs on it afterwards
//!   (`docs/decisions/overlay.md` inv. 3).
//! - [`ClickThroughPoll`] is R12's cursor-in-rect poll: every [`POLL_INTERVAL`] it turns
//!   click-through off while the cursor is inside the control rect and on otherwise, only
//!   through `overlay_class::set_click_through`.
//! - [`start`] (the app's path, `--subtitles-trial` only) runs all of it on its own
//!   `call-subtitles-trial` thread. The control rect is not reported by the page (no IPC
//!   command, no capability): it is a fixed bar along the window's top edge,
//!   [`CONTROL_BAR_HEIGHT`] logical pixels high and as wide as the window, which the page
//!   (`src/routes/call-subtitles-trial`) lays out to match. The bar holds the warning and
//!   its dismiss control, and it includes the top edge, so the window can be resized there.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use voicen_core::diag::Log;
use windows::Win32::Foundation::{HWND, POINT, RECT};

use crate::overlay_class::{self, overlay_failed};

/// The trial window's label.
pub const LABEL: &str = "call-subtitles-trial";

/// The page's app URL (`src/routes/call-subtitles-trial`), as `call_indicator`'s URL.
pub const URL: &str = "call-subtitles-trial";

/// R12: how often the cursor is compared with the control rect.
pub const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The control bar's height in logical pixels (CSS pixels of the page at 100 % zoom): the
/// page's warning bar with its dismiss control, along the window's top edge.
pub const CONTROL_BAR_HEIGHT: i32 = 40;

/// The window title (not shown: no decorations, no taskbar button).
const TITLE: &str = "Voicen";

/// The window's size at build, in logical pixels.
const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 180.0;

/// Builds the trial window hidden: `IndicatorThread::build_window`'s builder with
/// `resizable(true)` and `transparent(true)` and no background colour, centred on the
/// monitor. It is never shown here; only [`show`] shows it.
pub fn build_hidden<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(URL.into()))
        .title(TITLE)
        .inner_size(WIDTH, HEIGHT)
        .center()
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()
}

/// Shows the hidden trial window through `overlay_class::reveal_with` and
/// `overlay_class::show_no_activate` with [`overlay_class::SUBTITLES_TRIAL`] (one
/// `ShowWindow(SW_SHOWNOACTIVATE)`, no placement). `true` when the restyle succeeded; a
/// failure writes its one `overlay_failed` line there. No tao call follows.
pub fn show<R: Runtime>(window: &WebviewWindow<R>, log: &Log) -> bool {
    overlay_class::reveal_with(
        window,
        WebviewWindow::hwnd,
        |hwnd| {
            overlay_class::show_no_activate(hwnd, &overlay_class::SUBTITLES_TRIAL, |_| Ok(()), log)
        },
        log,
    )
    .is_some()
}

/// R12's poll on its own thread: every [`POLL_INTERVAL`] it reads the cursor
/// (`GetCursorPos`) and the control rect (`dismiss`, screen pixels; `None` = unknown, so
/// click-through stays on) and calls `overlay_class::set_click_through(hwnd, !inside)`,
/// only when the wanted state differs from the last one written (a failed write is tried
/// again at the next tick). It calls no other window function. Drop stops and joins it.
pub struct ClickThroughPoll {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ClickThroughPoll {
    pub fn start(
        hwnd: isize,
        dismiss: impl Fn() -> Option<RECT> + Send + 'static,
    ) -> ClickThroughPoll {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("call-subtitles-trial-poll".into())
            .spawn(move || poll(hwnd, &dismiss, &stopped))
            .ok();
        ClickThroughPoll {
            stop: Some(stop),
            thread,
        }
    }
}

impl Drop for ClickThroughPoll {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn poll(hwnd: isize, dismiss: &dyn Fn() -> Option<RECT>, stopped: &mpsc::Receiver<()>) {
    let window = HWND(hwnd as *mut std::ffi::c_void);
    let mut written: Option<bool> = None;
    loop {
        let on = !cursor().is_some_and(|p| dismiss().is_some_and(|r| contains(&r, p)));
        if written != Some(on) && overlay_class::set_click_through(window, on).is_ok() {
            written = Some(on);
        }
        match stopped.recv_timeout(POLL_INTERVAL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn cursor() -> Option<POINT> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT::default();
    // SAFETY: `point` is a writable local.
    unsafe { GetCursorPos(&mut point) }.ok().map(|()| point)
}

fn contains(rect: &RECT, p: POINT) -> bool {
    rect.left <= p.x && p.x < rect.right && rect.top <= p.y && p.y < rect.bottom
}

/// The control bar of the window `hwnd` in screen pixels: its full width, from its top edge
/// [`CONTROL_BAR_HEIGHT`] logical pixels down at the window's DPI. `None` when the window's
/// rect or DPI cannot be read.
fn control_bar(hwnd: isize) -> Option<RECT> {
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let window = HWND(hwnd as *mut std::ffi::c_void);
    let mut rect = RECT::default();
    // SAFETY: `rect` is a writable local; a stale handle gives an error.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    // SAFETY: any handle; an invalid one returns 0.
    let dpi = unsafe { GetDpiForWindow(window) };
    if dpi == 0 {
        return None;
    }
    let height = CONTROL_BAR_HEIGHT.saturating_mul(dpi as i32) / 96;
    Some(RECT {
        bottom: rect.top.saturating_add(height).min(rect.bottom),
        ..rect
    })
}

/// The app's trial (`--subtitles-trial` only, called once by `lib.rs::run`): on its own
/// `call-subtitles-trial` thread builds the window hidden, shows it and runs a
/// [`ClickThroughPoll`] over its control bar until the window is destroyed. A failed build
/// or thread start writes one `overlay_failed` line; the app runs on without the window.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let Some(log) = app.try_state::<Arc<Log>>().map(|log| Arc::clone(&log)) else {
        return;
    };
    let thread_app = app.clone();
    let thread_log = Arc::clone(&log);
    let spawned = std::thread::Builder::new()
        .name("call-subtitles-trial".into())
        .spawn(move || run(&thread_app, &thread_log));
    if let Err(err) = spawned {
        overlay_failed(&log, err.raw_os_error());
    }
}

fn run<R: Runtime>(app: &AppHandle<R>, log: &Log) {
    let window = match build_hidden(app) {
        Ok(window) => window,
        Err(err) => {
            overlay_failed(log, crate::diag::io_os_code(&err));
            return;
        }
    };
    let (destroyed, wait) = mpsc::channel::<()>();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            let _ = destroyed.send(());
        }
    });
    show(&window, log);
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let raw = hwnd.0 as isize;
    let _poll = ClickThroughPoll::start(raw, move || control_bar(raw));
    // Until the window is destroyed (the process's end ends it otherwise).
    let _ = wait.recv();
}
