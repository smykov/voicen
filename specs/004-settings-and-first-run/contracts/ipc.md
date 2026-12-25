# Contract: Tauri IPC (UI ↔ shell)

The UI calls only these commands and listens only to these events for this feature. The Playwright mock (`e2e/support/tauriMock.ts`) implements exactly this contract. Payloads are JSON with the types of [data-model.md](../data-model.md). No payload sent **to** a window ever contains a key.

## Commands

| Command | Args | Returns | Notes |
|---|---|---|---|
| `settings_get` | — | `SettingsView` | current saved settings + key presence + first-run/reset/unavailable flags |
| `settings_save` | `{ request: SaveRequest }` | `SaveOutcome` | all-or-nothing; `KeyEdit.Replace` carries the typed key once, UI → shell only |
| `settings_speech_languages` | — | `string[]` | core's `WHISPER_ISO_639_1` in core order (97 codes, #30); the speech-language picker's list, never re-spelled in the UI (T-030) |
| `settings_test_connection` | `{ request: ConnectionTestRequest }` | `ConnectionTestResult` | never changes settings or keys; at most one in flight per window (UI disables the button) |
| `settings_list_microphones` | — | `[{ id, name, is_default }]` | provided by 001's capture enumeration; `name` may be `""` = the OS gave no name (the page shows `mic_name.unnamed`, T-188); the saved microphone is shown "(not connected)" when absent; a list that cannot be read rejects with `{ "code": "ipc.unavailable" }`, never an empty list (T-012) |
| `local_models_list` (002) | — | 002's model list | used by the Engine tab for the built-in model selection |

Errors: a command that cannot run at all rejects with `{ code: "ipc.unavailable" }`; the UI shows `error.ipc_unavailable` and keeps the draft.

Built (T-030): `settings_get`, `settings_save` (runs off the main thread), `settings_speech_languages`, and the `settings://changed` event. Malformed `settings_save` args reject with Tauri's `invalid args` text followed by a fixed message (`invalid save request: ...`, `invalid key edits: ...`, `invalid key edit: ...`, `invalid key: ...`) that never quotes the input, so a mistyped key never reaches a window (T-030 J1). Built (T-046): `settings_test_connection` (async; core's blocking call runs on `spawn_blocking`; one `settings test_connection` log line, no host); malformed args reject with Tauri's `invalid args` text followed by `invalid connection test request: ...`, which never quotes the input. UI side built (T-013): `testConnection` in `settingsApi.ts`, called only by the settings page, which keeps one run per window (the button stays disabled until the shell answers) and maps each `kind` to its text (`connectionTest.ts::testMessage`); docs/decisions/settings-ui.md T.

## Wire form (serde impls in `voicen_core`, pinned by core tests on the Linux gate)

| Type | Direction | JSON |
|---|---|---|
| `SaveRequest` | UI → shell | `{ "settings": Settings, "keys": KeyEdits, "click_through": bool }`; `click_through` is optional (absent = the save keeps the stored `calls.subtitle_window.click_through`; present = the form changed it, the save stores that value; any other type is `invalid save request`; T-304, [spec 008 data-model › Settings](../../008-call-live-subtitles/data-model.md#settings-settingsjson-section-calls)) |
| `KeyEdits` | UI → shell | `{ "transcription_api": KeyEdit, "local_server": KeyEdit, "post_processing": KeyEdit }`; all three required, unknown fields ignored |
| `KeyEdit` | UI → shell | `"Untouched"` \| `"Clear"` \| `{ "Replace": "<key>" }` (the key unchanged; the service trims it) |
| `SettingsView` | shell → UI | `{ "settings": Settings, "keys": { "transcription_api": bool, "local_server": bool, "post_processing": bool }, "first_run": bool, "reset_notice": bool, "unavailable": bool, … }`; `unavailable` only after an `Unavailable` load (decision #38 Q4, T-004). `…` is the call-mode fields, stated only by spec 007 [contracts/ipc.md › Commands](../../007-call-mode-record/contracts/ipc.md#commands) (the paragraph "Settings commands are unchanged"); the full wire is the serde form of `SettingsService::view()`, pinned by `e2e/fixtures/settings-wire.json` (core test `e2e_settings_wire_fixture_matches_core`) |
| `SaveOutcome` | shell → UI | `{ "Saved": { "view": SettingsView, "warnings": [Warning] } }` \| `{ "Refused": { "errors": [FieldError], "form_error": FormError \| null } }` |
| `FieldError` | shell → UI | `{ "field": FieldId, "code": ErrorCode }` (plus an optional `reason` for `storage.unwritable`, spec 007 contracts/ipc.md); the UI shows `error.<code>`, or `settings.calls.unwritable.<reason>` when `reason` is set (T-155) |
| `Warning` | shell → UI | `{ "field": FieldId, "code": "endpoint.insecure", "message": MessageId }`; `message` is `WarningCode::message_id()` (`settings.warning.endpoint_insecure`); listed in `Saved.warnings` by core's `save_warnings`, never in `Refused`; the UI renders `t(message)` and holds no URL rule (T-015, decision #52) |
| `FormError` | shell → UI | `{ "kind": "write_failed" \| "settings_unavailable" \| "partially_restored", "message": MessageId, "not_restored"?: [FieldId] }`; `not_restored` only on `partially_restored`; `message` is `FormError::message_id()` (`settings.write_failed`, `notice.settings_unavailable`, `settings.partially_restored`) |
| `ConnectionTestRequest` | UI → shell | `{ "engine": "api" \| "local_server", "base_url": string, "model": string, "key": KeyEdit, "timeouts": TimeoutSettings }`; all required |
| `ConnectionTestResult` | shell → UI | tagged by `kind`: `{ "kind": "ok", "latency_ms": n }` \| `{ "kind": "cannot_reach", "host": "host[:port]" }` \| `{ "kind": "invalid_key" }` \| `{ "kind": "timeout" }` \| `{ "kind": "http", "status": n }` \| `{ "kind": "unexpected_response" }` \| `{ "kind": "invalid", "errors": [FieldError] }` \| `{ "kind": "key_store_unavailable" }`; pinned by `e2e/fixtures/settings-wire.json` `test_connection_results` (T-046) |
| `FieldId` / `ErrorCode` / `MessageId` | shell → UI | the dotted string (`"engine.api.base_url"`, `"timeouts.api_transcription"`, `"url.malformed"`, `"settings.write_failed"`): `as_str()` / the catalog id, the one spelling |

## Events (shell → windows)

| Event | Payload | When |
|---|---|---|
| `settings://changed` | `SettingsView` (`SettingsService::view()`) | after every `Saved`, from any caller, exactly once; never after a `Refused`. Emitted only by the shell's subscribe bridge (`settings_ipc::spawn_change_bridge`, T-030), not by `settings_save`. All open windows re-render, and switch language if `ui_language` changed. After a startup reset no event is sent (no window exists yet); the window reads `reset_notice` through `settings_get` |
| `settings://focus` | `{ tab: "engine"\|"recording"\|"output"\|"post_processing"\|"history"\|"general", field?: FieldId }`; `tab` is `SettingsTab::as_str`, `field` is omitted (not `null`) when absent | the settings window is requested on a tab while already open (spec FR-002): emitted to label `settings` only by `settings_window::open`, once per such request, never on the open that creates the window (T-037), and never for a `Front` request (tray "Settings", second launch: the window keeps its tab; T-052) |

## Window

- Label `settings`, URL `settings?tab=<tab>[&field=<FieldId>]`, single instance, created on demand and destroyed on close. Created only by `src-tauri` `settings_window::open(app, tab, field)` (title `Voicen`, 800 × 600); a call while it exists unminimizes, shows and focuses it, leaves its URL unchanged and emits `settings://focus`. At start the shell opens it only when `startup_action` says so (FirstRun, Reset, Unavailable → tab `engine`; Loaded → none), through `settings_window::on_ready` on `RunEvent::Ready`. `tauri.conf.json` declares no window (T-037).
- One opener (T-052): at runtime `open` runs only on the app's one opener thread. Every caller posts with `settings_window::request(app, target)` and never waits; requests run one at a time in posting order, so concurrent requests leave exactly one window and never an "already exists" error. Targets: `Tab(tab, field)` is `open(tab, field)` (the startup executor; the engine = none press, T-006); `Front` brings an open window forward on the tab it shows (unminimized, shown, focused, no `settings://focus`), or opens it on `engine` when none is open: the tray "Settings" item and a second launch of the app (OQ-11 Q2 default). A second launch with `--autostart` opens nothing (FR-019). A failed open writes one `warning kind=settings_window_failed` log line.
- Capability (`src-tauri/capabilities/default.json`, label `settings` only; decision #45): `core:event:allow-listen`, `core:event:allow-unlisten`, `core:window:allow-destroy`. Every other `plugin:*` command is refused. The app commands above are ACL-checked per label (T-049, `docs/decisions/ipc-acl.md`): the same capability grants `allow-get-build-info`, `allow-settings-*` and `allow-local-model*` to `settings` only, so any other window is refused (`overlay_ready` is granted to `overlay` only, `capabilities/overlay.json`).
- Close request: the UI calls `onCloseRequested`; with unsaved changes it prevents the close and shows the discard dialog; otherwise the window closes.

## Example (`settings_save` refused at validation: all field errors at once; OS steps are not attempted)

```json
{ "Refused": { "errors": [ { "field": "engine.api.base_url", "code": "url.malformed" },
                            { "field": "history.size", "code": "history.size_range" } ],
               "form_error": null } }
```
