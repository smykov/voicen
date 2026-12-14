//! T-049: the app commands (`#[tauri::command]`, lib.rs `commands()`) are checked by
//! tauri's real ACL against the capabilities, per window label (invariant: every
//! command has an `allow-<command>` permission from build.rs `APP_COMMANDS`; label
//! `settings` is granted the ten settings / local-model / build-info commands,
//! label `overlay` only `overlay_ready`; any other (command, label) pair and any
//! command without a permission is refused). Windows CI only (decision #5).
//!
//! Every app here is built with the release context (`generate_context!(test =
//! true)`: tauri.conf.json and the ACL that tauri-build resolved into OUT_DIR) on
//! the mock runtime, so the real ACL decides; `mock_context` has no app ACL and
//! cannot show any of this. Invokes come from the window's own URL, like its page.
//!
//! Each test gets its own `TempDir` as the data dir; no keys are used; nothing is
//! downloaded (`local_model_download` asks for an id outside the catalog). These
//! tests are the only proof of the invariant; there is no Linux check (decision #191).
#![cfg(windows)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, MockRuntime};
use tauri::webview::InvokeRequest;
use tauri::{App, Context, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use voicen_core::autostart::FakeAutostart;
use voicen_core::diag::Log;
use voicen_core::local_models::catalog::MODELS;
use voicen_core::local_models::service::LocalModels;
use voicen_core::local_models::store::ModelStore;
use voicen_core::secrets::FakeCredentialStore;
use voicen_core::settings::file::SETTINGS_FILE;
use voicen_core::settings::gate::SettingsTab;
use voicen_core::settings::service::SettingsService;
use voicen_core::test_support::local_models::FakeDisk;
use voicen_core::test_support::TempDir;
use voicen_core::timeouts::Timeouts;
use voicen_lib::settings_ipc::load_settings;
use voicen_lib::settings_window::{self, LABEL as SETTINGS};

/// The overlay window's label (spec 001 contracts/ipc.md).
const OVERLAY: &str = "overlay";

/// The Calls window's label (T-142, `capabilities/calls.json`).
const CALLS: &str = "calls";

/// The nine commands of the Calls page (T-142, T-153, T-147), each with args that
/// have no side effect: a root no setting lists, so the guard answers `notFound` before any port.
fn calls_commands() -> Vec<(&'static str, Value)> {
    let foreign = json!({ "root": "Z:\\not-a-calls-root", "id": "2026-10-29_100000" });
    let mut export = foreign.clone();
    export["format"] = json!("md");
    vec![
        ("calls_list", json!({})),
        ("calls_get", foreign.clone()),
        ("calls_copy_markdown", foreign.clone()),
        ("calls_export", export),
        ("calls_open_folder", foreign.clone()),
        // T-153: rename and delete; a foreign root is `notFound` before any file is touched.
        (
            "calls_rename",
            json!({ "root": "Z:\\not-a-calls-root", "id": "2026-10-29_100000", "title": "T" }),
        ),
        (
            "calls_rename_speaker",
            json!({
                "root": "Z:\\not-a-calls-root", "id": "2026-10-29_100000",
                "speaker": "s1", "name": "N"
            }),
        ),
        ("calls_delete", foreign.clone()),
        // T-147: transcribe; a foreign root is `notFound` before the queue is touched.
        ("calls_transcribe", foreign),
    ]
}

/// A label no capability names; its page is the settings page (the ACL decides by
/// label, not by URL).
const OTHER: &str = "other";

/// The ten commands the settings page invokes (T-049 Investigation, command
/// inventory), each with args that have no side effect: a read, an id outside the
/// catalog, a model that is not downloaded, or args the command cannot parse (still
/// a call that reached the command: tauri parses args after the ACL).
fn settings_commands() -> Vec<(&'static str, Value)> {
    vec![
        ("get_build_info", json!({})),
        ("settings_get", json!({})),
        ("settings_save", json!({})),
        ("settings_speech_languages", json!({})),
        ("settings_list_microphones", json!({})),
        ("settings_test_connection", json!({})),
        ("local_models_list", json!({})),
        ("local_model_download", json!({ "id": "medium" })),
        ("local_model_cancel_download", json!({ "id": "base" })),
        ("local_model_delete", json!({ "id": "base" })),
    ]
}

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one `LocalModels`; its models dir lies under a throwaway dir that is removed
/// at once, so it is never created.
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

/// A log that cannot be written (its folder lies under this test exe, a file).
fn discard_log() -> Arc<Log> {
    let exe = std::env::current_exe().expect("current_exe");
    voicen_lib::diag::start(exe.join("logs"), Box::new(|_| {}))
}

fn load(dir: &Path) -> Arc<SettingsService> {
    load_settings(
        dir.to_path_buf(),
        Arc::new(FakeCredentialStore::new()),
        Arc::new(FakeAutostart::new()),
        Arc::new(ModelStore::new(dir.join("models"), MODELS)),
        None,
        &discard_log(),
    )
    .0
}

/// The release context, for the mock runtime.
fn release_context() -> Context<MockRuntime> {
    tauri::generate_context!(test = true)
}

/// The app as `run()` builds it (`build_app`), on the mock runtime with the release
/// context (so tauri's real ACL decides).
fn release_app(service: &Arc<SettingsService>) -> App<MockRuntime> {
    voicen_lib::build_app(
        mock_builder(),
        release_context(),
        Arc::clone(service),
        idle_models(),
        discard_log(),
    )
    .expect("mock app builds")
}

/// The settings window as the product makes it (`settings_window::open`).
fn settings_window(app: &App<MockRuntime>) -> WebviewWindow<MockRuntime> {
    settings_window::open(app.handle(), SettingsTab::Engine, None).expect("open settings");
    app.get_webview_window(SETTINGS)
        .unwrap_or_else(|| panic!("no `{SETTINGS}` window"))
}

/// A window labelled `label` at the app page `page`, built by the test.
fn window_at(app: &App<MockRuntime>, label: &str, page: &str) -> WebviewWindow<MockRuntime> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .build()
        .unwrap_or_else(|e| panic!("mock webview `{label}` builds: {e}"))
}

fn url_of(window: &WebviewWindow<MockRuntime>) -> Url {
    window.url().expect("window url")
}

/// Invokes `cmd` from `window`, from the window's own URL, like its page does.
/// `Ok` = resolved value, `Err` = rejection (an ACL refusal is a rejection).
fn invoke(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: url_of(window),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().expect("response is JSON"))
}

/// The rejection is tauri's ACL refusal (debug text "<cmd> not allowed ...",
/// tauri 2.12.1 ipc/authority.rs `resolve_access_message`).
fn is_acl_refusal(rejection: &Value) -> bool {
    rejection.to_string().contains("not allowed")
}

/// The rejection is tauri's "Command <cmd> not found" (no handler registered).
fn is_not_found(rejection: &Value) -> bool {
    rejection.to_string().contains("not found")
}

/// `cmd` from `window` is refused by the ACL, before its handler.
#[track_caller]
fn assert_refused(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) {
    let label = window.label().to_string();
    match invoke(window, cmd, args) {
        Err(rejection) => assert!(
            is_acl_refusal(&rejection),
            "{cmd} from `{label}` rejected, but not by the ACL: {rejection}"
        ),
        Ok(value) => panic!("{cmd} from `{label}` reached its handler past the ACL: {value}"),
    }
}

/// The bytes of `settings.json` in `dir`, if there is one.
fn settings_file(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(dir.join(SETTINGS_FILE)).ok()
}

#[test]
fn settings_window_reaches_every_settings_command_past_the_acl() {
    // Acceptance 1, pass branch (guard: green today, must stay green after the
    // change). From the window `settings_window::open` made, each of the ten
    // commands of the settings page reaches its handler: a value or the command's
    // own error, never an ACL refusal or "Command .. not found". Bite: a missing
    // `allow-<cmd>` grant for `settings` in capabilities/default.json (e.g.
    // `allow-get-build-info`, T-060 (iii)), a command missing from APP_COMMANDS, or
    // a command no longer registered in `commands()`.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let window = settings_window(&app);

    for (cmd, args) in settings_commands() {
        if let Err(rejection) = invoke(&window, cmd, args) {
            assert!(
                !is_acl_refusal(&rejection),
                "{cmd} refused by the ACL for `{SETTINGS}`: {rejection}"
            );
            assert!(
                !is_not_found(&rejection),
                "{cmd} is not registered: {rejection}"
            );
        }
    }

    // The handlers ran: their own answers, not a generic rejection.
    let view = invoke(&window, "settings_get", json!({}))
        .unwrap_or_else(|e| panic!("settings_get rejected for `{SETTINGS}`: {e}"));
    assert!(view.get("settings").is_some(), "settings_get: {view}");
    let info = invoke(&window, "get_build_info", json!({}))
        .unwrap_or_else(|e| panic!("get_build_info rejected for `{SETTINGS}`: {e}"));
    assert!(info.is_object(), "get_build_info: {info}");
    let languages = invoke(&window, "settings_speech_languages", json!({}))
        .unwrap_or_else(|e| panic!("settings_speech_languages rejected: {e}"));
    assert!(
        languages.as_array().is_some_and(|l| !l.is_empty()),
        "settings_speech_languages: {languages}"
    );
    let list = invoke(&window, "local_models_list", json!({}))
        .unwrap_or_else(|e| panic!("local_models_list rejected for `{SETTINGS}`: {e}"));
    assert_eq!(list.as_array().map(Vec::len), Some(MODELS.len()), "{list}");
    assert_eq!(
        invoke(&window, "local_model_download", json!({ "id": "medium" })),
        Err(json!({ "code": "not_in_catalog", "messageKey": "download.not_in_catalog" }))
    );
    assert_eq!(
        invoke(
            &window,
            "local_model_cancel_download",
            json!({ "id": "base" })
        ),
        Ok(json!(false))
    );
    assert_eq!(
        invoke(&window, "local_model_delete", json!({ "id": "base" })),
        Err(json!({ "code": "not_downloaded", "messageKey": "delete.not_downloaded" }))
    );
}

#[test]
fn settings_commands_are_refused_from_any_window_but_settings() {
    // Acceptance 1, refusal branch (red today: without an app ACL manifest tauri
    // checks no local-origin app command, so every one of them resolves). From a
    // window labelled `other` at the settings page and from one labelled `overlay`
    // at the overlay page, each of the ten settings commands is refused by the ACL
    // before its handler. Bite: no `AppManifest::commands` in build.rs (no
    // `__app-acl__` manifest), the settings grants also in capabilities/overlay.json, a
    // window wildcard in default.json, or a `deny-*` (which ignores labels).
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let other = window_at(&app, OTHER, "settings");
    let overlay = window_at(&app, OVERLAY, "overlay");

    for window in [&other, &overlay] {
        for (cmd, args) in settings_commands() {
            assert_refused(window, cmd, args);
        }
    }
}

#[test]
fn a_refused_settings_save_changes_nothing() {
    // Acceptance 1, refusal branch, the effect (red today): a well-formed
    // settings_save from `other` that flips auto_paste is refused by the ACL, and
    // neither the service's settings nor settings.json change. Bite: as above; also
    // a refusal that comes only after the save ran.
    let _serial = serial();
    let dir = TempDir::new();
    let service = load(dir.path());
    let app = release_app(&service);
    let other = window_at(&app, OTHER, "settings");
    let before = service.snapshot();
    let file_before = settings_file(dir.path());

    let mut settings = serde_json::to_value(&*before).expect("settings are JSON");
    settings["auto_paste"] = json!(!before.auto_paste);
    let request = json!({ "request": {
        "settings": settings,
        "keys": {
            "transcription_api": "Untouched",
            "local_server": "Untouched",
            "post_processing": "Untouched",
        },
    } });
    assert_refused(&other, "settings_save", request);

    assert_eq!(
        service.snapshot().auto_paste,
        before.auto_paste,
        "a refused settings_save changed the settings"
    );
    assert_eq!(
        settings_file(dir.path()),
        file_before,
        "a refused settings_save wrote {SETTINGS_FILE}"
    );
}

#[test]
fn overlay_ready_is_refused_from_any_window_but_overlay() {
    // Invariant: label `overlay` alone is granted `allow-overlay-ready` (red today:
    // the command resolves from every window). From the settings window and from
    // `other`, `overlay_ready` is refused by the ACL. Its pass from `overlay` is
    // pinned by tests/overlay_ipc.rs. Bite: `allow-overlay-ready` also in
    // capabilities/default.json, no app ACL manifest.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let settings = settings_window(&app);
    let other = window_at(&app, OTHER, "overlay");

    for window in [&settings, &other] {
        assert_refused(window, "overlay_ready", json!({}));
    }
}

/// Set when [`unpermitted_probe`]'s handler runs.
static PROBE_REACHED: AtomicBool = AtomicBool::new(false);

/// A new app command that no `APP_COMMANDS` entry and no capability names.
#[tauri::command]
fn unpermitted_probe() -> &'static str {
    PROBE_REACHED.store(true, Ordering::SeqCst);
    "reached"
}

#[test]
fn a_command_without_a_permission_is_refused_even_from_the_settings_window() {
    // Acceptance 2, the failure branch (red today): an app command registered in
    // `generate_handler!` but given no permission is refused by the ACL from the
    // settings window (fail closed), with the release context's ACL, and its handler
    // never runs. Bite: no `__app-acl__` manifest (tauri then skips the check for every
    // local app command), or a capability granting every command (e.g. a permission
    // set that is not per command).
    let _serial = serial();
    PROBE_REACHED.store(false, Ordering::SeqCst);
    let app = mock_builder()
        .invoke_handler(tauri::generate_handler![unpermitted_probe])
        .build(release_context())
        .expect("mock app builds");
    let window = window_at(&app, SETTINGS, "settings");

    assert_refused(&window, "unpermitted_probe", json!({}));
    assert!(
        !PROBE_REACHED.load(Ordering::SeqCst),
        "unpermitted_probe's handler ran"
    );
}

#[test]
fn the_calls_window_reaches_its_commands_and_settings_get_past_the_acl() {
    // T-142 I1, pass branch (red today: no `calls` capability, no calls_* command): from a window
    // labelled `calls` at `/calls`, each of the five calls_* commands and `settings_get` (the page
    // reads the call hotkey and the UI language) reach their handler: a value or the command's
    // own `notFound`, never an ACL refusal or "not found". Its other settings commands stay
    // refused. Bite: `allow-calls-*` missing from capabilities/calls.json, a command missing from
    // APP_COMMANDS or from `generate_handler!`, `allow-settings-get` not granted to `calls`,
    // or `calls.json` granting `allow-settings-save` and the rest.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let window = window_at(&app, CALLS, "calls");

    for (cmd, args) in calls_commands() {
        if let Err(rejection) = invoke(&window, cmd, args) {
            assert!(
                !is_acl_refusal(&rejection),
                "{cmd} refused by the ACL for `{CALLS}`: {rejection}"
            );
            assert!(
                !is_not_found(&rejection),
                "{cmd} is not registered: {rejection}"
            );
        }
    }
    let view = invoke(&window, "settings_get", json!({}))
        .unwrap_or_else(|e| panic!("settings_get rejected for `{CALLS}`: {e}"));
    assert!(view.get("settings").is_some(), "settings_get: {view}");

    for (cmd, args) in settings_commands() {
        if cmd != "settings_get" {
            assert_refused(&window, cmd, args);
        }
    }
}

#[test]
fn calls_commands_are_refused_from_settings_overlay_and_any_other_window() {
    // T-142 I1, refusal branch (red today: the commands are not registered, so the refusal is
    // "not found", not the ACL's): each calls_* command from the `settings` window, from
    // `overlay` and from a window labelled `other` is refused by the ACL before its handler.
    // Bite: `allow-calls-*` also in capabilities/default.json or overlay.json, a window wildcard
    // in calls.json, a command granted to no label at all while registered (then every label
    // is refused and the pass test above is the one that bites).
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let settings = settings_window(&app);
    let overlay = window_at(&app, OVERLAY, "overlay");
    let other = window_at(&app, OTHER, "calls");

    for window in [&settings, &overlay, &other] {
        for (cmd, args) in calls_commands() {
            assert_refused(window, cmd, args);
        }
    }
}

#[test]
fn settings_get_is_still_refused_from_other_and_overlay_and_passes_from_calls() {
    // T-142 I1 (the changed assertion of T-049): `settings_get` passes from `settings` and from
    // `calls` only; from `overlay` and `other` it is refused. Bite: `allow-settings-get` granted
    // with a wildcard window list, or to `overlay`.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let overlay = window_at(&app, OVERLAY, "overlay");
    let other = window_at(&app, OTHER, "settings");
    let calls = window_at(&app, CALLS, "calls");

    assert_refused(&overlay, "settings_get", json!({}));
    assert_refused(&other, "settings_get", json!({}));
    assert!(
        invoke(&calls, "settings_get", json!({})).is_ok(),
        "settings_get must pass from `calls`"
    );
}

// ---- T-130: the call indicator window (`call-indicator`, capabilities/call-indicator.json) ----

/// The call indicator window's label (spec 007 contracts/ipc.md; created only by the
/// `call-indicator` thread, src-tauri/src/call_indicator.rs).
const CALL_INDICATOR: &str = "call-indicator";

/// The three commands of the indicator page (T-131 as built, contracts/ipc.md; `call_indicator_moved`
/// is dropped, decisions #314), each with args that have no side effect: the app has no call part
/// here, so a stop or a dismiss is a request nobody serves.
fn indicator_commands() -> Vec<(&'static str, Value)> {
    vec![
        ("call_indicator_state", json!({})),
        ("call_indicator_stop", json!({})),
        ("call_indicator_dismiss", json!({ "warningId": 999 })),
    ]
}

#[test]
fn the_call_indicator_window_reaches_its_three_commands_past_the_acl() {
    // T-130 I1, pass branch (red today: no `call-indicator` capability, no call_indicator_*
    // command): from a window labelled `call-indicator` at `/call-indicator`, each of the three
    // commands reaches its handler: a value or the command's own error, never an ACL refusal or
    // "not found". Every other app command stays refused for it (least privilege: it reads no
    // settings, opens nothing). Bite: `allow-call-indicator-*` missing from
    // capabilities/call-indicator.json, a command missing from APP_COMMANDS (16 -> 19) or from
    // `generate_handler!`, or call-indicator.json granting `allow-settings-get` and the rest.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let window = window_at(&app, CALL_INDICATOR, "call-indicator");

    for (cmd, args) in indicator_commands() {
        if let Err(rejection) = invoke(&window, cmd, args) {
            assert!(
                !is_acl_refusal(&rejection),
                "{cmd} refused by the ACL for `{CALL_INDICATOR}`: {rejection}"
            );
            assert!(
                !is_not_found(&rejection),
                "{cmd} is not registered: {rejection}"
            );
        }
    }
    let state = invoke(&window, "call_indicator_state", json!({}))
        .unwrap_or_else(|e| panic!("call_indicator_state rejected for `{CALL_INDICATOR}`: {e}"));
    assert!(state.is_object(), "call_indicator_state: {state}");

    let others = settings_commands()
        .into_iter()
        .chain(calls_commands())
        .chain(history_commands())
        .chain([
            ("overlay_ready", json!({})),
            ("settings_open", json!({ "tab": "not-a-tab" })),
        ]);
    for (cmd, args) in others {
        assert_refused(&window, cmd, args);
    }
}

#[test]
fn call_indicator_commands_are_refused_from_settings_overlay_calls_and_any_other_window() {
    // T-130 I1, refusal branch (red today: the commands are not registered, so the refusal is
    // "not found", not the ACL's): each of the three commands from `settings`, `overlay`, `calls`
    // and a window labelled `other` is refused by the ACL before its handler, so a settings or
    // calls page cannot stop a call or dismiss a warning. Bite: `allow-call-indicator-*` also in
    // default.json, overlay.json or calls.json, a window wildcard in call-indicator.json.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let settings = settings_window(&app);
    let overlay = window_at(&app, OVERLAY, "overlay");
    let calls = window_at(&app, CALLS, "calls");
    let history = window_at(&app, HISTORY, "history");
    let other = window_at(&app, OTHER, "call-indicator");

    for window in [&settings, &overlay, &calls, &history, &other] {
        for (cmd, args) in indicator_commands() {
            assert_refused(window, cmd, args);
        }
    }
}

#[test]
fn a_refused_call_indicator_stop_changes_nothing_and_start_dragging_is_granted_to_it_alone() {
    // T-130 I1, the effect and the one core grant: a `call_indicator_stop` from `other` is
    // refused before its handler (no `call_stopped` request is posted: the part-less app logs no
    // call line), and `plugin:window|start_dragging` (the page's drag region) is not refused for
    // `call-indicator` but is refused for `overlay` and `other`. Bite: `core:window:allow-start-dragging`
    // in default.json / overlay.json or with a wildcard window list, a stop that ran before the ACL.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let indicator = window_at(&app, CALL_INDICATOR, "call-indicator");
    let overlay = window_at(&app, OVERLAY, "overlay");
    let other = window_at(&app, OTHER, "call-indicator");

    assert_refused(&other, "call_indicator_stop", json!({}));
    if let Err(rejection) = invoke(&indicator, "plugin:window|start_dragging", json!({})) {
        assert!(
            !is_acl_refusal(&rejection),
            "start_dragging refused by the ACL for `{CALL_INDICATOR}`: {rejection}"
        );
    }
    assert_refused(&overlay, "plugin:window|start_dragging", json!({}));
    assert_refused(&other, "plugin:window|start_dragging", json!({}));
}

#[test]
fn the_call_indicator_capability_grants_exactly_the_indicator_set_to_its_label_only() {
    // T-130 I1, "exactly its grants": capabilities/call-indicator.json names the label
    // `call-indicator` alone and exactly: core:event:allow-listen / allow-unlisten, the three
    // allow-call-indicator-* grants and core:window:allow-start-dragging. Nothing else: no
    // show/hide/close/destroy/set_position (the page never touches its window; a tao setter on
    // the raw-shown window would hide it, overlay.md §3), no settings or calls command. Bite: any
    // extra permission, a second window label or a wildcard, a missing grant. APP_COMMANDS
    // (build.rs) lists the three commands: 30 in all with T-022's four (history_* and
    // settings_open), T-187's three open_* commands and T-153's three calls_* commands
    // (calls_rename, calls_rename_speaker, calls_delete) and T-147's calls_transcribe.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join("capabilities").join("call-indicator.json"))
        .expect("capabilities/call-indicator.json exists");
    let capability: Value = serde_json::from_str(&text).expect("the capability is JSON");
    assert_eq!(capability["identifier"], json!("call-indicator"));
    assert_eq!(capability["windows"], json!([CALL_INDICATOR]));
    let mut granted: Vec<String> = capability["permissions"]
        .as_array()
        .expect("permissions")
        .iter()
        .map(|p| p.as_str().expect("a permission id").to_string())
        .collect();
    granted.sort();
    let mut expected = vec![
        "core:event:allow-listen",
        "core:event:allow-unlisten",
        "allow-call-indicator-state",
        "allow-call-indicator-stop",
        "allow-call-indicator-dismiss",
        "core:window:allow-start-dragging",
    ];
    expected.sort_unstable();
    assert_eq!(granted, expected);

    let build = std::fs::read_to_string(root.join("build.rs")).expect("build.rs");
    assert!(
        build.contains("const APP_COMMANDS: [&str; 30]"),
        "APP_COMMANDS holds 30 commands (16 + the three call_indicator_* + T-022's history_get, \
         history_copy, history_clear and settings_open + T-187's open_logs_folder, \
         open_third_party_notices and open_project_page + T-153's calls_rename, \
         calls_rename_speaker and calls_delete + T-147's calls_transcribe)"
    );
    for cmd in [
        "call_indicator_state",
        "call_indicator_stop",
        "call_indicator_dismiss",
    ] {
        assert!(
            build.contains(&format!("\"{cmd}\"")),
            "build.rs APP_COMMANDS lacks {cmd}"
        );
    }
    assert!(
        !build.contains("call_indicator_moved"),
        "call_indicator_moved is dropped (decisions #314)"
    );
}

/// The History window's label (T-022, `capabilities/history.json`).
const HISTORY: &str = "history";

/// The three commands of the History page (spec 005 contracts/ipc.md), each with args that have
/// no side effect: a read, an id no list holds (`not_found`), a clear of an empty list.
fn history_commands() -> Vec<(&'static str, Value)> {
    vec![
        ("history_get", json!({})),
        ("history_copy", json!({ "id": 0 })),
        ("history_clear", json!({})),
    ]
}

#[test]
fn the_history_window_reaches_its_commands_and_settings_get_past_the_acl() {
    // T-022 (spec 005 T013; red today: no `history` capability, no history_* command; not run on
    // Linux, Windows CI only): from a window labelled `history` at `/history`, each history_*
    // command and `settings_get` (the page reads the UI language) reach their handler: a value or
    // the command's own error, never an ACL refusal or "not found". Its other settings commands
    // and the calls_* commands stay refused. Bite: `allow-history-*` missing from
    // capabilities/history.json, a command missing from APP_COMMANDS or from
    // `generate_handler!`, `allow-settings-get` not granted to `history`, or `history.json`
    // granting `allow-settings-save` or `allow-calls-*`.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let window = window_at(&app, HISTORY, "history");

    for (cmd, args) in history_commands() {
        if let Err(rejection) = invoke(&window, cmd, args) {
            assert!(
                !is_acl_refusal(&rejection),
                "{cmd} refused by the ACL for `{HISTORY}`: {rejection}"
            );
            assert!(
                !is_not_found(&rejection),
                "{cmd} is not registered: {rejection}"
            );
        }
    }
    let view = invoke(&window, "settings_get", json!({}))
        .unwrap_or_else(|e| panic!("settings_get rejected for `{HISTORY}`: {e}"));
    assert!(view.get("settings").is_some(), "settings_get: {view}");

    for (cmd, args) in settings_commands() {
        if cmd != "settings_get" {
            assert_refused(&window, cmd, args);
        }
    }
    for (cmd, args) in calls_commands().into_iter().chain(indicator_commands()) {
        assert_refused(&window, cmd, args);
    }
}

#[test]
fn history_commands_are_refused_from_settings_overlay_calls_and_any_other_window() {
    // T-022 (red today: the commands are not registered, so the refusal is "not found", not the
    // ACL's; Windows CI only): each history_* command from `settings`, `overlay`, `calls` and a
    // window labelled `other` is refused by the ACL before its handler (the history texts
    // are not for any other page). Bite: `allow-history-*` also in default.json, overlay.json
    // or calls.json, a window wildcard in history.json.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let settings = settings_window(&app);
    let overlay = window_at(&app, OVERLAY, "overlay");
    let calls = window_at(&app, CALLS, "calls");
    let indicator = window_at(&app, CALL_INDICATOR, "call-indicator");
    let other = window_at(&app, OTHER, "history");

    for window in [&settings, &overlay, &calls, &indicator, &other] {
        for (cmd, args) in history_commands() {
            assert_refused(window, cmd, args);
        }
    }
}

#[test]
fn settings_get_passes_from_the_history_window_and_stays_refused_from_other_and_overlay() {
    // T-022: `settings_get` passes from `history` too (T-142 added `calls`); `overlay` and
    // `other` stay refused. Windows CI only.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let overlay = window_at(&app, OVERLAY, "overlay");
    let other = window_at(&app, OTHER, "settings");
    let history = window_at(&app, HISTORY, "history");

    assert_refused(&overlay, "settings_get", json!({}));
    assert_refused(&other, "settings_get", json!({}));
    assert!(
        invoke(&history, "settings_get", json!({})).is_ok(),
        "settings_get must pass from `history`"
    );
}

#[test]
fn settings_open_passes_from_the_history_window_only() {
    // T-022 (the History page's "Open settings" sends `settings_open { tab: "history" }`,
    // pinned by e2e/history.spec.ts; Windows CI only): from `history` the command reaches its
    // handler (a token outside the tabs answers the handler's own `unknown_tab`, so nothing
    // opens), from `settings`, `overlay`, `calls` and `other` the ACL refuses it. Bite:
    // `allow-settings-open` missing from capabilities/history.json, `settings_open` missing
    // from APP_COMMANDS or `generate_handler!`, or granted to another label.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let history = window_at(&app, HISTORY, "history");
    let args = json!({ "tab": "not-a-tab" });

    let rejection = invoke(&history, "settings_open", args.clone())
        .expect_err("an unknown tab is the handler's own error");
    assert!(
        !is_acl_refusal(&rejection),
        "settings_open refused by the ACL for `{HISTORY}`: {rejection}"
    );
    assert!(
        !is_not_found(&rejection),
        "settings_open is not registered: {rejection}"
    );
    assert!(
        rejection.to_string().contains("unknown_tab"),
        "settings_open: {rejection}"
    );

    let settings = settings_window(&app);
    let overlay = window_at(&app, OVERLAY, "overlay");
    let calls = window_at(&app, CALLS, "calls");
    let indicator = window_at(&app, CALL_INDICATOR, "call-indicator");
    let other = window_at(&app, OTHER, "history");
    for window in [&settings, &overlay, &calls, &indicator, &other] {
        assert_refused(window, "settings_open", args.clone());
    }
}

// ---- T-187: the About open commands (`capabilities/default.json`, label `settings`) ----

/// The three About commands (decisions #323): no argument, a fixed target each.
const OPEN_COMMANDS: [&str; 3] = [
    "open_logs_folder",
    "open_third_party_notices",
    "open_project_page",
];

#[test]
fn the_open_commands_reach_their_handler_from_settings_and_answer_open_error() {
    // T-187 I2, pass branch (red today: the commands are not registered, so the rejection is
    // "not found"): from the window `settings_window::open` made, each of the three reaches its
    // handler. `build_app` installs no opener (only `run()` does), so the handler's own answer
    // is `OpenError {code:"cannot_open", reason:<catalog id>}`, and nothing is launched on the
    // runner. Not an ACL refusal, not "Command .. not found", not a value. Bite: a missing
    // `allow-open-*` grant for `settings` in capabilities/default.json, a command missing from
    // APP_COMMANDS or from `generate_handler!`, an opener installed by `build_app` (the call
    // would open Explorer or a browser here), the handler answering Ok with no opener.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let window = settings_window(&app);

    for cmd in OPEN_COMMANDS {
        let rejection = invoke(&window, cmd, json!({}))
            .expect_err(&format!("{cmd}: with no opener installed it must fail"));
        assert!(
            !is_acl_refusal(&rejection),
            "{cmd} refused by the ACL for `{SETTINGS}`: {rejection}"
        );
        assert!(
            !is_not_found(&rejection),
            "{cmd} is not registered: {rejection}"
        );
        assert_eq!(
            rejection.get("code"),
            Some(&json!("cannot_open")),
            "{cmd}: {rejection}"
        );
        assert!(
            rejection.get("reason").is_some_and(Value::is_string)
                && rejection.as_object().map(|o| o.len()) == Some(2),
            "{cmd}: not `{{code, reason}}`: {rejection}"
        );
    }
}

#[test]
fn the_open_commands_are_refused_from_every_window_but_settings() {
    // T-187 I2, refusal branch (red today: "not found", not the ACL's refusal): each of the
    // three from `overlay`, `calls`, `history`, `call-indicator` and a window labelled `other`
    // is refused by the ACL before its handler. Bite: an `allow-open-*` also in
    // overlay.json, calls.json, history.json or call-indicator.json, a window wildcard in
    // default.json, a command granted by a set that every capability includes.
    let _serial = serial();
    let dir = TempDir::new();
    let app = release_app(&load(dir.path()));
    let overlay = window_at(&app, OVERLAY, "overlay");
    let calls = window_at(&app, CALLS, "calls");
    let history = window_at(&app, HISTORY, "history");
    let indicator = window_at(&app, CALL_INDICATOR, "call-indicator");
    let other = window_at(&app, OTHER, "settings");

    for window in [&overlay, &calls, &history, &indicator, &other] {
        for cmd in OPEN_COMMANDS {
            assert_refused(window, cmd, json!({}));
        }
    }
}
