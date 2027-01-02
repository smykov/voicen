// The one Tauri IPC mock of the e2e suite (spec 004 T013, T-004 Investigation 6).
//
// It implements contracts/ipc.md for the commands the UI uses today and nothing more:
//
// - `settings_get` returns the stored view; `settings_speech_languages` the list.
// - `settings_save { request }` records the call, then
//   - returns the next queued scripted outcome (`queueSaveOutcome`) and changes nothing,
//     or rejects with the next queued rejection (`queueSaveRejection`), or
//   - without one: returns `Saved { view, warnings: [] }`, where `view.settings` is
//     `request.settings` and key presence follows the KeyEdits (non-blank Replace ->
//     true, Clear -> false, Untouched or blank Replace -> unchanged); the flags
//     (first_run, reset_notice, unavailable) stay as they were, as in the service. It
//     stores that view and then emits `settings://changed` with it, as the shell's
//     bridge does (after the save returns, never on a refusal).
//   The mock never validates: a refusal is always scripted, so it holds no copy of core
//   rules (P-010, decision #38).
//   After `holdSaves()`, each `settings_save` stays in flight (recorded, not answered)
//   until `releaseSave()`, so a test can act while a save is pending (T-004 r1 #10).
// - `plugin:event|listen` / `plugin:event|unlisten` keep the handler ids registered by
//   `transformCallback`, so `listen()` from @tauri-apps/api works and `emit()` reaches it.
// - `get_build_info` answers with the `buildInfo` option (a value, or `{ reject }` to
//   reject with that text; absent -> "unexpected command" like any unmocked command).
//   `setBuildInfo(page, value | { reject })` replaces that answer mid-test, for every
//   later call (the About dialog reads it on each opening; T-023).
//   After `holdBuildInfo(page)`, each `get_build_info` is recorded at once and stays in
//   flight with the answer taken at its call; `releaseBuildInfo(page)` answers every held
//   call in call order and stops holding, `releaseBuildInfo(page, "newest" | "oldest")`
//   answers only that one and keeps holding (so a test can let an earlier opening's
//   answer arrive after a later one; T-023 validation 1 M2).
// - `plugin:window|destroy { label }` is recorded and returns null: the settings window's
//   capability grants destroy (src-tauri/capabilities/default.json), and tauri's
//   onCloseRequested calls it on every close it does not prevent (T-039).
//   `plugin:window|close` is not granted and rejects like any other command.
//   With `destroy: { reject }` destroy is recorded and then rejects with that text (the
//   shell refused or failed to destroy the window; T-039 r1 #3).
// - Failure and timing options (T-039 r1 #4): `holdSettingsGet` keeps every
//   `settings_get` in flight (recorded, not answered) until `releaseSettingsGet()`, and
//   the calls after the release are answered at once;
//   `rejectListen` names events whose `plugin:event|listen` rejects (nothing registered);
//   `holdListen` (T-045, rule D) names events whose `plugin:event|listen` stays in flight
//   (recorded, no handler registered) until `releaseListen()`, which registers the held
//   handlers and then answers them; later listens of those events are answered at once.
// - Local models (spec 002 contracts/ipc.md, T-045). The mock keeps one models list
//   (option `localModels`, default: core's `list_first_run` of
//   e2e/fixtures/local-models-wire.json):
//   - `local_models_list` returns a copy of it, taken when the call is made. With
//     `holdList`, every call stays in flight (recorded, its copy already taken) until
//     `releaseList()`, so a test can change the list or emit events before the (then
//     stale) response arrives; `holdLists(page)` starts the same holding mid-test (for a
//     re-list after a download); with `listRejection` it rejects with that text;
//   - `local_model_download { id }` records the call, then rejects with the next queued
//     `FailureReason` (`queueDownloadRejection`; any payload, for a non-contract
//     rejection too) and changes nothing, or sets the row to `downloading
//     { received: 0, total: sizeBytes }` and returns null. It emits nothing (the command
//     emits nothing; progress and the end state come from the download thread, which a
//     test plays with `localModelProgress` / `localModelState`). The mock never
//     validates (busy, already downloaded, disk space): a refusal is always scripted
//     (decision #38). With `holdDownload`, every call is recorded at once and stays in
//     flight until `releaseDownload()`; only then does it run (the scripted rejection or
//     the state change above), so while it is held no row has changed (a pending invoke);
//     the calls after the release run at once;
//   - `local_model_cancel_download { id }` returns true for a downloading row and false
//     otherwise. As in core, the row stays `downloading` when the command returns: the
//     download thread records the cancel later, so the listed state becomes
//     `not_downloaded` only at the `local-model://state { not_downloaded }` emit, which
//     comes after the command returned (T-045 review r1 #8);
//   - `localModelProgress(page, id, received)` and `localModelState(page, id, state)`
//     update the list first, then emit, as core does (so a list after an event agrees
//     with it);
//   - `local_model_delete { id }` (T-019) records the call, then runs the next queued
//     script: a rejection (`queueDeleteRejection`; any payload, a FailureReason or not)
//     is thrown as is and changes nothing; an outcome (`queueDeleteOutcome(page,
//     outcome, view?)`) sets the row to `not_downloaded` and returns the outcome, and
//     with a `view` stores it and then emits `settings://changed` with it after the
//     command returned, as the change bridge does when core's selection reset was
//     published (`engineReset`). Without a script the row becomes `not_downloaded` and
//     core's `delete_outcomes.kept` is returned. The command emits no `local-model://`
//     event (option A: the UI re-lists). The mock never validates (in use, not
//     downloaded, which engine resets): a refusal or a reset is always scripted
//     (decision #38). With `holdDelete`, every call is recorded at once and stays in
//     flight, not yet run, until `releaseDelete()`; later calls run at once.
// - Overlay (spec 001 contracts/ipc.md, T-053). Payloads are core's
//   (e2e/fixtures/overlay-wire.json, `overlayWire(key)`):
//   - `overlay_ready` returns the `overlayReady` option (default: core's hidden payload
//     numbered 0, older than every fixture payload, so it hides nothing a test emits).
//     The reply is taken when the call is made; with `holdOverlayReady` every call stays
//     in flight (recorded) until `releaseOverlayReady()`, so a test can emit a newer
//     event before the (then older) reply arrives; later calls are answered at once.
//     With `overlayReady: { reject }` every call is recorded and then rejects with that
//     text (the shell could not answer; T-053 r1 #1), after the hold if there is one;
//   - `overlayState(page, payload)` emits `overlay://state` (`OVERLAY_STATE_EVENT`) as
//     the shell does;
//   - `windowLabel` is the label tauri reports for the current window (default
//     `settings`; the overlay page runs in the window labelled `overlay`).
// - Microphones (spec 004 contracts/ipc.md `settings_list_microphones`, T-012):
//   `settings_list_microphones` returns a copy of the `microphones` option (default:
//   `fakeMicrophones()`, three fake endpoints, the second one the Windows default), taken
//   when the call is made. With `microphones: { reject }` every call is recorded and then
//   rejects with that text (the command could not run). With `holdMicrophones`, every
//   call stays in flight (recorded, its copy already taken) until `releaseMicrophones()`;
//   later calls are answered at once. The list is adapter data (cpal's enumeration), not
//   a core-derived value, so it is hand-written fake data, not a core-checked fixture.
// - Connection test (spec 004 contracts/ipc.md `settings_test_connection`, T-013):
//   `settings_test_connection { request }` records the call, then answers the next queued
//   script: a result (`queueTestResult`, normally core's `testConnectionResult(kind)` from
//   e2e/fixtures/settings-wire.json) is returned as is, a rejection (`queueTestRejection`)
//   is thrown as is. With nothing queued it rejects (a test always scripts its result; the
//   mock never decides one: no URL, key or timeout rule here, decision #38). It changes no
//   state: nothing stored, no key presence, no event. After `holdTests()` each call stays
//   in flight (recorded at once, its script taken only when answered) until
//   `releaseTest()`, which answers every held call in call order and stops holding.
// - Calls (specs/007-call-mode-record contracts/ipc.md, T-143). Payloads are core's
//   (e2e/fixtures/calls-wire.json, pinned by storage::tests::calls_wire_fixture_matches_core);
//   the fixture helpers below (`callsListAll`, `callsList(n)`, `callsEmptyList`, `callsListRu`,
//   `callsDetail`, `callsDetailWithTexts`, `callsError`) derive every case from it, so no spec
//   holds a hand-written wire object:
//   - `calls_list` returns a copy of the `callsList` option (default `callsListAll()`), taken
//     when the call is made; `setCallsList(page, list)` replaces it for later calls;
//   - `calls_get { root, id }` returns a copy of the `callsDetail` option (default
//     `callsDetail()`), whatever the id (the mock never validates: a refusal is scripted);
//   - `calls_copy_markdown`, `calls_open_folder`, `calls_delete` return null, `calls_export`
//     returns `{ saved: true }`, each recorded;
//   - `calls_rename { root, id, title }` (T-154) returns that call's list summary with the title
//     replaced exactly as sent; `calls_rename_speaker { root, id, speaker, name }` returns the
//     stored detail with that speaker's name replaced; both also update the stored list and
//     detail (what a refetch returns), never validate a name (a refusal is scripted), and are
//     recorded;
//   - `calls_transcribe { root, id }` (T-148) returns that call's list summary with state
//     `queued` and no failReason (the shell's answer), updates the stored list row the same way,
//     never validates the state (a refusal is scripted) and is recorded;
//   - `queueCallsResult(page, cmd, { outcome } | { reject })` scripts the next answer of that
//     command only (one shot: the call after it gets the default answer again), so a failing
//     fake fails exactly one call.
// - Call indicator (specs/007-call-mode-record contracts/ipc.md, T-131). Payloads are core's
//   (e2e/fixtures/call-indicator-wire.json, `indicatorWire(key)`, `indicatorTickWire(key)`):
//   - `call_indicator_state` returns a copy of the `indicatorState` option (default: core's
//     `idle_en`), taken when the call is made; with `{ reject }` every call is recorded and
//     rejects with that text. With `holdIndicatorState` every call stays in flight (recorded,
//     its reply already taken) until `releaseIndicatorState()`, so a test can emit a newer
//     `indicator://state` before the (then stale) reply arrives; `indicatorRepliesAnswered`
//     counts the replies delivered;
//   - `call_indicator_stop` and `call_indicator_dismiss { warningId }` are recorded and
//     return null: the mock never removes a warning (only a state the test emits does), so
//     a page that hides a dismissed warning by itself is visible;
//   - `indicatorState(page, s)` / `indicatorTick(page, t)` emit `indicator://state` /
//     `indicator://tick` as the shell does.
// - Call subtitles (specs/008-call-live-subtitles contracts/ipc.md, T-313). Payloads are core's
//   (e2e/fixtures/call-subtitles-wire.json, `subtitlesWire(key)`):
//   - `call_subtitles_state` returns a copy of the `subtitlesState` option (default: core's
//     fresh view, `subtitlesNothingYet()`: no entries, rev 1), taken when the call is made; with
//     `{ reject }` every call is recorded and rejects with that text. With `holdSubtitlesState`
//     every call stays in flight (recorded, its reply already taken) until
//     `releaseSubtitlesState()`, so a test can emit a newer `subtitles://view` before the (then
//     older) reply arrives; `subtitlesRepliesAnswered` counts the replies delivered;
//   - `call_subtitles_drawn { rev }` and `call_subtitles_off` are recorded and return null (the
//     mock confirms and closes nothing: the page's calls are the verdict);
//   - `plugin:window|start_dragging { label }` and `plugin:window|start_resize_dragging { label,
//     value }` (what @tauri-apps/api 2.12.1 `Window.startDragging` / `startResizeDragging`
//     invoke, with the label from `windowLabel`) are recorded and return null;
//   - `subtitlesView(page, view)` emits `subtitles://view` as the shell does.
// - About's open commands (specs/006 contracts/ipc.md, T-238): `open_project_page`,
//   `open_third_party_notices` and `open_logs_folder` (no arguments) are recorded, then
//   answer what the option of that name says: `null` resolves with null, `{ reject }`
//   rejects with that value as is (an OpenError `{ code, reason }` or any other payload);
//   an absent option is "unexpected command" like any unmocked command. The answer is the
//   one set when the call was made; `setOpenCommand(page, cmd, answer)` replaces it for
//   later calls. After `holdOpenCommand(page, cmd)` each call of that command stays in
//   flight (recorded at once, answer taken at the call) until `releaseOpenCommand(page,
//   cmd, which?)` answers it (same semantics as `releaseBuildInfo`).
// - Any other command rejects, so a call outside the contract fails the test.
//
// The init script must be self-contained (it is serialized into the page), so it cannot
// import @tauri-apps/api/mocks; its registry follows that module's mockIPC.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";

// ---- Wire types (contracts/ipc.md › Wire form; serde of voicen_core) -------------
// The one TS declaration of the wire is the window's own (src/lib/settings/settingsApi.ts);
// the mock re-exports it, so a wire change is made in one TS file (T-004 r1 #8).

import type {
  ConnectionTestResult,
  InputDevice,
  SaveOutcome,
  SettingsView,
} from "../../src/lib/settings/settingsApi";
import type { DeleteOutcome, FailureReason, LocalModelView, ModelState } from "../../src/lib/local-models/localModelsApi";
import type { OverlayPayload } from "../../src/lib/overlay/overlayApi";
// The calls wire (spec 007) is declared once, in the window's callsApi.ts.
import type { CallDetail, CallError, CallList } from "../../src/lib/calls/callsApi";
export type {
  CallDetail,
  CallError,
  CallList,
  CallSummary,
  CallState,
  FailReason,
  Line,
  Speaker,
} from "../../src/lib/calls/callsApi";
// The call-indicator wire (spec 007) is declared once, in indicatorApi.ts.
import type {
  IndicatorState,
  IndicatorTick,
} from "../../src/lib/callIndicator/indicatorApi";
export type {
  IndicatorState,
  IndicatorTick,
  IndicatorWarning,
  WarningKind,
} from "../../src/lib/callIndicator/indicatorApi";
// The call-subtitles wire (spec 008) is declared once, in subtitlesApi.ts.
import type { SubtitleView } from "../../src/lib/callSubtitles/subtitlesApi";
export type {
  SubtitleEntry,
  SubtitleStyle,
  SubtitleTrack,
  SubtitleView,
} from "../../src/lib/callSubtitles/subtitlesApi";
export type {
  ConnectionTestRequest,
  ConnectionTestResult,
  EngineKind,
  FieldError,
  FormError,
  InputDevice,
  KeyEdit,
  KeySlot,
  SaveOutcome,
  SaveRequest,
  Settings,
  SettingsView,
  TestEngine,
  Warning,
} from "../../src/lib/settings/settingsApi";
// The local-model wire (spec 002) is declared once, in the window's localModelsApi.ts.
export type {
  DeleteOutcome,
  FailureReason,
  LocalModelProgress,
  LocalModelStateChange,
  LocalModelView,
  ModelId,
  ModelState,
} from "../../src/lib/local-models/localModelsApi";
// The overlay wire (spec 001) is declared once, in the overlay page's overlayApi.ts.
export type { OverlayPayload, OverlayView } from "../../src/lib/overlay/overlayApi";

export interface BuildInfo {
  version: string;
  commit: string;
}

export interface RecordedCall {
  cmd: string;
  args: unknown;
}

export interface EmittedEvent {
  event: string;
  payload: unknown;
  /** `mock` = emitted by the mock after a Saved; `test` = by `emit()`. */
  source: "mock" | "test";
}

// ---- Core-checked data (e2e/fixtures/settings-wire.json, option A3) ---------------

interface WireFixture {
  first_run_view: SettingsView;
  speech_languages: string[];
  /** Core's Saved outcome of an engine-api save with base URL http://example.com/v1 (T-015). */
  saved_insecure_api: SaveOutcome;
  /**
   * Core's Refused outcome of a save, over the first run, with post_processing enabled and
   * base_url, model and prompt "" (T-021).
   */
  refused_post_processing_on_empty: SaveOutcome;
  /**
   * Core's `ConnectionTestResult` wire, one value per kind (T-046; pinned by core's
   * e2e_settings_wire_fixture_test_connection_results_match_core).
   */
  test_connection_results: Record<TestResultKind, ConnectionTestResult>;
  /**
   * Core's `invalid` ConnectionTestResult naming engine.api.base_url url.malformed (a
   * control on Engine) and timeouts.connect timeout.range (a control on General only)
   * (T-013; pinned by core's e2e_settings_wire_fixture_test_connection_invalid_off_tab_matches_core).
   */
  test_connection_invalid_off_tab: ConnectionTestResult;
  /**
   * T-155 keys, pinned by core's tests/call_settings.rs (the `e2e_settings_wire_fixture_*`
   * tests): the view of an api.base_url `http://localhost:8000/v1` (provider_host null) and
   * the Refused outcomes on `calls.hotkey` (equal to the dictation hotkey from the call side
   * and from the dictation side; unavailable). Optional here: a fixture that lacks one is
   * reported by name by the accessor, not by a missing property.
   */
  loopback_api_view?: SettingsView;
  refused_call_hotkey_equals_dictation?: SaveOutcome;
  refused_dictation_hotkey_equals_call?: SaveOutcome;
  refused_call_hotkey_unavailable?: SaveOutcome;
  /** Core's Refused outcome of an unwritable calls.storage_root, reason access_denied (T-120). */
  refused_storage_unwritable?: SaveOutcome;
}

/** The Refused outcomes of `calls.hotkey` the fixture holds (T-155). */
export type CallHotkeyRefusal = "equals_dictation_call_side" | "equals_dictation_dictation_side" | "unavailable";

/**
 * The kinds of `ConnectionTestResult` (the wire type, declared once in settingsApi.ts);
 * the fixture holds one value of each (T-178).
 */
export type TestResultKind = ConnectionTestResult["kind"];

const fixture = JSON.parse(
  readFileSync(new URL("../fixtures/settings-wire.json", import.meta.url), "utf8"),
) as WireFixture;

/**
 * Every kind of core's fixture (the keys of `test_connection_results`, pinned by core),
 * in the fixture's order, not core's declaration order. Frozen.
 */
export const TEST_RESULT_KINDS: readonly TestResultKind[] = Object.freeze(
  Object.keys(fixture.test_connection_results) as TestResultKind[],
);

/** Core's first-run view: `defaults(None)`, no keys, `first_run: true` (a fresh copy). */
export function firstRunView(): SettingsView {
  return structuredClone(fixture.first_run_view);
}

/**
 * Core's `SaveOutcome` for a save, over the first run, of engine api with base URL
 * `http://example.com/v1` and a new API key: a Saved with one `endpoint.insecure`
 * warning on `engine.api.base_url` (T-015; a fresh copy, for `queueSaveOutcome`).
 */
export function savedInsecureApi(): Extract<SaveOutcome, { Saved: unknown }> {
  return structuredClone(fixture.saved_insecure_api) as Extract<SaveOutcome, { Saved: unknown }>;
}

/**
 * Core's `SaveOutcome` for a save, over the first run (engine none, no key edits), with
 * post-processing on and base URL, model and prompt all "": a Refused with
 * `post_processing.base_url`, `.model` and `.prompt` `required` and no form error (T-021;
 * pinned by core's e2e_settings_wire_fixture_refused_post_processing_matches_core; a fresh
 * copy, for `queueSaveOutcome`).
 */
export function refusedPostProcessingOnEmpty(): Extract<SaveOutcome, { Refused: unknown }> {
  return structuredClone(fixture.refused_post_processing_on_empty) as Extract<SaveOutcome, { Refused: unknown }>;
}

/**
 * Core's `ConnectionTestResult` of `kind` (a fresh copy, for `queueTestResult`): ok
 * (latency 123 ms), cannot_reach (host 127.0.0.1:1), invalid_key, timeout, http (500),
 * unexpected_response, invalid ([engine.api.base_url url.malformed]),
 * key_store_unavailable. A kind the fixture lacks fails here, by name.
 */
export function testConnectionResult(kind: TestResultKind): ConnectionTestResult {
  const result = fixture.test_connection_results?.[kind];
  if (result === undefined) throw new Error(`settings-wire.json has no test_connection_results.${kind}`);
  return structuredClone(result);
}

/**
 * Core's `invalid` ConnectionTestResult with one field that has a control on the Engine
 * tab (engine.api.base_url url.malformed) and one that has a control only on General
 * (timeouts.connect timeout.range) (a fresh copy, for `queueTestResult`; T-013). Core's
 * pin test pins the wire shape; the order is the fixture's, not checked against validate.
 */
export function testConnectionInvalidOffTab(): ConnectionTestResult {
  const result = fixture.test_connection_invalid_off_tab;
  if (result === undefined) throw new Error("settings-wire.json has no test_connection_invalid_off_tab");
  return structuredClone(result);
}

/**
 * Core's view with api.base_url `http://localhost:8000/v1`: `provider_host` null (T-155; a
 * fresh copy). A fixture without the key fails here, by name.
 */
export function loopbackApiView(): SettingsView {
  const view = fixture.loopback_api_view;
  if (view === undefined) throw new Error("settings-wire.json has no loopback_api_view");
  return structuredClone(view);
}

/**
 * Core's Refused outcome on `calls.hotkey` (T-155; a fresh copy, for `queueSaveOutcome`):
 * `hotkey.equals_dictation` after a change on the call side or on the dictation side, or
 * `hotkey.unavailable` from a registration conflict. A fixture without the key fails here, by name.
 */
export function refusedCallHotkey(kind: CallHotkeyRefusal): Extract<SaveOutcome, { Refused: unknown }> {
  const key = {
    equals_dictation_call_side: "refused_call_hotkey_equals_dictation",
    equals_dictation_dictation_side: "refused_dictation_hotkey_equals_call",
    unavailable: "refused_call_hotkey_unavailable",
  }[kind] as "refused_call_hotkey_equals_dictation" | "refused_dictation_hotkey_equals_call" | "refused_call_hotkey_unavailable";
  const outcome = fixture[key];
  if (outcome === undefined) throw new Error(`settings-wire.json has no ${key}`);
  return structuredClone(outcome) as Extract<SaveOutcome, { Refused: unknown }>;
}

/**
 * Core's Refused outcome of an unwritable calls.storage_root (field calls.storage_root, code
 * storage.unwritable, reason access_denied; pinned by core's tests/call_settings.rs; a fresh copy).
 */
export function refusedStorageUnwritable(): Extract<SaveOutcome, { Refused: unknown }> {
  const outcome = fixture.refused_storage_unwritable;
  if (outcome === undefined) throw new Error("settings-wire.json has no refused_storage_unwritable");
  return structuredClone(outcome) as Extract<SaveOutcome, { Refused: unknown }>;
}

/** Core's `WHISPER_ISO_639_1` in core order (a fresh copy). */
export function coreSpeechLanguages(): string[] {
  return [...fixture.speech_languages];
}

// ---- Core-checked local-model data (e2e/fixtures/local-models-wire.json, T-044) -------

/** The `ReasonView` codes the fixture holds (DownloadFailure, DownloadError and DeleteError, T-019). */
export type ReasonCode =
  | "model_in_use"
  | "not_downloaded"
  | "delete_failed"
  | "download_interrupted"
  | "checksum_mismatch"
  | "not_enough_disk_space"
  | "source_unreachable"
  | "disk_error"
  | "http_status"
  | "download_busy"
  | "already_downloaded"
  | "not_in_catalog"
  | "download_cannot_start";

interface LocalModelsFixture {
  event_names: { progress: string; state: string };
  list_first_run: LocalModelView[];
  states: Record<"not_downloaded" | "downloading" | "downloaded" | "failed", ModelState>;
  reasons: Record<ReasonCode, FailureReason>;
  /** Core's resolved values of `local_model_delete` (T-019, OQ-26 (a)). */
  delete_outcomes?: Record<DeleteOutcomeKey, DeleteOutcome>;
}

/** The fixture's delete outcomes: nothing reset, the engine reset to none, the reset write failed. */
export type DeleteOutcomeKey = "kept" | "engine_reset" | "reset_failed";

const modelsFixture = JSON.parse(
  readFileSync(new URL("../fixtures/local-models-wire.json", import.meta.url), "utf8"),
) as LocalModelsFixture;

/** Core's event names: `local-model://progress` and `local-model://state`. */
export const LOCAL_MODEL_EVENTS: Readonly<{ progress: string; state: string }> = Object.freeze({
  ...modelsFixture.event_names,
});

/** Core's `local_models_list` before any download: five rows, catalog order, all not_downloaded. */
export function localModelsFirstRun(): LocalModelView[] {
  return structuredClone(modelsFixture.list_first_run);
}

/** Core's `ReasonView` for `code` (a fresh copy); a code the fixture lacks fails here, by name. */
export function failureReason(code: ReasonCode): FailureReason {
  const reason = modelsFixture.reasons[code];
  if (reason === undefined) throw new Error(`local-models-wire.json has no reason ${code}`);
  return structuredClone(reason);
}

/** Core's `DeleteOutcome` for `key` (a fresh copy); a fixture without it fails here, by name. */
export function deleteOutcome(key: DeleteOutcomeKey): DeleteOutcome {
  const outcome = modelsFixture.delete_outcomes?.[key];
  if (outcome === undefined) throw new Error(`local-models-wire.json has no delete_outcomes.${key}`);
  return structuredClone(outcome);
}

/** A `failed` state with core's reason for `code`. */
export function failedState(code: ReasonCode): ModelState {
  return { kind: "failed", reason: failureReason(code) } as ModelState;
}

/** `localModelsFirstRun()` with the row `id` in `state` (an unknown id fails here, by name). */
export function modelsWith(id: string, state: ModelState): LocalModelView[] {
  const list = localModelsFirstRun();
  const row = list.find((model) => model.id === id);
  if (row === undefined) throw new Error(`local-models-wire.json has no model ${id}`);
  row.state = structuredClone(state);
  return list;
}

// ---- Core-checked overlay data (e2e/fixtures/overlay-wire.json, T-053) ------------------

/** The payloads the fixture holds: seq 1-5 in en, 6-10 in ru, in that order. */
export type OverlayWireKey =
  | "recording_en"
  | "processing_en"
  | "message_no_speech_en"
  | "message_microphone_access_denied_en"
  | "hidden_en"
  | "recording_ru"
  | "processing_ru"
  | "message_no_speech_ru"
  | "message_microphone_access_denied_ru"
  | "hidden_ru";

const overlayFixture = JSON.parse(
  readFileSync(new URL("../fixtures/overlay-wire.json", import.meta.url), "utf8"),
) as Partial<Record<OverlayWireKey, OverlayPayload>>;

/** contracts/ipc.md: the event the shell emits to the window labelled `overlay`. */
export const OVERLAY_STATE_EVENT = "overlay://state";

/** Core's payload `key` (a fresh copy); a key the fixture lacks fails here, by name. */
export function overlayWire(key: OverlayWireKey): OverlayPayload {
  const value = overlayFixture[key];
  if (value === undefined) throw new Error(`overlay-wire.json has no ${key}`);
  return structuredClone(value);
}

/** The default `overlay_ready` reply: core's hidden payload numbered 0 (nothing shown yet). */
export function overlayNothingYet(): OverlayPayload {
  return { ...overlayWire("hidden_en"), seq: 0 };
}

// ---- Core-checked calls data (e2e/fixtures/calls-wire.json, T-141 / T-143) ---------------

interface CallsFixture {
  list: CallList;
  damagedRu: CallList["calls"][number];
  detail: CallDetail;
  errors: {
    notFound: CallError;
    inUse: CallError;
    ioFailed: CallError;
    emptyName: CallError;
    recordingCall: CallError;
  };
}

const callsFixture = JSON.parse(
  readFileSync(new URL("../fixtures/calls-wire.json", import.meta.url), "utf8"),
) as CallsFixture;

/** Core's whole `calls_list` answer: 12 calls in core order (every state), one unavailable root (a fresh copy). */
export function callsListAll(): CallList {
  return structuredClone(callsFixture.list);
}

/** The first `n` calls of core's list (its newest `n`), core order kept, with core's unavailable roots. */
export function callsList(n: number): CallList {
  const list = callsListAll();
  if (n > list.calls.length) throw new Error(`calls-wire.json has only ${list.calls.length} calls`);
  return { calls: list.calls.slice(0, n), unavailableRoots: list.unavailableRoots };
}

/** No calls, keeping core's unavailable roots. */
export function callsEmptyList(): CallList {
  return { calls: [], unavailableRoots: callsListAll().unavailableRoots };
}

/** Core's whole list with the damaged entry as core renders it in Russian (`damagedRu`). */
export function callsListRu(): CallList {
  const list = callsListAll();
  const at = list.calls.findIndex((c) => c.state === "damaged");
  if (at === -1) throw new Error("calls-wire.json has no damaged call");
  list.calls[at] = structuredClone(callsFixture.damagedRu);
  return list;
}

/** Core's `calls_get` answer for the ready call (a fresh copy). */
export function callsDetail(): CallDetail {
  return structuredClone(callsFixture.detail);
}

/** `callsDetail()` with only the `text` of the first lines replaced (shape stays core's). */
export function callsDetailWithTexts(texts: string[]): CallDetail {
  const detail = callsDetail();
  if (texts.length > detail.lines.length) {
    throw new Error(`calls-wire.json detail has only ${detail.lines.length} lines`);
  }
  texts.forEach((text, i) => {
    detail.lines[i].text = text;
  });
  return detail;
}

/** Core's `CallError` `key` (a fresh copy): notFound, inUse (file mic.opus), ioFailed (access_denied). */
export function callsError(key: keyof CallsFixture["errors"]): CallError {
  const value = callsFixture.errors[key];
  if (value === undefined) throw new Error(`calls-wire.json has no errors.${key}`);
  return structuredClone(value);
}

// ---- Core-checked call-indicator data (e2e/fixtures/call-indicator-wire.json, T-126 / T-131) ----

/** The state values the fixture holds (every one carries `lang`). */
export type IndicatorWireKey =
  | "idle_en"
  | "idle_ru"
  | "recording_reminder_en"
  | "recording_reminder_ru"
  | "recording_no_reminder_en"
  | "warnings_en"
  | "warnings_ru";

/** The tick values the fixture holds. */
export type IndicatorTickWireKey = "tick_levels" | "tick_silent";

const indicatorFixture = JSON.parse(
  readFileSync(new URL("../fixtures/call-indicator-wire.json", import.meta.url), "utf8"),
) as Record<string, unknown>;

/** contracts/ipc.md: the events the shell emits to the window labelled `call-indicator`. */
export const INDICATOR_STATE_EVENT = "indicator://state";
export const INDICATOR_TICK_EVENT = "indicator://tick";

/** Core's `IndicatorState` `key` (a fresh copy); a key the fixture lacks fails here, by name. */
export function indicatorWire(key: IndicatorWireKey): IndicatorState {
  const value = indicatorFixture[key];
  if (value === undefined) throw new Error(`call-indicator-wire.json has no ${key}`);
  return structuredClone(value) as IndicatorState;
}

/** Core's `IndicatorTick` `key` (a fresh copy); a key the fixture lacks fails here, by name. */
export function indicatorTickWire(key: IndicatorTickWireKey): IndicatorTick {
  const value = indicatorFixture[key];
  if (value === undefined) throw new Error(`call-indicator-wire.json has no ${key}`);
  return structuredClone(value) as IndicatorTick;
}

// ---- Core-checked call-subtitles data (e2e/fixtures/call-subtitles-wire.json, T-313) ------

/** The views the fixture holds (every one carries `rev`, `lang` and `style`). */
export type SubtitlesWireKey =
  | "lines_en"
  | "lines_ru"
  | "kinds_en"
  | "kinds_ru"
  | "seq_oldest"
  | "seq_older"
  | "seq_newest"
  | "html_like"
  | "overflow"
  | "overflow_waiting"
  | "overflow_newest_too_long"
  | "click_through"
  | "warnings_ru"
  | "ids_unsorted";

const subtitlesFixture = JSON.parse(
  readFileSync(new URL("../fixtures/call-subtitles-wire.json", import.meta.url), "utf8"),
) as Record<string, unknown>;

/** contracts/ipc.md: the event the shell emits to the window labelled `call-subtitles`. */
export const SUBTITLES_VIEW_EVENT = "subtitles://view";

/** Core's `SubtitleView` `key` (a fresh copy); a key the fixture lacks fails here, by name. */
export function subtitlesWire(key: SubtitlesWireKey): SubtitleView {
  const value = subtitlesFixture[key];
  if (value === undefined) throw new Error(`call-subtitles-wire.json has no ${key}`);
  return structuredClone(value) as SubtitleView;
}

/**
 * The default `call_subtitles_state` reply: core's fresh view (opened, nothing answered yet),
 * the oldest view of the sequence with no entries and rev 1 (its rev 2 is the first line).
 */
export function subtitlesNothingYet(): SubtitleView {
  return { ...subtitlesWire("seq_oldest"), entries: [], rev: 1 };
}

// ---- Microphones (settings_list_microphones, T-012) -------------------------------

/**
 * The default `settings_list_microphones` answer (a fresh copy): three fake WASAPI-style
 * endpoint ids in enumeration order, the second one flagged as the Windows default (so
 * "the first entry is the default" is not true of it).
 */
export function fakeMicrophones(): InputDevice[] {
  return [
    {
      id: "{0.0.1.00000000}.{00000000-0000-4000-8000-0000000fa001}",
      name: "Microphone (Fake USB Audio)",
      is_default: false,
    },
    {
      id: "{0.0.1.00000000}.{00000000-0000-4000-8000-0000000fa002}",
      name: "Headset Microphone (Fake Bluetooth)",
      is_default: true,
    },
    {
      id: "{0.0.1.00000000}.{00000000-0000-4000-8000-0000000fa003}",
      name: "Line In (Fake HD Audio)",
      is_default: false,
    },
  ];
}

// ---- Install -------------------------------------------------------------------

export interface MockOptions {
  /** What `settings_get` returns first; default: `firstRunView()`. */
  view?: SettingsView;
  /** What `settings_speech_languages` returns; default: `coreSpeechLanguages()`. */
  speechLanguages?: string[];
  /** Outcomes returned by the next `settings_save` calls, in order. */
  saveOutcomes?: SaveOutcome[];
  /** `get_build_info`: a value, or `{ reject }` to make it reject with that text. */
  buildInfo?: BuildInfo | { reject: string };
  /** `plugin:window|destroy`: `{ reject }` makes it reject with that text (still recorded). */
  destroy?: { reject: string };
  /** Keep `settings_get` in flight until `releaseSettingsGet` (recorded at once). */
  holdSettingsGet?: boolean;
  /** Events whose `plugin:event|listen` rejects; no handler is registered for them. */
  rejectListen?: string[];
  /** Events whose `plugin:event|listen` stays in flight, unregistered, until `releaseListen`. */
  holdListen?: string[];
  /** What `local_models_list` returns; default: `localModelsFirstRun()`. */
  localModels?: LocalModelView[];
  /** Keep every `local_models_list` in flight until `releaseList` (recorded at once). */
  holdList?: boolean;
  /** Keep every `local_model_download` in flight, not yet run, until `releaseDownload` (recorded at once). */
  holdDownload?: boolean;
  /** `local_models_list` rejects with this text (recorded); the command cannot run. */
  listRejection?: string;
  /** Keep every `local_model_delete` in flight, not yet run, until `releaseDelete` (recorded at once). */
  holdDelete?: boolean;
  /**
   * What `overlay_ready` returns, or `{ reject }` to make every call reject with that
   * text (still recorded); default: `overlayNothingYet()`.
   */
  overlayReady?: OverlayPayload | { reject: string };
  /** Keep every `overlay_ready` in flight until `releaseOverlayReady` (recorded at once, reply taken then). */
  holdOverlayReady?: boolean;
  /** The label of the current window as tauri reports it; default `settings`. */
  windowLabel?: string;
  /**
   * What `settings_list_microphones` returns, or `{ reject }` to make every call reject
   * with that text (still recorded); default: `fakeMicrophones()`.
   */
  microphones?: InputDevice[] | { reject: string };
  /** Keep every `settings_list_microphones` in flight until `releaseMicrophones` (recorded at once, copy taken then). */
  holdMicrophones?: boolean;
  /** What `calls_list` returns first; default `callsListAll()`. */
  callsList?: CallList;
  /** What `calls_get` returns; default `callsDetail()`. */
  callsDetail?: CallDetail;
  /**
   * What `call_indicator_state` returns, or `{ reject }` to make every call reject with that
   * text (still recorded); default: `indicatorWire("idle_en")`.
   */
  indicatorState?: IndicatorState | { reject: string };
  /** Keep every `call_indicator_state` in flight until `releaseIndicatorState` (recorded at once, reply taken then). */
  holdIndicatorState?: boolean;
  /**
   * What `call_subtitles_state` returns, or `{ reject }` to make every call reject with that
   * text (still recorded); default: `subtitlesNothingYet()`.
   */
  subtitlesState?: SubtitleView | { reject: string };
  /** Keep every `call_subtitles_state` in flight until `releaseSubtitlesState` (recorded at once, reply taken then). */
  holdSubtitlesState?: boolean;
  /** `open_logs_folder`: `null` resolves, `{ reject }` rejects with that value as is; absent -> unmocked. */
  openLogsFolder?: OpenAnswer;
  /** `open_third_party_notices`: as `openLogsFolder`. */
  openThirdPartyNotices?: OpenAnswer;
  /** `open_project_page`: as `openLogsFolder`. */
  openProjectPage?: OpenAnswer;
}

/** The answer of one of About's open commands: resolve with null, or reject with `reject` as is. */
export type OpenAnswer = null | { reject: unknown };

/** About's three open commands (T-238). */
export type OpenCommand = "open_logs_folder" | "open_third_party_notices" | "open_project_page";

interface InitArg {
  view: SettingsView;
  speechLanguages: string[];
  saveOutcomes: SaveOutcome[];
  buildInfo: BuildInfo | { reject: string } | null;
  destroy: { reject: string } | null;
  holdSettingsGet: boolean;
  rejectListen: string[];
  holdListen: string[];
  localModels: LocalModelView[];
  holdList: boolean;
  holdDownload: boolean;
  listRejection: string | null;
  holdDelete: boolean;
  /** Core's `delete_outcomes.kept`, or null when the fixture has none yet. */
  deleteKept: DeleteOutcome | null;
  modelEvents: { progress: string; state: string };
  overlayReady: OverlayPayload | { reject: string };
  holdOverlayReady: boolean;
  windowLabel: string;
  microphones: InputDevice[] | { reject: string };
  holdMicrophones: boolean;
  callsList: CallList;
  callsDetail: CallDetail;
  indicatorState: IndicatorState | { reject: string };
  holdIndicatorState: boolean;
  subtitlesState: SubtitleView | { reject: string };
  holdSubtitlesState: boolean;
  openAnswers: Partial<Record<OpenCommand, OpenAnswer>>;
}

/** Installs the mock as an init script; call before `page.goto`. */
export async function installTauriMock(page: Page, options: MockOptions = {}): Promise<void> {
  const arg: InitArg = {
    view: options.view ?? firstRunView(),
    speechLanguages: options.speechLanguages ?? coreSpeechLanguages(),
    saveOutcomes: options.saveOutcomes ?? [],
    buildInfo: options.buildInfo ?? null,
    destroy: options.destroy ?? null,
    holdSettingsGet: options.holdSettingsGet ?? false,
    rejectListen: options.rejectListen ?? [],
    holdListen: options.holdListen ?? [],
    localModels: options.localModels ?? localModelsFirstRun(),
    holdList: options.holdList ?? false,
    holdDownload: options.holdDownload ?? false,
    listRejection: options.listRejection ?? null,
    holdDelete: options.holdDelete ?? false,
    deleteKept: modelsFixture.delete_outcomes?.kept ?? null,
    modelEvents: { ...modelsFixture.event_names },
    overlayReady: options.overlayReady ?? overlayNothingYet(),
    holdOverlayReady: options.holdOverlayReady ?? false,
    windowLabel: options.windowLabel ?? "settings",
    microphones: options.microphones ?? fakeMicrophones(),
    holdMicrophones: options.holdMicrophones ?? false,
    callsList: options.callsList ?? callsListAll(),
    callsDetail: options.callsDetail ?? callsDetail(),
    indicatorState: options.indicatorState ?? indicatorWire("idle_en"),
    holdIndicatorState: options.holdIndicatorState ?? false,
    subtitlesState: options.subtitlesState ?? subtitlesNothingYet(),
    holdSubtitlesState: options.holdSubtitlesState ?? false,
    openAnswers: {
      ...(options.openLogsFolder !== undefined ? { open_logs_folder: options.openLogsFolder } : {}),
      ...(options.openThirdPartyNotices !== undefined
        ? { open_third_party_notices: options.openThirdPartyNotices }
        : {}),
      ...(options.openProjectPage !== undefined ? { open_project_page: options.openProjectPage } : {}),
    },
  };
  await page.addInitScript((init: InitArg) => {
    type Handler = (data: unknown) => void;
    type Scripted = { outcome: unknown } | { reject: unknown };
    const clone = <T>(v: T): T => (v === undefined ? v : (JSON.parse(JSON.stringify(v)) as T));
    const SLOTS = ["transcription_api", "local_server", "post_processing"] as const;

    const state = {
      view: clone(init.view),
      speechLanguages: clone(init.speechLanguages),
      scripted: init.saveOutcomes.map((outcome) => ({ outcome }) as Scripted),
      calls: [] as { cmd: string; args: unknown }[],
      emitted: [] as { event: string; payload: unknown; source: "mock" | "test" }[],
      listeners: new Map<string, number[]>(),
      callbacks: new Map<number, Handler>(),
      nextId: 1,
      holding: false,
      held: [] as (() => void)[],
      holdingGet: init.holdSettingsGet,
      heldGet: [] as (() => void)[],
      holdingListen: [...init.holdListen],
      heldListen: [] as (() => void)[],
      models: clone(init.localModels) as { id: string; sizeBytes: number; state: unknown }[],
      downloadRejections: [] as unknown[],
      holdingList: init.holdList,
      heldList: [] as (() => void)[],
      holdingDownload: init.holdDownload,
      heldDownload: [] as (() => void)[],
      deleteScripts: [] as ({ outcome: unknown; view: unknown } | { reject: unknown })[],
      holdingDelete: init.holdDelete,
      heldDelete: [] as (() => void)[],
      holdingReady: init.holdOverlayReady,
      heldReady: [] as (() => void)[],
      holdingMics: init.holdMicrophones,
      heldMics: [] as (() => void)[],
      holdingIndicator: init.holdIndicatorState,
      heldIndicator: [] as (() => void)[],
      indicatorReplies: 0,
      holdingSubtitles: init.holdSubtitlesState,
      heldSubtitles: [] as (() => void)[],
      subtitlesReplies: 0,
      buildInfo: clone(init.buildInfo),
      holdingBuild: false,
      heldBuild: [] as (() => void)[],
      testScripts: [] as Scripted[],
      callsList: clone(init.callsList),
      callsDetail: clone(init.callsDetail),
      callsScripts: new Map<string, Scripted[]>(),
      holdingTests: false,
      heldTests: [] as (() => void)[],
      openAnswers: clone(init.openAnswers) as Record<string, unknown>,
      holdingOpen: new Set<string>(),
      heldOpen: new Map<string, (() => void)[]>(),
    };

    function setModelState(id: string, modelState: unknown): void {
      const row = state.models.find((model) => model.id === id);
      if (row) row.state = clone(modelState);
    }

    function transformCallback(callback?: Handler, once = false): number {
      const id = state.nextId++;
      state.callbacks.set(id, (data) => {
        if (once) state.callbacks.delete(id);
        if (callback) callback(data);
      });
      return id;
    }

    function unregisterCallback(id: number): void {
      state.callbacks.delete(id);
    }

    function emit(event: string, payload: unknown, source: "mock" | "test"): void {
      state.emitted.push({ event, payload: clone(payload), source });
      for (const id of [...(state.listeners.get(event) ?? [])]) {
        const cb = state.callbacks.get(id);
        if (cb) cb({ event, id, payload: clone(payload) });
      }
    }

    function presence(previous: boolean, edit: unknown): boolean {
      if (edit === "Clear") return false;
      if (edit !== null && typeof edit === "object" && "Replace" in edit) {
        const key = (edit as { Replace: unknown }).Replace;
        return typeof key === "string" && key.trim() !== "" ? true : previous;
      }
      return previous;
    }

    async function invoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
      state.calls.push({ cmd, args: clone(args) });
      switch (cmd) {
        case "plugin:event|listen": {
          const event = args.event as string;
          const handler = args.handler as number;
          if (init.rejectListen.includes(event)) throw new Error(`listen ${event} refused`);
          if (state.holdingListen.includes(event)) {
            await new Promise<void>((resolve) => state.heldListen.push(resolve));
          }
          const list = state.listeners.get(event) ?? [];
          list.push(handler);
          state.listeners.set(event, list);
          return handler;
        }
        case "plugin:event|unlisten": {
          const list = state.listeners.get(args.event as string) ?? [];
          const at = list.indexOf(args.eventId as number);
          if (at !== -1) list.splice(at, 1);
          return null;
        }
        case "settings_get":
          if (state.holdingGet) await new Promise<void>((resolve) => state.heldGet.push(resolve));
          return clone(state.view);
        case "settings_speech_languages":
          return clone(state.speechLanguages);
        case "settings_save": {
          if (state.holding) await new Promise<void>((resolve) => state.held.push(resolve));
          const next = state.scripted.shift();
          if (next && "reject" in next) throw clone(next.reject);
          if (next) return clone(next.outcome);
          const request = args.request as {
            settings: unknown;
            keys: Record<string, unknown>;
          };
          const keys = { ...state.view.keys };
          for (const slot of SLOTS) keys[slot] = presence(keys[slot], request.keys[slot]);
          const view = { ...clone(state.view), settings: clone(request.settings), keys };
          state.view = view as typeof state.view;
          // The bridge emits from another thread, after the save returned.
          setTimeout(() => emit("settings://changed", view, "mock"), 0);
          return { Saved: { view: clone(view), warnings: [] } };
        }
        case "local_models_list": {
          if (init.listRejection !== null) throw new Error(init.listRejection);
          const snapshot = clone(state.models);
          if (state.holdingList) await new Promise<void>((resolve) => state.heldList.push(resolve));
          return snapshot;
        }
        case "local_model_download": {
          if (state.holdingDownload) await new Promise<void>((resolve) => state.heldDownload.push(resolve));
          if (state.downloadRejections.length > 0) throw clone(state.downloadRejections.shift());
          const row = state.models.find((model) => model.id === args.id);
          if (row) row.state = { kind: "downloading", received: 0, total: row.sizeBytes };
          return null;
        }
        case "local_model_cancel_download": {
          const id = args.id as string;
          const row = state.models.find((model) => model.id === id);
          const running =
            row !== undefined && (row.state as { kind?: unknown } | null)?.kind === "downloading";
          if (!running) return false;
          const cancelled = { kind: "not_downloaded" };
          // The download thread records the cancel after the command returned: the listed
          // state changes there, then the event is emitted (core service.rs `record`).
          setTimeout(() => {
            setModelState(id, cancelled);
            emit(init.modelEvents.state, { id, state: cancelled }, "mock");
          }, 0);
          return true;
        }
        case "local_model_delete": {
          if (state.holdingDelete) await new Promise<void>((resolve) => state.heldDelete.push(resolve));
          const script = state.deleteScripts.shift();
          if (script && "reject" in script) throw clone(script.reject);
          if (!script && init.deleteKept === null) {
            throw new Error("local-models-wire.json has no delete_outcomes.kept (regenerate it)");
          }
          // Core removed the file before returning: the listed state is not_downloaded now.
          setModelState(args.id as string, { kind: "not_downloaded" });
          if (script && script.view !== null) {
            const view = clone(script.view) as typeof state.view;
            state.view = view;
            // The bridge emits from another thread, after the reset was published.
            setTimeout(() => emit("settings://changed", view, "mock"), 0);
          }
          return clone(script ? script.outcome : init.deleteKept);
        }
        case "overlay_ready": {
          // The answer is the state when the shell ran the command (or its refusal); a
          // hold only delays it.
          const reply = clone(init.overlayReady);
          if (state.holdingReady) await new Promise<void>((resolve) => state.heldReady.push(resolve));
          if ("reject" in reply) throw new Error(reply.reject);
          return reply;
        }
        case "call_indicator_state": {
          // The answer is the state when the shell ran the command (or its refusal); a hold
          // only delays it.
          const reply = clone(init.indicatorState);
          if (state.holdingIndicator) await new Promise<void>((resolve) => state.heldIndicator.push(resolve));
          state.indicatorReplies += 1;
          if ("reject" in reply) throw new Error(reply.reject);
          return reply;
        }
        case "call_indicator_stop":
        case "call_indicator_dismiss":
          return null;
        case "call_subtitles_state": {
          // The answer is the view when the shell ran the command (or its refusal); a hold
          // only delays it.
          const reply = clone(init.subtitlesState);
          if (state.holdingSubtitles) await new Promise<void>((resolve) => state.heldSubtitles.push(resolve));
          state.subtitlesReplies += 1;
          if ("reject" in reply) throw new Error(reply.reject);
          return reply;
        }
        case "call_subtitles_drawn":
        case "call_subtitles_off":
          return null;
        case "settings_list_microphones": {
          // The answer is the device list when the shell ran the command; a hold only delays it.
          const reply = clone(init.microphones);
          if (state.holdingMics) await new Promise<void>((resolve) => state.heldMics.push(resolve));
          if (!Array.isArray(reply)) throw new Error(reply.reject);
          return reply;
        }
        case "settings_test_connection": {
          // Held calls are answered in call order; the script is taken at the answer.
          if (state.holdingTests) await new Promise<void>((resolve) => state.heldTests.push(resolve));
          const next = state.testScripts.shift();
          if (next === undefined) throw new Error("settings_test_connection: no result queued");
          if ("reject" in next) throw clone(next.reject);
          return clone(next.outcome);
        }
        case "calls_list":
        case "calls_get":
        case "calls_copy_markdown":
        case "calls_export":
        case "calls_open_folder":
        case "calls_delete":
        case "calls_rename":
        case "calls_rename_speaker":
        case "calls_transcribe": {
          // The answer is the state when the command ran; a script answers one call only.
          const script = state.callsScripts.get(cmd)?.shift();
          if (script !== undefined) {
            if ("reject" in script) throw clone(script.reject);
            return clone(script.outcome);
          }
          if (cmd === "calls_rename") {
            // Default answer, derived from the fixture state (D7): the list summary of that
            // {root, id} with the title replaced as typed (the mock never validates a name:
            // a refusal is scripted). The stored list and detail follow, as the shell's would.
            const { root, id, title } = args as { root: string; id: string; title: string };
            const row = state.callsList.calls.find((c) => c.root === root && c.id === id);
            const open = state.callsDetail.summary;
            const base = row ?? (open.root === root && open.id === id ? open : undefined);
            if (base === undefined) throw new Error(`calls_rename: no call ${root} ${id} in the mock`);
            const summary = { ...clone(base), title };
            if (row !== undefined) row.title = title;
            if (open.root === root && open.id === id) open.title = title;
            return summary;
          }
          if (cmd === "calls_transcribe") {
            // Default answer, derived from the fixture state (D7; T-148): the list summary of that
            // {root, id} forced to `queued` with no failReason, as the shell answers (the mock never
            // validates a state: a refusal is scripted). The stored list row follows, so the page's
            // refetch sees what the shell's meta would show.
            const { root, id } = args as { root: string; id: string };
            const row = state.callsList.calls.find((c) => c.root === root && c.id === id);
            if (row === undefined) throw new Error(`calls_transcribe: no call ${root} ${id} in the mock`);
            row.state = "queued";
            delete row.failReason;
            return clone(row);
          }
          if (cmd === "calls_rename_speaker") {
            // Default answer: the stored detail with that speaker's name replaced as typed.
            const { root, id, speaker, name } = args as { root: string; id: string; speaker: string; name: string };
            const open = state.callsDetail;
            if (open.summary.root !== root || open.summary.id !== id) {
              throw new Error(`calls_rename_speaker: no detail for ${root} ${id} in the mock`);
            }
            const who = open.speakers.find((s) => s.id === speaker);
            if (who === undefined) throw new Error(`calls_rename_speaker: no speaker ${speaker} in the mock`);
            who.name = name;
            return clone(open);
          }
          if (cmd === "calls_list") return clone(state.callsList);
          if (cmd === "calls_get") return clone(state.callsDetail);
          if (cmd === "calls_export") return { saved: true };
          return null;
        }
        case "plugin:window|destroy":
          if (init.destroy !== null) throw new Error(init.destroy.reject);
          return null;
        case "plugin:window|start_dragging":
        case "plugin:window|start_resize_dragging":
          // What Window.startDragging / startResizeDragging invoke (@tauri-apps/api 2.12.1):
          // { label } and { label, value }; recorded, answered with null.
          return null;
        case "open_logs_folder":
        case "open_third_party_notices":
        case "open_project_page": {
          // The answer is the one set when the call was made; a hold only delays it.
          if (!(cmd in state.openAnswers)) break;
          const answer = clone(state.openAnswers[cmd]) as OpenAnswer;
          if (state.holdingOpen.has(cmd)) {
            await new Promise<void>((resolve) => {
              const held = state.heldOpen.get(cmd) ?? [];
              held.push(resolve);
              state.heldOpen.set(cmd, held);
            });
          }
          if (answer !== null) throw answer.reject;
          return null;
        }
        case "get_build_info": {
          // The answer is the one set when the call was made; a hold only delays it.
          const reply = clone(state.buildInfo);
          if (state.holdingBuild) await new Promise<void>((resolve) => state.heldBuild.push(resolve));
          if (reply === null) break;
          if ("reject" in reply) throw new Error(reply.reject);
          return reply;
        }
      }
      throw new Error(`unexpected command ${cmd}`);
    }

    const w = window as unknown as Record<string, unknown>;
    w.__TAURI_INTERNALS__ = {
      invoke,
      transformCallback,
      unregisterCallback,
      metadata: {
        currentWindow: { label: init.windowLabel },
        currentWebview: { windowLabel: init.windowLabel, label: init.windowLabel },
      },
    };
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener: (_event: string, id: number) => unregisterCallback(id),
    };
    w.__VOICEN_MOCK__ = {
      state,
      emit: (event: string, payload: unknown) => emit(event, payload, "test"),
      queue: (item: Scripted) => state.scripted.push(item),
      hold: () => {
        state.holding = true;
      },
      release: () => {
        state.holding = false;
        for (const resolve of state.held.splice(0)) resolve();
      },
      releaseGet: () => {
        state.holdingGet = false;
        for (const resolve of state.heldGet.splice(0)) resolve();
      },
      releaseListen: () => {
        state.holdingListen = [];
        for (const resolve of state.heldListen.splice(0)) resolve();
      },
      releaseList: () => {
        state.holdingList = false;
        for (const resolve of state.heldList.splice(0)) resolve();
      },
      holdLists: () => {
        state.holdingList = true;
      },
      releaseDownload: () => {
        state.holdingDownload = false;
        for (const resolve of state.heldDownload.splice(0)) resolve();
      },
      queueDownloadRejection: (payload: unknown) => state.downloadRejections.push(clone(payload)),
      setBuildInfo: (value: BuildInfo | { reject: string }) => {
        state.buildInfo = clone(value);
      },
      holdBuildInfo: () => {
        state.holdingBuild = true;
      },
      releaseBuildInfo: (which: "all" | "newest" | "oldest") => {
        if (which === "all") {
          state.holdingBuild = false;
          for (const resolve of state.heldBuild.splice(0)) resolve();
          return;
        }
        const resolve = which === "newest" ? state.heldBuild.pop() : state.heldBuild.shift();
        if (!resolve) throw new Error("no get_build_info is held");
        resolve();
      },
      setOpenCommand: (cmd: string, answer: unknown) => {
        state.openAnswers[cmd] = clone(answer);
      },
      holdOpenCommand: (cmd: string) => {
        state.holdingOpen.add(cmd);
      },
      releaseOpenCommand: (cmd: string, which: "all" | "newest" | "oldest") => {
        const held = state.heldOpen.get(cmd) ?? [];
        if (which === "all") {
          state.holdingOpen.delete(cmd);
          for (const resolve of held.splice(0)) resolve();
          return;
        }
        const resolve = which === "newest" ? held.pop() : held.shift();
        if (!resolve) throw new Error(`no ${cmd} is held`);
        resolve();
      },
      queueDelete: (script: { outcome: unknown; view: unknown } | { reject: unknown }) =>
        state.deleteScripts.push(clone(script)),
      releaseDelete: () => {
        state.holdingDelete = false;
        for (const resolve of state.heldDelete.splice(0)) resolve();
      },
      releaseOverlayReady: () => {
        state.holdingReady = false;
        for (const resolve of state.heldReady.splice(0)) resolve();
      },
      releaseMicrophones: () => {
        state.holdingMics = false;
        for (const resolve of state.heldMics.splice(0)) resolve();
      },
      releaseIndicatorState: () => {
        state.holdingIndicator = false;
        for (const resolve of state.heldIndicator.splice(0)) resolve();
      },
      releaseSubtitlesState: () => {
        state.holdingSubtitles = false;
        for (const resolve of state.heldSubtitles.splice(0)) resolve();
      },
      queueTest: (item: Scripted) => state.testScripts.push(clone(item)),
      setCallsList: (list: unknown) => {
        state.callsList = clone(list) as typeof state.callsList;
      },
      queueCalls: (cmd: string, item: Scripted) => {
        const queue = state.callsScripts.get(cmd) ?? [];
        queue.push(clone(item));
        state.callsScripts.set(cmd, queue);
      },
      holdTests: () => {
        state.holdingTests = true;
      },
      releaseTest: () => {
        state.holdingTests = false;
        for (const resolve of state.heldTests.splice(0)) resolve();
      },
      progress: (id: string, received: number) => {
        const row = state.models.find((model) => model.id === id);
        if (!row) throw new Error(`no local model ${id}`);
        row.state = { kind: "downloading", received, total: row.sizeBytes };
        emit(init.modelEvents.progress, { id, received, total: row.sizeBytes }, "test");
      },
      modelState: (id: string, modelState: unknown) => {
        if (!state.models.some((model) => model.id === id)) throw new Error(`no local model ${id}`);
        setModelState(id, modelState);
        emit(init.modelEvents.state, { id, state: modelState }, "test");
      },
    };
  }, arg);
}

// ---- Node-side helpers ---------------------------------------------------------
// Each runs in the page and reaches the mock through `window.__VOICEN_MOCK__` (set by
// the init script above); page.evaluate serializes the callback, so it uses no closure.

interface MockHandle {
  state: {
    view: SettingsView;
    calls: RecordedCall[];
    emitted: EmittedEvent[];
    listeners: Map<string, number[]>;
    models: LocalModelView[];
    indicatorReplies: number;
    subtitlesReplies: number;
  };
  emit: (event: string, payload: unknown) => void;
  queue: (item: { outcome: unknown } | { reject: unknown }) => void;
  hold: () => void;
  release: () => void;
  releaseGet: () => void;
  releaseListen: () => void;
  releaseList: () => void;
  holdLists: () => void;
  releaseDownload: () => void;
  queueDownloadRejection: (payload: unknown) => void;
  queueDelete: (script: { outcome: unknown; view: unknown } | { reject: unknown }) => void;
  releaseDelete: () => void;
  releaseOverlayReady: () => void;
  releaseMicrophones: () => void;
  releaseIndicatorState: () => void;
  releaseSubtitlesState: () => void;
  queueTest: (item: { outcome: unknown } | { reject: unknown }) => void;
  setCallsList: (list: CallList) => void;
  queueCalls: (cmd: string, item: { outcome: unknown } | { reject: unknown }) => void;
  holdTests: () => void;
  releaseTest: () => void;
  setBuildInfo: (value: BuildInfo | { reject: string }) => void;
  holdBuildInfo: () => void;
  releaseBuildInfo: (which: "all" | "newest" | "oldest") => void;
  setOpenCommand: (cmd: string, answer: OpenAnswer) => void;
  holdOpenCommand: (cmd: string) => void;
  releaseOpenCommand: (cmd: string, which: "all" | "newest" | "oldest") => void;
  progress: (id: string, received: number) => void;
  modelState: (id: string, state: ModelState) => void;
}

type MockWindow = { __VOICEN_MOCK__: MockHandle };

/** Every recorded invoke, or only those of `cmd`, in call order. */
export async function calls(page: Page, cmd?: string): Promise<RecordedCall[]> {
  const all = await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.calls);
  return cmd === undefined ? all : all.filter((c) => c.cmd === cmd);
}

/** The view the mock holds now (what the next `settings_get` would return). */
export async function storedView(page: Page): Promise<SettingsView> {
  return page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.view);
}

/** Events emitted so far (by the mock after a Saved, or by `emit`), optionally of one name. */
export async function emitted(page: Page, event?: string): Promise<EmittedEvent[]> {
  const all = await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.emitted);
  return event === undefined ? all : all.filter((e) => e.event === event);
}

/** How many handlers listen to `event` now (wait for > 0 before `emit`). */
export async function listeners(page: Page, event: string): Promise<number> {
  return page.evaluate(
    (name) => (window as unknown as MockWindow).__VOICEN_MOCK__.state.listeners.get(name)?.length ?? 0,
    event,
  );
}

/** Runs every handler registered for `event` with `{ event, id, payload }`, as the shell would. */
export async function emit(page: Page, event: string, payload: unknown): Promise<void> {
  await page.evaluate(
    ([name, data]) => (window as unknown as MockWindow).__VOICEN_MOCK__.emit(name, data),
    [event, payload] as const,
  );
}

/**
 * The user closes the window: the shell emits `tauri://close-requested` (payload null),
 * as tauri does when a JS listener for it exists (T-039 Investigation, Close).
 */
export async function requestClose(page: Page): Promise<void> {
  await emit(page, "tauri://close-requested", null);
}

/** The next `settings_save` returns `outcome` (and changes nothing). */
export async function queueSaveOutcome(page: Page, outcome: SaveOutcome): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queue({ outcome: value }),
    outcome,
  );
}

/** The next `settings_save` rejects with `payload` (contracts/ipc.md "Errors"). */
export async function queueSaveRejection(page: Page, payload: unknown): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queue({ reject: value }),
    payload,
  );
}

/** From now on each `settings_save` stays in flight until `releaseSave` (recorded at once). */
export async function holdSaves(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.hold());
}

/** Answers every held `settings_save` and stops holding. */
export async function releaseSave(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.release());
}

/** Answers every held `settings_get` and stops holding (see `holdSettingsGet`). */
export async function releaseSettingsGet(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseGet());
}

/** Registers every held `plugin:event|listen` (see `holdListen`), answers it, and stops holding. */
export async function releaseListen(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseListen());
}

/**
 * From now on `get_build_info` answers `value`, or rejects with `reject` (replaces the
 * `buildInfo` option; T-023).
 */
export async function setBuildInfo(page: Page, value: BuildInfo | { reject: string }): Promise<void> {
  await page.evaluate(
    (next) => (window as unknown as MockWindow).__VOICEN_MOCK__.setBuildInfo(next),
    value,
  );
}

/** From now on each `get_build_info` stays in flight until `releaseBuildInfo` (recorded at once, answer taken at the call). */
export async function holdBuildInfo(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.holdBuildInfo());
}

/**
 * Answers held `get_build_info` calls with the answer taken at each call. Without
 * `which`: every held call, in call order, and stops holding. With `"newest"` or
 * `"oldest"`: only that held call, and keeps holding (throws when none is held).
 */
export async function releaseBuildInfo(page: Page, which?: "newest" | "oldest"): Promise<void> {
  await page.evaluate(
    (w) => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseBuildInfo(w),
    which ?? "all",
  );
}

/** From now on `cmd` answers `answer` (null resolves, `{ reject }` rejects with it as is); T-238. */
export async function setOpenCommand(page: Page, cmd: OpenCommand, answer: OpenAnswer): Promise<void> {
  await page.evaluate(
    ([name, next]) => (window as unknown as MockWindow).__VOICEN_MOCK__.setOpenCommand(name, next as OpenAnswer),
    [cmd, answer] as const,
  );
}

/** From now on each call of `cmd` stays in flight until `releaseOpenCommand` (recorded at once, answer taken at the call). */
export async function holdOpenCommand(page: Page, cmd: OpenCommand): Promise<void> {
  await page.evaluate((name) => (window as unknown as MockWindow).__VOICEN_MOCK__.holdOpenCommand(name), cmd);
}

/**
 * Answers held calls of `cmd` with the answer taken at each call. Without `which`: every
 * held call in call order, and stops holding. With `"newest"` or `"oldest"`: only that one,
 * and keeps holding (throws when none is held).
 */
export async function releaseOpenCommand(page: Page, cmd: OpenCommand, which?: "newest" | "oldest"): Promise<void> {
  await page.evaluate(
    ([name, w]) => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseOpenCommand(name, w),
    [cmd, which ?? "all"] as const,
  );
}

// ---- Local models (spec 002, T-045) ----------------------------------------------

/** The models list the mock holds now (what the next `local_models_list` returns). */
export async function storedModels(page: Page): Promise<LocalModelView[]> {
  return page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.models);
}

/** Answers every held `local_models_list` with the copy taken at its call, and stops holding. */
export async function releaseList(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseList());
}

/** From now on each `local_models_list` stays in flight until `releaseList` (its copy taken at the call). */
export async function holdLists(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.holdLists());
}

/** Runs every held `local_model_download` (see `holdDownload`), answers it, and stops holding. */
export async function releaseDownload(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseDownload());
}

/**
 * The next `local_model_download` rejects with `payload` and changes nothing: a
 * `FailureReason` for a contract refusal (`failureReason(code)`), anything else for a
 * failure of the invoke itself.
 */
export async function queueDownloadRejection(page: Page, payload: unknown): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queueDownloadRejection(value),
    payload,
  );
}

/**
 * The download thread reports progress: the row becomes `downloading { received,
 * total: sizeBytes }`, then `local-model://progress { id, received, total }` is emitted.
 */
export async function localModelProgress(page: Page, id: string, received: number): Promise<void> {
  await page.evaluate(
    ([model, bytes]) => (window as unknown as MockWindow).__VOICEN_MOCK__.progress(model, bytes),
    [id, received] as const,
  );
}

/** A state transition: the row takes `state`, then `local-model://state { id, state }` is emitted. */
export async function localModelState(page: Page, id: string, state: ModelState): Promise<void> {
  await page.evaluate(
    ([model, next]) => (window as unknown as MockWindow).__VOICEN_MOCK__.modelState(model, next),
    [id, state] as const,
  );
}

/**
 * The next `local_model_delete` resolves with `outcome` (`deleteOutcome(key)`): the row
 * becomes `not_downloaded`; with `view` (core's selection reset was published), the mock
 * stores it and emits `settings://changed` with it after the command returned.
 */
export async function queueDeleteOutcome(page: Page, outcome: DeleteOutcome, view?: SettingsView): Promise<void> {
  await page.evaluate(
    (script) => (window as unknown as MockWindow).__VOICEN_MOCK__.queueDelete(script),
    { outcome, view: view ?? null },
  );
}

/**
 * The next `local_model_delete` rejects with `payload` and changes nothing: a
 * `FailureReason` for a contract refusal (`failureReason("model_in_use")`, ...), anything
 * else for a failure of the invoke itself.
 */
export async function queueDeleteRejection(page: Page, payload: unknown): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queueDelete({ reject: value }),
    payload,
  );
}

/** Runs every held `local_model_delete` (see `holdDelete`) in call order, answers it, and stops holding. */
export async function releaseDelete(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseDelete());
}

// ---- Overlay (spec 001, T-053) -----------------------------------------------------

/** The shell sends `payload` to the overlay: `overlay://state` reaches every registered handler. */
export async function overlayState(page: Page, payload: OverlayPayload): Promise<void> {
  await emit(page, OVERLAY_STATE_EVENT, payload);
}

/** Answers every held `overlay_ready` with the reply taken at its call, and stops holding. */
export async function releaseOverlayReady(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseOverlayReady());
}

// ---- Call indicator (spec 007, T-131) ------------------------------------------------

/** The shell sends `state` to the indicator: `indicator://state` reaches every registered handler. */
export async function indicatorState(page: Page, state: IndicatorState): Promise<void> {
  await emit(page, INDICATOR_STATE_EVENT, state);
}

/** The shell sends `tick` to the indicator: `indicator://tick` reaches every registered handler. */
export async function indicatorTick(page: Page, tick: IndicatorTick): Promise<void> {
  await emit(page, INDICATOR_TICK_EVENT, tick);
}

/** Answers every held `call_indicator_state` with the reply taken at its call, and stops holding. */
export async function releaseIndicatorState(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseIndicatorState());
}

/** How many `call_indicator_state` replies (or rejections) the mock has delivered to the page. */
export async function indicatorRepliesAnswered(page: Page): Promise<number> {
  return page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.indicatorReplies);
}

// ---- Call subtitles (spec 008, T-313) -------------------------------------------------

/** The shell sends `view` to the subtitles window: `subtitles://view` reaches every registered handler. */
export async function subtitlesView(page: Page, view: SubtitleView): Promise<void> {
  await emit(page, SUBTITLES_VIEW_EVENT, view);
}

/** Answers every held `call_subtitles_state` with the reply taken at its call, and stops holding. */
export async function releaseSubtitlesState(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseSubtitlesState());
}

/** How many `call_subtitles_state` replies (or rejections) the mock has delivered to the page. */
export async function subtitlesRepliesAnswered(page: Page): Promise<number> {
  return page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.state.subtitlesReplies);
}

// ---- Microphones (spec 004, T-012) ---------------------------------------------------

/** Answers every held `settings_list_microphones` with the list taken at its call, and stops holding. */
export async function releaseMicrophones(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseMicrophones());
}

// ---- Connection test (spec 004 settings_test_connection, T-013) -----------------------

/** The next `settings_test_connection` returns `result` (`testConnectionResult(kind)`). */
export async function queueTestResult(page: Page, result: ConnectionTestResult): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queueTest({ outcome: value }),
    result,
  );
}

/** The next `settings_test_connection` rejects with `payload` (the command could not run). */
export async function queueTestRejection(page: Page, payload: unknown): Promise<void> {
  await page.evaluate(
    (value) => (window as unknown as MockWindow).__VOICEN_MOCK__.queueTest({ reject: value }),
    payload,
  );
}

/** From now on each `settings_test_connection` stays in flight until `releaseTest` (recorded at once). */
export async function holdTests(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.holdTests());
}

/** Answers every held `settings_test_connection` in call order, and stops holding. */
export async function releaseTest(page: Page): Promise<void> {
  await page.evaluate(() => (window as unknown as MockWindow).__VOICEN_MOCK__.releaseTest());
}

// ---- Calls (spec 007, T-143) ---------------------------------------------------------

/** From now on `calls_list` returns `list` (a copy is taken at each call). */
export async function setCallsList(page: Page, list: CallList): Promise<void> {
  await page.evaluate((value) => (window as unknown as MockWindow).__VOICEN_MOCK__.setCallsList(value), list);
}

/**
 * The next `cmd` (a `calls_*` command) answers `script` and only that call: `{ outcome }`
 * resolves with it, `{ reject }` rejects with it as is (`callsError(key)` for a contract
 * refusal). The call after it gets the mock's default answer again.
 */
export async function queueCallsResult(
  page: Page,
  cmd: string,
  script: { outcome: unknown } | { reject: unknown },
): Promise<void> {
  await page.evaluate(
    ([name, item]) =>
      (window as unknown as MockWindow).__VOICEN_MOCK__.queueCalls(name, item as { outcome: unknown }),
    [cmd, script] as const,
  );
}
