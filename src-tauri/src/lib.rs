#![cfg(not(any(test, doctest)))]
// Line 1 (T-092, F-002): under --cfg test or doctest this crate is empty, so no cargo selector or
// spelling (--lib, --all-targets, --doc, rustdoc -- --test) builds shell code into a test exe that
// build.rs does not configure. Shell tests live in src-tauri/tests/*.rs. make check compares this
// line byte for byte (scripts/ci/shell-test-layout.sh, docs/decisions/ci-toolchain.md).
// T-201: the shell clock ban (the package lint config file) is for the tests; product code reads the clock.
// This one owned allow (the owned-lines list under scripts/ci) is the lib's whole exemption.
#![allow(clippy::disallowed_methods)]

use std::sync::Arc;

use tauri::{App, AppHandle, Builder, Context, Manager, RunEvent, Runtime};
use voicen_core::autostart::Autostart;
use voicen_core::diag::{Log, LogEvent, LogsNotice, WarningKind};
use voicen_core::engine::builtin::BuiltinDeps;
use voicen_core::hotkey_registrar::HotkeyRegistrar;
use voicen_core::local_models::catalog::MODELS;
use voicen_core::local_models::download::DiskSpace;
use voicen_core::local_models::service::LocalModels;
use voicen_core::platform::{AudioSource, Clipboard, Notifier};
use voicen_core::secrets::CredentialStore;
use voicen_core::settings::gate::LaunchArgs;
use voicen_core::settings::service::SettingsService;
use voicen_core::settings::LoadOutcome;
use voicen_core::timeouts::Timeouts;
use voicen_core::vad::{SpeechDetector, SpeechSpans, VadError};
use voicen_core::BuildInfo;

#[cfg(windows)]
pub mod autostart;
pub mod call;
pub mod call_indicator;
#[cfg(windows)]
pub mod call_subtitles_trial;
#[cfg(windows)]
pub mod credentials;
pub mod diag;
pub mod dictation;
pub mod history;
pub mod local_models;
pub mod locale;
pub mod logs_folder;
pub mod open_commands;
pub mod overlay;
pub mod overlay_class;
pub mod paths;
pub mod settings_ipc;
pub mod settings_window;
pub mod tray;
pub mod vad;
#[cfg(windows)]
pub mod win;

#[tauri::command]
fn get_build_info() -> BuildInfo {
    voicen_core::build_info()
}

/// The command registration; reached only through [`assemble`] (T-030 J4).
fn commands<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        get_build_info,
        settings_ipc::settings_get,
        settings_ipc::settings_save,
        settings_ipc::settings_speech_languages,
        settings_ipc::settings_list_microphones,
        settings_ipc::settings_test_connection,
        local_models::local_models_list,
        local_models::local_model_download,
        local_models::local_model_cancel_download,
        local_models::local_model_delete,
        overlay::overlay_ready,
        call::calls_list,
        call::calls_get,
        call::calls_copy_markdown,
        call::calls_export,
        call::calls_open_folder,
        call::calls_rename,
        call::calls_rename_speaker,
        call::calls_delete,
        call::calls_transcribe,
        call_indicator::call_indicator_state,
        call_indicator::call_indicator_stop,
        call_indicator::call_indicator_dismiss,
        history::history_get,
        history::history_copy,
        history::history_clear,
        settings_window::settings_open,
        open_commands::open_logs_folder,
        open_commands::open_third_party_notices,
        open_commands::open_project_page
    ])
}

/// The one app wiring of the tests (T-030 J4): [`assemble`] with `service`,
/// `local_models` and `log` as the parts, so the tests get exactly what `run()`
/// gets after its startup side effects: the commands, the managed state, the
/// `settings://changed` bridge, the settings opener thread, the overlay thread, the
/// tray and its language follower. tauri 2.12.1 runs `.setup()` only from `run` /
/// `run_iteration`, never from `build()`, so all of it starts after `build()`.
///
/// `local_models` is the one coordinator behind the local-model commands (T-044);
/// its store is the one `run()` passed to `settings_ipc::load_settings`.
///
/// `log` is the one log (`diag::start`, T-008): managed for `settings_save` (the
/// save line), handed to the bridge, the opener and the tray (their failures are
/// typed warnings).
pub fn build_app<R: Runtime>(
    builder: Builder<R>,
    context: Context<R>,
    service: Arc<SettingsService>,
    local_models: Arc<LocalModels>,
    log: Arc<Log>,
) -> tauri::Result<App<R>> {
    assemble(builder, context, move || {
        Parts::new(service, local_models, log)
    })
}

/// What the startup side effects produce (T-052 invariant 1): the one log
/// (`diag::start`), the one `LocalModels` (its `.part` cleanup ran in `open`) and
/// the settings service (`load_settings`, which may write `settings.json` and
/// reconciles the Run value). [`assemble`] makes them only after tauri's `build()`
/// has run the plugins' setup.
pub struct Parts {
    pub service: Arc<SettingsService>,
    pub local_models: Arc<LocalModels>,
    pub log: Arc<Log>,
    /// The latch of the log's one-time "logs cannot be written" notice (T-054):
    /// `release_parts` gives the log its callback, `wire` manages it and
    /// `dictation::start_dictation` attaches the session. `None` from
    /// [`Parts::new`] ([`build_app`] and the tests manage their own, if any).
    pub logs_notice: Option<Arc<LogsNotice>>,
    /// This process's session (T-024, `diag::begin_session`): `wire` manages it and
    /// `on_run_event`'s `RunEvent::Exit` arm ends it. `None` from [`Parts::new`]
    /// (the tests that need it manage their own).
    pub session_end: Option<diag::SessionEnd>,
}

impl Parts {
    pub fn new(
        service: Arc<SettingsService>,
        local_models: Arc<LocalModels>,
        log: Arc<Log>,
    ) -> Parts {
        Parts {
            service,
            local_models,
            log,
            logs_notice: None,
            session_end: None,
        }
    }

    /// These parts with the latch whose callback the log was given (T-054).
    pub fn with_logs_notice(self, logs_notice: Arc<LogsNotice>) -> Parts {
        Parts {
            logs_notice: Some(logs_notice),
            ..self
        }
    }

    /// These parts with the session `release_parts` began (T-024).
    pub fn with_session_end(self, session_end: diag::SessionEnd) -> Parts {
        Parts {
            session_end: Some(session_end),
            ..self
        }
    }
}

/// The one assembly body of `run()` and the tests (T-052 invariant 1): registers
/// `commands`, builds the app with `context` (tauri runs every plugin's setup inside
/// `build()`: the single-instance plugin decides there, and a second instance never
/// returns from it), only then calls `parts()` (the startup side effects: log,
/// `.part` cleanup, settings load, Run-value reconcile), and wires the result:
/// manages `service`, `local_models`, `log`, the logs-notice latch when the parts
/// carry one (T-054), the session when they carry one (T-024) and the
/// microphones (T-012), starts the model-idle thread over the residency of
/// `local_models` when it has one (T-245), the `settings://changed`
/// bridge, the settings opener thread (`settings_window::request`), the overlay
/// thread with its mailbox (`overlay::part`, `overlay_ready`), the tray
/// (`tray`, built in code, never from `tauri.conf.json`) and its language follower.
/// A `build()` error is returned and `parts` is never called.
///
/// `run()` passes `Builder::default()` with the single-instance plugin registered
/// first; [`build_app`] and the tests never register that plugin (its second-instance
/// path calls `process::exit(0)` inside `build()`).
pub fn assemble<R: Runtime>(
    builder: Builder<R>,
    context: Context<R>,
    parts: impl FnOnce() -> Parts,
) -> tauri::Result<App<R>> {
    let app = commands(builder).build(context)?;
    wire(app.handle(), parts());
    Ok(app)
}

/// Everything that needs the startup side effects' results, on the built app (on
/// the thread that built it): the managed state, the `settings://changed` bridge,
/// the settings opener thread, the overlay thread, the tray with its language
/// follower and, when `local_models` carries a residency, the model-idle thread
/// (`local_models::start_model_idle`, T-245). `run()`
/// starts the dictation session after this (`dictation::start_dictation`, T-006),
/// so the tray exists when it first publishes.
fn wire<R: Runtime>(app: &AppHandle<R>, parts: Parts) {
    let Parts {
        service,
        local_models,
        log,
        logs_notice,
        session_end,
    } = parts;
    if let Some(logs_notice) = logs_notice {
        app.manage(logs_notice);
    }
    if let Some(session_end) = session_end {
        app.manage(session_end);
    }
    app.manage(Arc::clone(&service));
    // The built-in model's idle unload and settings follower (T-017, T-245): over the
    // one residency the coordinator carries (`release_parts` attaches the one the
    // built-in engine loads through), `tick` every 5 s and every saved snapshot into
    // `on_settings`. No residency, no thread. A failed start is logged where it
    // failed (`model_idle_failed`) and the app runs on; dictation is unaffected.
    if let Some(residency) = local_models.residency() {
        let _ = local_models::start_model_idle(residency, &service, &log);
    }
    app.manage(local_models);
    app.manage(Arc::clone(&log));
    app.manage(settings_ipc::Microphones(release_microphones()));
    settings_ipc::spawn_change_bridge(app.clone(), Arc::clone(&service), &log);
    settings_window::start_opener(app, Arc::clone(&log));
    overlay::start(app, Arc::clone(&service), Arc::clone(&log));
    tray::install(app, &service, &log);
}

/// The run-loop callback of `run()` and the real-runtime tests (T-052 invariant 4):
/// - `Ready`: `settings_window::on_ready(app, outcome, launched_by_autostart)`
///   (the opener carries it out and logs a failed open); then, on Windows, the loop
///   thread's session-end hook (`win::end_session::install`, T-145 I1): the first
///   `WM_ENDSESSION(TRUE)` to a window of this thread runs `end_of_process` before
///   tao's handler, which ends the process and skips `RunEvent::Exit` when the message
///   comes inside a nested pump of the loop (a webview being built); there tao's
///   re-entrant `loop_destroyed` panics, and the panic-hook wrapper of the same install
///   ends the process with code 0 and no crash record (T-257);
/// - `ExitRequested { code: None }` (in tauri 2.12.1 only the last window's
///   `Destroyed`) while the tray exists: `prevent_exit`, so closing the settings
///   window, or the overlay's destroy on `Hidden` (T-057), keeps the app;
///   `ExitRequested { code: Some(_) }` (`AppHandle::exit`, the
///   tray "Exit" item) passes, and without a tray nothing is prevented;
/// - `Exit` (the loop ended: after the tray "Exit" item, and on `WM_ENDSESSION(TRUE)`
///   through tao, also the installer's Restart Manager close): `end_of_process`
///   (a no-op when the session-end hook already ran it), then the hook is removed;
/// - everything else: nothing.
pub fn on_run_event<R: Runtime>(
    app: &AppHandle<R>,
    event: RunEvent,
    outcome: &LoadOutcome,
    launched_by_autostart: bool,
) {
    match event {
        RunEvent::Ready => {
            // A failed open is written by the opener thread
            // (`settings_window_failed`). The user's way back is the tray "Settings"
            // item or a second launch; there is no notice for it yet.
            let _ = settings_window::on_ready(app, outcome, launched_by_autostart);
            #[cfg(windows)]
            {
                let handle = app.clone();
                win::end_session::install(Arc::new(move || end_of_process(&handle)));
            }
        }
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            // Without a tray there would be no way to end the process.
            if app.tray_by_id(tray::TRAY_ID).is_some() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            end_of_process(app);
            #[cfg(windows)]
            win::end_session::uninstall();
        }
        _ => {}
    }
}

/// The end of the process, the one body of the `RunEvent::Exit` arm and of the session-end
/// hook (`win::end_session`); every step is a no-op the second time:
/// - first `call::finalize_on_exit` (T-145 I1: the delivery gate exiting, a recording call
///   stopped with `system_end`), so its `call_stopped` line precedes `exited`;
/// - then the managed `diag::SessionEnd`, if any, ends the session once (marker deleted,
///   one `exited` line; T-024 invariant 2, the only clean end);
/// - then the managed `dictation::PendingAudio`, if any, deletes its files (FR-032,
///   T-209); a failure is ignored, the next start's cleanup retries.
fn end_of_process<R: Runtime>(app: &AppHandle<R>) {
    call::finalize_on_exit(app);
    if let Some(session_end) = app.try_state::<diag::SessionEnd>() {
        session_end.end();
    }
    if let Some(pending) = app.try_state::<dictation::PendingAudio>() {
        let _ = pending.0.delete_all();
    }
}

/// The microphones (T-012): cpal over WASAPI, the one source of the device list
/// for `settings_list_microphones` and of the dictation session's captures.
#[cfg(windows)]
fn release_microphones() -> Arc<dyn AudioSource> {
    Arc::new(win::capture::CpalSource::new())
}

#[cfg(not(windows))]
fn release_microphones() -> Arc<dyn AudioSource> {
    compile_error!("the Voicen app runs on Windows only: the microphones are WASAPI endpoints")
}

/// The release key store: Credential Manager, the only one (NFR-04; no fallback).
#[cfg(windows)]
fn release_credentials() -> Arc<dyn CredentialStore> {
    Arc::new(credentials::WinCredentialStore::new())
}

#[cfg(not(windows))]
fn release_credentials() -> Arc<dyn CredentialStore> {
    compile_error!(
        "the Voicen app runs on Windows only: its key store is Credential Manager \
         (NFR-04, decisions #5); there is no other key storage"
    )
}

/// The release logon start entry: the HKCU Run value `Voicen` (T-014).
#[cfg(windows)]
fn release_autostart() -> Arc<dyn Autostart> {
    Arc::new(autostart::WinAutostart::new())
}

#[cfg(not(windows))]
fn release_autostart() -> Arc<dyn Autostart> {
    compile_error!("the Voicen app runs on Windows only: autostart is the HKCU Run value")
}

/// The release free-space probe of the models dir: `GetDiskFreeSpaceExW` (T-044).
#[cfg(windows)]
fn release_disk_space() -> Arc<dyn DiskSpace> {
    Arc::new(local_models::WinDiskSpace)
}

#[cfg(not(windows))]
fn release_disk_space() -> Arc<dyn DiskSpace> {
    compile_error!("the Voicen app runs on Windows only: the disk probe is GetDiskFreeSpaceExW")
}

/// This process's launch arguments, parsed once (T-128): `--autostart` (the Run value
/// started it, T-014), the `--call` switch (spec 007 FR-043) and the hidden
/// `--subtitles-trial` (T-303).
#[cfg(windows)]
fn release_launch_args() -> LaunchArgs {
    LaunchArgs::parse(std::env::args_os())
}

#[cfg(not(windows))]
fn release_launch_args() -> LaunchArgs {
    compile_error!(
        "the Voicen app runs on Windows only: the autostart flag comes from the HKCU \
         Run value"
    )
}

/// The release dictation ports (T-006): the microphones `wire` manages (T-012:
/// the same source as `settings_list_microphones`), the process's one clipboard writer
/// (`clipboard`, shared with the call part, T-142), the paster, the engine of the settings
/// (`engine::engine_for` over `builtin`, the process's one `BuiltinDeps`, T-017), the
/// tray and the overlay through [`dictation::ShellIndicator`], and the
/// `SettingsService`'s own instances: `credentials`, its key store, and `hotkeys`,
/// its hotkey registrar (T-055). `detector` is the dictation half of the one
/// [`release_detector`] load (T-102, T-139). `history` is `run()`'s choice of the
/// transcript sink (T-022).
#[cfg(windows)]
fn release_ports<R: Runtime>(
    app: &AppHandle<R>,
    credentials: Arc<dyn CredentialStore>,
    hotkeys: Arc<win::hotkey::HotkeyRegistrarHandle>,
    clipboard: Arc<dyn Clipboard>,
    detector: Result<Box<dyn SpeechDetector>, VadError>,
    builtin: BuiltinDeps,
    history: dictation::HistorySink,
) -> dictation::DictationPorts {
    dictation::DictationPorts {
        audio: settings_ipc::managed_microphones(app),
        clipboard,
        paster: Arc::new(win::paste::WinPaster::new()),
        engine_factory: None,
        builtin: Some(builtin),
        indicator: Arc::new(dictation::ShellIndicator::new(app)),
        credentials,
        hotkeys,
        detector,
        temp_audio: dictation::pending_store(app, paths::temp_audio_dir()),
        history,
    }
}

#[cfg(not(windows))]
fn release_ports<R: Runtime>(
    _app: &AppHandle<R>,
    _credentials: Arc<dyn CredentialStore>,
    _hotkeys: Arc<win::hotkey::HotkeyRegistrarHandle>,
    _clipboard: Arc<dyn Clipboard>,
    _detector: Result<Box<dyn SpeechDetector>, VadError>,
    _builtin: BuiltinDeps,
    _history: dictation::HistorySink,
) -> dictation::DictationPorts {
    compile_error!(
        "the Voicen app runs on Windows only: the hotkey, microphone, clipboard and paste \
         are Win32 adapters"
    )
}

/// The release call ports (T-128): the two WASAPI track captures, the free-space probe
/// (`GetDiskFreeSpaceExW`), the system monotonic clock, plain track files, the process's
/// one notifier (`notifier`, shared with the dictation session), `<data_dir>/calls`
/// as the default call root, for the Calls window (T-142) the process's one clipboard
/// writer (`clipboard`, the dictation's), the Explorer opener and the native save dialog,
/// and for the pass worker (T-139) the `SettingsService`'s own key store (`credentials`)
/// and the pass half of the one [`release_detector`] load; the tray Exit's question is the
/// system Yes / No box (T-145).
#[cfg(windows)]
fn release_call_ports(
    notifier: Arc<dyn Notifier>,
    clipboard: Arc<dyn Clipboard>,
    credentials: Arc<dyn CredentialStore>,
    detector: Option<Arc<dyn SpeechSpans>>,
) -> call::CallPorts {
    call::CallPorts {
        source: Arc::new(win::track_capture::CpalTrackSource::new()),
        disk: release_disk_space(),
        mono: Arc::new(voicen_core::clock::SystemMonotonic),
        open_track: call::file_opener(),
        notifier,
        calls_root: paths::data_dir().join("calls"),
        clipboard,
        folder: Arc::new(win::shell_open::ShellOpener),
        save: Arc::new(win::save_dialog::WinSaveDialog),
        credentials,
        detector,
        exit_confirm: Arc::new(win::exit_dialog::WinExitConfirm),
    }
}

#[cfg(not(windows))]
fn release_call_ports(
    _notifier: Arc<dyn Notifier>,
    _clipboard: Arc<dyn Clipboard>,
    _credentials: Arc<dyn CredentialStore>,
    _detector: Option<Arc<dyn SpeechSpans>>,
) -> call::CallPorts {
    compile_error!("the Voicen app runs on Windows only: the call tracks are WASAPI captures")
}

/// The process's one clipboard writer (T-142): the FR-10 exclusion formats on every write.
#[cfg(windows)]
fn release_clipboard() -> Arc<dyn Clipboard> {
    Arc::new(win::clipboard::WinClipboard::new())
}

#[cfg(not(windows))]
fn release_clipboard() -> Arc<dyn Clipboard> {
    compile_error!("the Voicen app runs on Windows only: the clipboard is the Win32 clipboard")
}

/// The one load of the bundled speech detector per process (T-102, T-139), from the app's
/// resource directory through [`vad::load_shared`]: the dictation half and the call pass
/// half are clones of one `SileroDetector`. An unresolvable directory counts as an
/// unavailable model, so both sides start on the energy detector.
fn release_detector<R: Runtime>(app: &AppHandle<R>) -> vad::SharedDetector {
    match app.path().resource_dir() {
        Ok(dir) => vad::load_shared(&dir),
        Err(_) => (Err(VadError::Unavailable), None),
    }
}

/// Installs `paths::log_dir()` with the Explorer opener (T-071) for the tray's
/// "Open logs folder"; off Windows nothing is installed and the item does nothing.
#[cfg(windows)]
fn install_logs_folder<R: Runtime>(app: &AppHandle<R>) {
    logs_folder::install(
        app,
        paths::log_dir(),
        Arc::new(win::shell_open::ShellOpener),
    );
}

#[cfg(not(windows))]
fn install_logs_folder<R: Runtime>(_app: &AppHandle<R>) {}

/// Installs About's open targets (T-187): the resource dir (the bundled
/// `THIRD-PARTY-NOTICES.txt`) with the Win32 `ShellExecuteExW` adapter. An
/// unresolvable resource dir installs nothing, so the two commands answer
/// `OpenError`. Off Windows nothing is installed.
#[cfg(windows)]
fn install_open_targets<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(dir) = app.path().resource_dir() {
        open_commands::install(app, dir, Arc::new(win::shell_open::ShellTargetOpener));
    }
}

#[cfg(not(windows))]
fn install_open_targets<R: Runtime>(_app: &AppHandle<R>) {}

/// The instances the `SettingsService` and the dictation session share: the one key
/// store and the one hotkey registrar (T-055: the save's hotkey step is served by
/// the hotkey thread `start_dictation` attaches to it); and the one notifier the
/// dictation session and the call part share (T-128): `win::toast::ShellNotifier` over
/// the WinRT sink, on the service's language and the one log (T-210), kept concrete so
/// `run()` can attach the toast activator to it (T-213); and the process's one
/// `BuiltinDeps` (T-017), whose residency the `LocalModels` of the parts already holds,
/// for the dictation session and the idle thread.
struct SharedPorts {
    credentials: Arc<dyn CredentialStore>,
    hotkeys: Arc<win::hotkey::HotkeyRegistrarHandle>,
    notifier: Arc<win::toast::ShellNotifier>,
    builtin: BuiltinDeps,
}

/// The startup side effects of the primary, in this order (T-052 invariant 1:
/// `assemble` calls this only after tauri's `build()`, so a second instance, which
/// exits inside the single-instance plugin's setup, never runs it): the one log
/// (`Started` first), the session and the crash records (`diag::begin_session`,
/// T-024), the one `LocalModels` (its `.part` cleanup) with the one `BuiltinDeps` over
/// its store (T-017: its residency attached, nothing loaded), the settings
/// load (a first run writes `settings.json`; the Run value is reconciled). Returns
/// the parts, the load outcome for `Ready` and the instances the `SettingsService`
/// was given that the dictation session shares (T-006 invariant 5, T-055).
fn release_parts() -> (Parts, LoadOutcome, SharedPorts) {
    // The one log (T-008), Started first; every later diagnostic is a typed line on
    // it. Its unwritable callback is the latch of T-054's one-time notice: a
    // failure here, before any session exists, is latched and shown when
    // `start_dictation` attaches the session (`wire` manages the latch).
    let logs_notice = Arc::new(LogsNotice::new());
    let log = diag::start(paths::log_dir(), logs_notice.callback());
    // The session and the crash records (T-024 invariant 1), right after Started:
    // the previous session's verdict, the marker, the panic hook, the exception
    // filter, the crash-file retention. Only the primary gets here.
    let session_end = diag::begin_session(paths::log_dir(), &log);
    // The one LocalModels (T-044): its `.part` cleanup runs inside `open`, before
    // any list or settings validation reads the models dir.
    let (local_models, cleanup) = LocalModels::open(
        paths::models_dir(),
        release_disk_space(),
        Timeouts::default(),
        MODELS,
    );
    if let Err(err) = cleanup {
        // The kind and the OS code only, no path or OS text (#45). The app runs on;
        // the leftover is never read as a model.
        log.write(LogEvent::Warning {
            kind: WarningKind::ModelsCleanupFailed,
            os_code: err.raw_os_error(),
        });
    }
    // The one BuiltinDeps (T-017): one residency over the coordinator's own store, shared
    // by the coordinator (list's `loaded`, the delete's release), the dictation session
    // and the idle thread. Nothing loads here.
    let builtin = local_models::builtin_deps(local_models.store());
    let local_models = Arc::new(local_models.with_residency(Arc::clone(&builtin.residency)));
    let os_language = locale::os_language();
    let credentials = release_credentials();
    let hotkeys = win::hotkey::HotkeyRegistrarHandle::new();
    let (service, load_outcome) = settings_ipc::load_settings_with(
        paths::data_dir(),
        Arc::clone(&credentials),
        release_autostart(),
        local_models.store(),
        Arc::clone(&hotkeys) as Arc<dyn HotkeyRegistrar>,
        os_language.as_deref(),
        &log,
    );
    let shared = SharedPorts {
        credentials,
        hotkeys,
        notifier: Arc::new(win::toast::ShellNotifier::new(
            Arc::clone(&service),
            Arc::clone(&log),
            Arc::new(win::toast::WinRtSink),
        )),
        builtin,
    };
    (
        Parts::new(service, local_models, log)
            .with_logs_notice(logs_notice)
            .with_session_end(session_end),
        load_outcome,
        shared,
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let launch_args = release_launch_args();
    let launched_by_autostart = launch_args.autostart;
    let mut load_outcome = None;
    let mut shared = None;
    // The single-instance plugin is registered first and only here (never in
    // `build_app` or a test: its second-instance path calls `process::exit(0)`
    // inside `build()`). Its setup decides inside `build()`, before `release_parts`.
    let builder =
        tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let _ = tray::on_second_instance(app, argv, cwd);
        }));
    // WebView2 data of every window under `%LOCALAPPDATA%\Voicen\webview` (T-062), on the
    // release context only: tests build through `assemble`/`build_app` and keep theirs.
    let mut context = tauri::generate_context!();
    paths::route_app_local_data(&mut context, &paths::data_dir());
    let app = assemble(builder, context, || {
        let (parts, outcome, ports) = release_parts();
        load_outcome = Some(outcome);
        shared = Some(ports);
        parts
    })
    .expect("error while building tauri application");
    // The tray's "Open logs folder" (T-071): the one logs dir, opened by the Explorer.
    install_logs_folder(app.handle());
    // About's open commands (T-187): the notices file and the project page, here only,
    // never in `build_app` (the tests' apps open nothing).
    install_open_targets(app.handle());
    let load_outcome = load_outcome.expect("assemble returned the app, so it ran the parts");
    let shared = shared.expect("assemble returned the app, so it ran the parts");
    // The dictation session and the hotkey thread, after the tray exists and before
    // the loop runs; only a primary gets here (a second instance exited inside
    // `build()`). A failed start is logged where it failed (`dictation_start_failed`,
    // `hotkey_thread_failed`) and the app runs on without dictation and with no
    // notice for it (nor the logs notice: no session to show it); the registrar handle then stays detached and refuses every hotkey
    // change. A hotkey taken at start is reported by the hotkey thread before
    // `start_dictation` returns (tray HotkeyError, the notice, settings on the
    // hotkey field), so `Ready`'s startup executor runs after it (T-055 Q1). The
    // handle lives as long as the loop: the hotkey stays registered until the
    // process ends.
    let SharedPorts {
        credentials,
        hotkeys,
        notifier,
        builtin,
    } = shared;
    // The one clipboard writer of the process (T-142, P-011): the dictation and the Calls
    // window's copy share this instance.
    let clipboard = release_clipboard();
    // The transcript history (T-022), before the dictation: the session's pipeline records
    // into its recorder (`HistorySink::Managed`). Its file is in the one data dir; copy
    // uses the one clipboard writer. A failed start is logged where it failed
    // (`history_start_failed`, inside `start_history`); the app then runs on without a
    // history and the dictation gets the explicit keep-nothing sink (NFR-07).
    let history_sink =
        match history::start_history(app.handle(), paths::data_dir(), Arc::clone(&clipboard)) {
            Ok(()) => dictation::HistorySink::Managed,
            Err(_) => dictation::HistorySink::Discard,
        };
    // The one detector load (T-139): one half to dictation, one to the call pass worker.
    let (detector, spans) = release_detector(app.handle());
    let call_credentials = Arc::clone(&credentials);
    let ports = release_ports(
        app.handle(),
        credentials,
        hotkeys,
        Arc::clone(&clipboard),
        detector,
        builtin,
        history_sink,
    );
    let dictation = dictation::start_dictation_with(
        app.handle(),
        ports,
        Arc::clone(&notifier) as Arc<dyn Notifier>,
    )
    .ok();
    // The call part (T-128), after the tray exists: the one call session, its request
    // worker and its tick thread. It starts no call; a failed start is logged where it
    // failed (`call_start_failed`, T-220) and leaves the call entries no-ops. The first
    // launch's `--call` switch is applied after it.
    let _ = call::start_calls(
        app.handle(),
        release_call_ports(
            Arc::clone(&notifier) as Arc<dyn Notifier>,
            clipboard,
            call_credentials,
            spans,
        ),
    );
    // The toast activator (T-213), once the session and the call part a click reaches
    // exist: registered on the toast thread; offers after it carry their button. A cold
    // COM start (`-Embedding`) gets here like any start and only starts the app.
    notifier.attach(win::toast::app_route(app.handle()));
    call::apply_launch(app.handle(), &launch_args);
    // The subtitles trial window (T-303, spec 008 G01), only behind the hidden launch
    // argument `--subtitles-trial`; removed in T004.
    if launch_args.subtitles_trial {
        call_subtitles_trial::start(app.handle());
    }
    app.run(move |app, event| {
        let _dictation = &dictation;
        on_run_event(app, event, &load_outcome, launched_by_autostart)
    });
}
