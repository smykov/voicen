//! T-274: the failure arms of the shared executor `overlay_class::execute` (T-247), driven
//! straight through a fake `OverlayClassThread` on tauri's mock runtime, for both
//! overlay-class windows' labels (`overlay::LABEL`, `call_indicator::LABEL`). Windows CI only
//! (decision #5). Why: `docs/decisions/overlay.md` "One helper and one executor for the class";
//! owner decisions #385 (Q1 a: the shared rule through `execute` with each window's LABEL; each
//! window's own one-line `post_destroyed` / `on_destroy_start` stay review-only).
//!
//! Guarantees (one test per row and per label, named `<case>::<label>`):
//! - build error: `execute` returns true, writes exactly one `overlay_failed` line with the OS
//!   code, the reducer goes back to `Absent`, the slot stays empty;
//! - build panic: the same with no OS code (the panic is caught);
//! - emit error / emit panic: true and exactly one line (with / without the code);
//! - destroy fails once and tauri still knows the label: true, one line, the window is back in
//!   its slot, no `Destroyed` posted;
//! - destroy fails once and tauri no longer knows the label: true, one line, exactly one
//!   `Destroyed` for the current generation, the slot stays empty, `on_destroy_start` ran once;
//! - destroy panics: true, one line;
//! - controls: a build, an emit and a destroy that succeed return false and write no line.
//!
//! Error fakes fail exactly one call (F-024): the scripted destroy fails on its first call and
//! succeeds afterwards, so a second call that re-raises the error cannot hide a swallowed one.
//! The log is a real `Log` in a temp dir, read back as lines; no clock is read.
//!
//! The seam (production code): `OverlayClassThread` and `execute` are `pub`, and
//! `OverlayClassThread::destroy` takes `&self`.
#![cfg(windows)]

use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::{App, AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use voicen_core::clock::{FakeClock, LocalOffset};
use voicen_core::diag::{Log, LogConfig};
use voicen_core::overlay::{OverlayLifecycle, WindowAction, WindowPhase};
use voicen_core::test_support::TempDir;
use voicen_lib::overlay_class::{execute, OverlayClassThread};
use voicen_lib::{call_indicator, overlay};

/// The OS codes the scripted errors carry (raw values; only their identity matters).
const BUILD_CODE: i32 = 1411;
const EMIT_CODE: i32 = 1412;
const DESTROY_CODE: i32 = 1413;

/// A window label the fake serves: one marker type per real window.
trait Label {
    const NAME: &'static str;
}

struct Overlay;
struct Indicator;

impl Label for Overlay {
    const NAME: &'static str = overlay::LABEL;
}

impl Label for Indicator {
    const NAME: &'static str = call_indicator::LABEL;
}

struct Utc;

impl LocalOffset for Utc {
    fn seconds_east(&self, _t: std::time::SystemTime) -> i32 {
        0
    }
}

/// What one scripted call does.
#[derive(Clone, Copy)]
enum Step {
    Ok,
    Err(i32),
    Panic,
}

fn io_error(code: i32) -> tauri::Error {
    tauri::Error::Io(std::io::Error::from_raw_os_error(code))
}

/// The fake window thread. Its window and label live on a real mock app.
struct Fake<L: Label> {
    _app: App<MockRuntime>,
    handle: AppHandle<MockRuntime>,
    logs: PathBuf,
    _dir: TempDir,
    log: Log,
    lifecycle: OverlayLifecycle,
    window: Option<WebviewWindow<MockRuntime>>,
    /// What the next `build` does; `Ok` hands out `built`.
    build_step: Step,
    built: Option<WebviewWindow<MockRuntime>>,
    emit_step: Step,
    /// The first destroy call does this, every later one succeeds (F-024).
    destroy_first: Mutex<Option<Step>>,
    destroy_calls: AtomicUsize,
    destroy_started: usize,
    posted: Mutex<Vec<u64>>,
    _label: PhantomData<L>,
}

impl<L: Label> Fake<L> {
    fn new() -> Fake<L> {
        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("mock app builds");
        let handle = app.handle().clone();
        let dir = TempDir::new();
        let logs = dir.path().join("logs");
        let log = Log::open(
            logs.clone(),
            Arc::new(FakeClock::at(
                UNIX_EPOCH + Duration::from_secs(1_791_115_200),
            )),
            Arc::new(Utc),
            LogConfig::default(),
            Box::new(|_| {}),
        );
        Fake {
            _app: app,
            handle,
            logs,
            _dir: dir,
            log,
            lifecycle: OverlayLifecycle::new(),
            window: None,
            build_step: Step::Ok,
            built: None,
            emit_step: Step::Ok,
            destroy_first: Mutex::new(None),
            destroy_calls: AtomicUsize::new(0),
            destroy_started: 0,
            posted: Mutex::new(Vec::new()),
            _label: PhantomData,
        }
    }

    /// A real mock window carrying this fake's label (tauri knows the label until it is freed).
    fn window_with_label(&self) -> WebviewWindow<MockRuntime> {
        WebviewWindowBuilder::new(&self.handle, L::NAME, WebviewUrl::App("index.html".into()))
            .build()
            .expect("mock window builds")
    }

    /// Takes the reducer through a shown state (`Build`) so the window is `Live`, generation 1.
    fn live(&mut self) {
        let action = self.lifecycle.on_visible(1, true);
        assert!(matches!(action, WindowAction::Build(_)), "primed a build");
        assert_eq!(self.lifecycle.phase(), WindowPhase::Live);
    }

    /// Takes a live reducer through a hidden state (`Destroy`): phase `Destroying`.
    fn destroying(&mut self) {
        self.live();
        let action = self.lifecycle.on_visible(2, false);
        assert_eq!(action, WindowAction::Destroy, "primed a destroy");
        assert_eq!(self.lifecycle.phase(), WindowPhase::Destroying);
    }

    /// The `overlay_failed` lines written so far.
    fn failed_lines(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.logs.join("voicen.log")).unwrap_or_default();
        text.lines()
            .filter(|line| line.contains(" kind=overlay_failed"))
            .map(str::to_string)
            .collect()
    }

    fn posted(&self) -> Vec<u64> {
        self.posted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn run_step(step: Step) -> tauri::Result<()> {
    match step {
        Step::Ok => Ok(()),
        Step::Err(code) => Err(io_error(code)),
        Step::Panic => panic!("scripted overlay-class panic"),
    }
}

impl<L: Label> OverlayClassThread<MockRuntime> for Fake<L> {
    const LABEL: &'static str = L::NAME;

    fn app(&self) -> &AppHandle<MockRuntime> {
        &self.handle
    }

    fn log(&self) -> &Log {
        &self.log
    }

    fn lifecycle(&mut self) -> &mut OverlayLifecycle {
        &mut self.lifecycle
    }

    fn window(&mut self) -> &mut Option<WebviewWindow<MockRuntime>> {
        &mut self.window
    }

    fn build(&mut self) -> tauri::Result<WebviewWindow<MockRuntime>> {
        run_step(self.build_step)?;
        Ok(self.built.take().expect("a window scripted for the build"))
    }

    fn emit(&self) -> tauri::Result<()> {
        run_step(self.emit_step)
    }

    fn destroy(&self, _window: &WebviewWindow<MockRuntime>) -> tauri::Result<()> {
        let first = self.destroy_calls.fetch_add(1, Ordering::SeqCst) == 0;
        let step = if first {
            self.destroy_first
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .unwrap_or(Step::Ok)
        } else {
            Step::Ok
        };
        run_step(step)
    }

    fn on_destroy_start(&mut self) {
        self.destroy_started += 1;
    }

    fn post_destroyed(&self, generation: u64) {
        self.posted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(generation);
    }
}

/// Asserts exactly one `overlay_failed` line, with `os_code` (`None`: no code on the line).
fn assert_one_line<L: Label>(fake: &Fake<L>, os_code: Option<i32>) {
    let lines = fake.failed_lines();
    assert_eq!(lines.len(), 1, "exactly one overlay_failed line: {lines:?}");
    let line = &lines[0];
    match os_code {
        Some(code) => assert!(
            line.ends_with(&format!(" kind=overlay_failed os_code={code}")),
            "the line carries os_code={code}: {line:?}"
        ),
        None => assert!(
            line.ends_with(" kind=overlay_failed"),
            "the line carries no os code: {line:?}"
        ),
    }
}

fn build_ok<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    fake.built = Some(fake.window_with_label());
    let failed = execute(&mut fake, WindowAction::Build(1));
    assert!(!failed, "a build that succeeds is not a failure");
    assert!(fake.window.is_some(), "the built window is in its slot");
    assert!(fake.failed_lines().is_empty(), "no line for a good build");
    assert_eq!(fake.lifecycle.phase(), WindowPhase::Live);
}

fn build_error<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    fake.build_step = Step::Err(BUILD_CODE);
    let failed = execute(&mut fake, WindowAction::Build(1));
    assert!(failed, "a failed build is reported failed");
    assert_one_line(&fake, Some(BUILD_CODE));
    assert!(fake.window.is_none(), "no window after a failed build");
    assert_eq!(fake.lifecycle.phase(), WindowPhase::Absent);
}

fn build_panic<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    fake.build_step = Step::Panic;
    let failed = execute(&mut fake, WindowAction::Build(1));
    assert!(failed, "a build that panics is reported failed");
    assert_one_line(&fake, None);
    assert!(fake.window.is_none(), "no window after a build panic");
    assert_eq!(fake.lifecycle.phase(), WindowPhase::Absent);
}

fn emit_ok<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    let failed = execute(&mut fake, WindowAction::Emit(2));
    assert!(!failed, "an emit that succeeds is not a failure");
    assert!(fake.failed_lines().is_empty(), "no line for a good emit");
}

fn emit_error<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    fake.emit_step = Step::Err(EMIT_CODE);
    let failed = execute(&mut fake, WindowAction::Emit(2));
    assert!(failed, "a failed emit is reported failed");
    assert_one_line(&fake, Some(EMIT_CODE));
    assert_eq!(fake.lifecycle.phase(), WindowPhase::Live);
}

fn emit_panic<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.live();
    fake.emit_step = Step::Panic;
    let failed = execute(&mut fake, WindowAction::Emit(2));
    assert!(failed, "an emit that panics is reported failed");
    assert_one_line(&fake, None);
}

fn destroy_ok<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.destroying();
    fake.window = Some(fake.window_with_label());
    let failed = execute(&mut fake, WindowAction::Destroy);
    assert!(!failed, "a destroy that succeeds is not a failure");
    assert!(fake.failed_lines().is_empty(), "no line for a good destroy");
    assert!(fake.window.is_none(), "the destroyed window left its slot");
    assert!(fake.posted().is_empty(), "no Destroyed from the thread");
    assert_eq!(fake.destroy_started, 1);
}

fn destroy_error_label_kept<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.destroying();
    fake.window = Some(fake.window_with_label());
    *fake.destroy_first.lock().expect("script") = Some(Step::Err(DESTROY_CODE));
    let failed = execute(&mut fake, WindowAction::Destroy);
    assert!(failed, "a failed destroy is reported failed");
    assert_one_line(&fake, Some(DESTROY_CODE));
    assert!(
        fake.handle.get_webview_window(L::NAME).is_some(),
        "tauri still knows the label"
    );
    assert!(fake.window.is_some(), "the window is back in its slot");
    assert!(
        fake.posted().is_empty(),
        "no Destroyed while it still exists"
    );
    assert_eq!(fake.destroy_started, 1);
    assert_eq!(fake.destroy_calls.load(Ordering::SeqCst), 1);
}

fn destroy_error_label_gone<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.destroying();
    let window = fake.window_with_label();
    // tauri frees the label at `Webview::close` (tauri 2.12.1 `manager.on_webview_close`).
    AsRef::<tauri::Webview<MockRuntime>>::as_ref(&window)
        .close()
        .expect("close the mock webview");
    assert!(
        fake.handle.get_webview_window(L::NAME).is_none(),
        "the label is free"
    );
    fake.window = Some(window);
    *fake.destroy_first.lock().expect("script") = Some(Step::Err(DESTROY_CODE));
    let failed = execute(&mut fake, WindowAction::Destroy);
    assert!(failed, "a failed destroy is reported failed");
    assert_one_line(&fake, Some(DESTROY_CODE));
    assert_eq!(
        fake.posted(),
        vec![1],
        "one Destroyed for the current generation"
    );
    assert!(fake.window.is_none(), "a gone window is not put back");
    assert_eq!(fake.destroy_started, 1, "on_destroy_start ran once");
    assert_eq!(fake.destroy_calls.load(Ordering::SeqCst), 1);
}

fn destroy_panic<L: Label>() {
    let mut fake = Fake::<L>::new();
    fake.destroying();
    fake.window = Some(fake.window_with_label());
    *fake.destroy_first.lock().expect("script") = Some(Step::Panic);
    let failed = execute(&mut fake, WindowAction::Destroy);
    assert!(failed, "a destroy that panics is reported failed");
    assert_one_line(&fake, None);
    // The label is still known, so the window goes back and nothing is posted.
    assert!(fake.window.is_some(), "the window is back in its slot");
    assert!(fake.posted().is_empty());
}

/// One `#[test]` per label for each case.
macro_rules! both_windows {
    ($($case:ident),+ $(,)?) => {
        $(
            mod $case {
                #[test]
                fn overlay() {
                    super::$case::<super::Overlay>();
                }

                #[test]
                fn call_indicator() {
                    super::$case::<super::Indicator>();
                }
            }
        )+
    };
}

both_windows!(
    build_ok,
    build_error,
    build_panic,
    emit_ok,
    emit_error,
    emit_panic,
    destroy_ok,
    destroy_error_label_kept,
    destroy_error_label_gone,
    destroy_panic,
);
