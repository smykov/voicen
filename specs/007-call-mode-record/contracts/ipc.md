# Contract: Call IPC (UI ↔ `src-tauri`), windows and message catalog

The UI talks to Rust only through these commands and events, and Playwright mocks exactly these (`e2e/support/tauriMock.ts`). Every wire shape has a fixture under `e2e/fixtures/` that a core test pins (`calls-wire`, `call-indicator-wire`; the settings-wire precedent). Wire field names are camelCase. One IPC module per contract: `src/lib/calls/callsApi.ts` and `src/lib/callIndicator/indicatorApi.ts`.

## Windows

| Label | Route | Created | Focus | Product window (census) |
|---|---|---|---|---|
| `calls` | `/calls` | on tray "Calls", a "Transcript ready" → Open, or the indicator's "Open Calls" | normal window | yes |
| `call-indicator` | `/call-indicator` | built hidden at each Record start, shown without activation, destroyed at stop (NFR-03; T-130) | shown without activation (research R12); its position is recorded by the shell from the window's own moves (`calls.indicator_position`, clamped to a monitor work area) | yes, never in `helper-windows.txt`, never shown at app start |
| `settings` (exists) | `/settings` | — | — | yes; gains the Calls tab |

Each window has its own label, capability file and opener thread (settings-ui.md).

## Wire types

```ts
type CallState = "recording" | "queued" | "transcribing" | "ready" | "failed" | "recovered" | "damaged";
type FailReason = "key" | "network" | "timeout" | "provider" | "storage" | "engineNotSetUp";
interface CallSummary { id: string; root: string; title: string; startedAt: string; durationMs: number | null;
                        state: CallState; failReason?: FailReason }
interface CallList { calls: CallSummary[]; unavailableRoots: string[] }   // one entry per earlier or current root that is not available (FR-033)
interface Speaker { id: "me" | "s1"; name: string }
interface Line { startMs: number; endMs: number; track: "mic" | "system"; speaker: "me" | "s1"; lang: string | null; text: string }
interface CallDetail { summary: CallSummary; speakers: Speaker[]; lines: Line[] }
type CallError = { code: "notFound" | "inUse" | "emptyName" | "recordingCall" | "ioFailed"; file?: string; reason?: string };

// indicator events (Rust → indicator), at most 10 Hz for levels
interface IndicatorTick { elapsedMs: number; micLevel: number; systemLevel: number; micSilent: boolean; systemSilent: boolean }
interface IndicatorWarning { id: number; kind: "communicationsDevice" | "trackLost" | "micChanged" | "cantHearOtherParty"
                             | "cantHearYou" | "lowDisk" | "providerNotice"; text: string }   // text rendered in Rust
interface IndicatorState { recording: boolean; reminderVisible: boolean; reminderText: string; headphonesHint: string;
                           warnings: IndicatorWarning[];
                           lang: "en" | "ru" }  // the call's UI language while recording; idle: the settings language at that moment
```

## Commands

| Command | Args | Returns | Errors | Spec |
|---|---|---|---|---|
| `calls_list` | — | `CallList` | — | FR-033 |
| `calls_get` | `{root, id}` | `CallDetail` | `notFound`, `ioFailed` | FR-034 |
| `calls_rename` | `{root, id, title}` | `CallSummary` | `emptyName`, `recordingCall`, `notFound`, `ioFailed` | FR-035 (decisions #317) |
| `calls_rename_speaker` | `{root, id, speaker, name}` | `CallDetail` | `emptyName`, `recordingCall`, `notFound` (call or speaker id), `ioFailed` | FR-035 (decisions #317) |
| `calls_transcribe` | `{root, id}` | `CallSummary` (now `queued`) | `recordingCall`, `notFound`, `ioFailed` | FR-017, FR-027 |
| `calls_copy_markdown` | `{root, id}` | `null` | `ioFailed` | FR-036 |
| `calls_export` | `{root, id, format: "md" \| "json"}` | `{saved: boolean}` (false = dialog cancelled) | `ioFailed{reason}` | FR-036 |
| `calls_open_folder` | `{root, id}` | `null` | `ioFailed` | FR-033, FR-036 |
| `calls_delete` | `{root, id}` | `null` | `recordingCall`, `inUse{file}`, `ioFailed` | FR-037 |
| `call_indicator_stop` | — | `null` | — | FR-005 |
| `call_indicator_dismiss` | `{warningId}` | `null` | — | FR-006 |
| `call_indicator_state` | — | `IndicatorState` | — | FR-005 (on load) |

`calls_transcribe` (T-146, `docs/decisions/call-final-pass.md` Q2–Q4; shell command T-147, `src-tauri/src/call.rs`, `docs/decisions/call-final-pass.md` › Shell route): `ioFailed` when the meta change cannot be written (nothing is queued); a `recording` call that this process no longer records (listed Recovered) is recovered in place, then queued; a call already queued or transcribing is a no-op that returns `queued`. Implemented (T-147): the answer on Ok is always the call's summary forced to `queued` with no fail reason (the worker may already have taken the call); no `calls://changed` is emitted by the command (the pass emits its own once it runs: the `calls://changed` bullet below); an app without the call store or the queue answers `notFound`. UI (T-148): the Calls page offers Transcribe (recovered) and Transcribe again (failed, ready) and invokes it; `docs/decisions/calls-ui.md` D3.

Paths cross the wire only as opaque `root` strings that Rust returned in `calls_list`. Every command checks that `root` is the current or a remembered earlier root and that `id` is a folder name of the call-id grammar. Anything else is `notFound`, never a filesystem access (P-009).

Built (T-141, `call/storage.rs`; fixture `e2e/fixtures/calls-wire.json`; `docs/decisions/call-storage.md`). Wire details the types above leave open:

- **Guard.** `resolve_call(calls, default_root, root, id)` is pure (no filesystem call): `root` must equal, byte for byte, the UTF-8 text (`wire_root`) of the current root (`effective_root`) or of a member of `earlier_roots`, and `id` must pass `CallId::parse`. No path is built from wire text; the folder is the settings root joined with the parsed id. A root that is not valid Unicode lists but never matches.
- **Damaged summary (D1).** A damaged call has no `meta.json`, so its `title` is `calls.title_default` from the id's stamp in the UI language, `startedAt` is the stamp as local `YYYY-MM-DDTHH:MM:SS` (no offset), `durationMs` is `null`.
- **`calls_get` (D2, D3).** A folder that is gone is `notFound`; a damaged one is `ioFailed`. No `transcript.json` gives `lines: []` (recording, queued, failed); one that is unparsable or fails `validate` is `ioFailed`. `speakers` come from `meta.json`; `speaker`, `track` and `lang` of a line from the validated segment.
- **`ioFailed.reason` (D4)** is the `UnwritableReason` snake_case word of `reason_of(io error kind)` (`missing`, `not_a_folder`, `access_denied`, `disk_full`, `other`; never `relative`), the vocabulary of `FieldError.reason` above. `ioFailed` on an unusable call (damaged, broken transcript) has `reason: other`.
- **Export bytes and write.** Copy and export share `CallStore::export_bytes(calls, root, id, Format::{Md, Json})` (the title and names of `meta.json`). A call with no transcript is `ioFailed{reason: missing}`. `export_to(target, bytes)` takes the full path from the save dialog: a target with no parent or no file name is `ioFailed{other}`; the bytes reach the target only by rename of a tmp reserved with `create_new` as `<file>.voicen-tmp`, `-1` … `-9` (a file already there is never opened or removed); all ten names taken is `ioFailed{other}`; on any failure no tmp of this call remains and the previous target is kept. A target that is a folder fails at rename as `ioFailed`.

Settings commands are unchanged: the `calls` section is part of the existing settings wire (`settings_get` / `settings_save`, settings-wire fixture extended). Save errors add `FieldId`s `calls.hotkey` (code `hotkey.equals_dictation`; a registration conflict stays `hotkey.unavailable`), `calls.reminder`, `calls.primary_language` (unknown: `language.unsupported`), `calls.storage_root` (code `storage.unwritable`). `FieldError` gains an optional snake_case `reason`, present only for `storage.unwritable`, one of `missing`, `not_a_folder`, `relative`, `access_denied`, `disk_full`, `other`; omitted otherwise (decision #196, T-120). `SettingsView` gains `provider_host`, always present: core's FR-031 provider host of `settings.api.base_url` (`url::provider_host_of`, the loopback rule the call session shares; T-307: the session asks `call::engines::hosts_to_announce` over each role's own engine address, `docs/decisions/call-session.md` I5, while this view still follows `api.base_url`; the host under each engine choice belongs to spec 008's G22, not built yet) as text, `null` for a loopback host or an invalid URL; the Calls tab's provider line reads it and never classifies a host (decision #319, T-155). `SettingsView` also gains `call_hotkey_unavailable`, always present, a read-only bool: true exactly while the call slot's last registration attempt failed (the call hotkey taken at startup, or after a resume or unlock), false otherwise and before the call slot started; read at build time from the hotkey registrar (`HotkeyRegistrar::call_hotkey_unavailable`, the shell's one `CallHotkeyMark`), so `settings_get`, a `Saved` view and `settings://changed` all carry it, and a save that registers the call hotkey reads it cleared. The Calls tab marks `calls.hotkey` from it with `error.hotkey.unavailable` (a draft's own error on the field wins) and never infers it (decisions #306, #373, T-232).

Built (T-142, `src-tauri/src/call.rs`; `docs/decisions/calls-window.md`). Shell details the table above leaves open:

- **Commands.** `calls_list`, `calls_get`, `calls_copy_markdown`, `calls_export` and `calls_open_folder` are async commands over the managed `CallStore` and settings; an app without a call part answers an empty list / `notFound`. `calls_open_folder` uses `CallStore::folder` (the guard, then an `is_dir` check; a damaged call's folder is allowed, a gone one is `notFound`).
- **Copy.** Writes `export_bytes(Md)` once through the dictation's clipboard writer (FR-10 exclusion formats); a failed write is `ioFailed`.
- **Export.** `export_bytes` (the guard) runs first, then the native save dialog (`IFileSaveDialog`, own STA thread, no owner window). A cancel is `{saved: false}` and writes nothing; a dialog failure is `ioFailed`, not a cancel; a pick is written only by `export_to`.
- **`calls://changed`.** `{root, id}` with `root` as `wire_root`; sent with `emit_to("calls")` at a call's start and at every stop (user, hotkey, exit, system end, sleep, max length, low disk, storage), after the session lock. Rename and delete emits: the T-153 note below. A final pass emits two (T-291, through `ShellPassEvents::changed` from the pass worker thread): one after its `transcribing` write succeeds (a pass that ends before then emits the end one only) and one at its end, ready, failed or cancelled, after its last write and before its notice; the rule and its limits: `docs/decisions/call-final-pass.md`.
- **`calls://open`.** The shell entry is `call::open_calls(app, Some({root, id}))`. On a window just built it is emitted once, after the page's first `calls_list` (the page registers its listeners first); on a window that already listed, at once. `call::open_transcript(app, root, id)` (T-139) also emits it at once and does not open the window. Every emit goes through the one private `call::emit_open`. The toast "Open" button (T-213) calls `open_calls(app, Some({root, id}))` with the root the TranscriptReady notice carried, for a call this process offered; a click after a restart only starts the app (decisions #298).

Built (T-153, `src-tauri/src/call.rs`, `src-tauri/src/win/call_delete.rs`; `docs/decisions/calls-window.md` I7; Windows CI not run yet, so the shell side is unverified). Shell details of the three commands above:

- **`calls_rename`, `calls_rename_speaker`.** Call `CallStore::rename` / `rename_speaker` and return the new `CallSummary` / `CallDetail`.
- **`calls_delete`.** Goes only through the managed `PassQueue::delete` with the Windows deleter, on `spawn_blocking`; a blocking task that cannot finish is `ioFailed{other}`. A file another process holds is `inUse{file}` (the bare file name) and nothing is deleted.
- **`calls://changed`.** Also sent, to the `calls` window only, once per successful rename, speaker rename and delete; a refusal emits nothing. Every emit goes through the one private `call::emit_changed`, the final pass's two (T-291, the T-142 note above) included.

## Events (Rust → UI)

| Event | Payload | Target |
|---|---|---|
| `calls://changed` | `{root, id}` | `calls` window (state change, rename, delete, a final pass's start and end) |
| `calls://open` | `{root, id}` | `calls` window (opened from a toast or the tray) |
| `indicator://tick` | `IndicatorTick` | `call-indicator` |
| `indicator://state` | `IndicatorState` | `call-indicator` |

## UI components

- The `calls` window also invokes `settings_get` and listens to `settings://changed` (UI language and the call hotkey for the empty list; T-143). Handoff to T-142: grant `allow-settings-get` and the event listen to the `calls` label (`docs/decisions/ipc-acl.md`). Built (T-142): `capabilities/calls.json` grants both. Page invariants: `docs/decisions/calls-ui.md`.
- `src/routes/calls/+page.svelte`:
  - list newest first, with title, date and time, duration and state;
  - "No calls yet" with how to start one; unavailable-root lines;
  - detail view: lines with time, speaker colour and label, text; search that highlights matches or shows "No matches";
  - actions: rename call and speakers inline, "Transcribe" / "Transcribe again", copy, export, open folder, delete with confirmation.
- `src/routes/call-indicator/+page.svelte`:
  - "● Recording" with a timer, two level bars, the Stop button;
  - the reminder and headphones hint for 10 s at start;
  - the warning list, each warning with a dismiss button;
  - drag region;
  - all controls are buttons with accessible names.
- Settings Calls tab (`SettingsTab::Calls`, added to `TABS`): call hotkey, reminder, primary language, storage folder (with the reason on refusal), and the provider line "the other party's audio goes to provider <host>" when the host is not loopback (FR-031, FR-040).

Playwright specs (`e2e/calls.spec.ts`, `e2e/call-indicator.spec.ts`, `e2e/settings-calls.spec.ts`) cover:
- every state badge, including "Queued", failed with each reason, recovered and damaged;
- the empty list; search with matches and with none;
- rename refusals; delete of a recording call and the in-use error;
- the indicator's warning list (add, dismiss, re-arm);
- the hotkey-equal refusal; an unwritable root;
- the provider line.

## Message catalog (EN + RU, `messages!`)

The texts live in the one catalog at the repository root, `i18n/en.json` and `i18n/ru.json` (decision #13); Rust-originated ids are declared in `messages!` in `crates/voicen-core/src/i18n.rs`, the only Rust code that parses and renders them; UI-only ids are `t()` literals. `i18n/conformance.json` is the shared render-rule fixture of the Rust and UI suites and gains no call ids.

| Id | English |
|---|---|
| `tray.call` / `tray.call.record` / `tray.call.stop` / `tray.calls` | Call / Record / Stop / Calls |
| `tray.tooltip.call_recording` | Voicen — recording a call (RU: Voicen — запись звонка; decision #197 D4) |
| `tray.call.subtitles` / `tray.call.click_through` / `tray.tooltip.subtitles` | spec 008's Subtitles rows and tooltip (T-309); their EN and RU texts are in [008 contracts/ipc.md](../../008-call-live-subtitles/contracts/ipc.md) › Tray |
| `indicator.recording` | ● Recording |
| `indicator.stop` | Stop |
| `indicator.reminder` | Tell the other party the call is being recorded |
| `indicator.headphones` | Better with headphones |
| `indicator.dismiss` | Dismiss |
| `warning.communications_device` | Calls may use a different output device than the one being recorded |
| `warning.track_lost.mic` / `.system` | Microphone lost — recording silence / Output device lost — recording silence |
| `warning.mic_changed` | Microphone changed to the Windows default |
| `warning.cant_hear_other_party` | Can't hear the other party — check the output device |
| `warning.cant_hear_you` | Can't hear you — check the microphone |
| `warning.low_disk` | Less than 1 GB free in the calls folder |
| `warning.provider_notice` | The other party's audio goes to provider {host} (indicator kind `providerNotice`, FR-031; since T-308 also the toast of `CallNotice::ProviderNotice`, before the first upload of a final pass on a host never announced, no button; `core-call.md` › Send gate) |
| `notice.call_refused.{mic,system,root}.{reason}` | Can't start recording: <part> — <reason> |
| `notice.call_saved` | Call saved — transcribing |
| `notice.transcript_ready` / `notice.open` | Transcript ready / Open |
| `notice.pass_failed.{reason}` | Transcription failed: <reason> |
| `notice.stopped.{sleep,max_length,low_disk,storage}` | Recording stopped: … |
| `notice.call_hotkey_conflict` | The call hotkey is in use by another program |
| `exit.recording.question` | A call is being recorded. Save it and exit? |
| `calls.title_default` | Call {day}.{month} {hour}:{minute} (each a two-digit value; the catalog allows only `{[a-z][a-z0-9_]*}` placeholders) |
| `calls.empty` | No calls yet — choose Call › Record in the tray or press {hotkey} |
| `calls.state.{recording,queued,transcribing,ready,failed,recovered,damaged}` | … ("Recovered after a crash") |
| `calls.failed.{key,network,timeout,provider,storage,engine_not_set_up}` | … ("Set up the API engine") |
| `calls.root_unavailable` | Folder not available: {root} |
| `calls.search` / `calls.no_matches` | Search / No matches |
| `calls.transcribe` / `calls.transcribe_again` / `calls.copy` / `calls.export_md` / `calls.export_json` / `calls.open_folder` / `calls.delete` / `calls.delete_confirm` | … |
| `calls.error.in_use` / `calls.error.empty_name` / `calls.error.recording` | could not delete: {file} is in use / … |
| `calls.error.not_found` (T-154, UI-only, no placeholder) | This call is no longer available. (RU: Этот звонок больше недоступен.) — the text of `notFound` on every `calls_*` command |
| `calls.rename` / `calls.rename_save` / `calls.rename_cancel` (T-154, UI-only) | Rename / Save / Cancel (RU: Переименовать / Сохранить / Отмена) |
| `calls.rename_title_label` / `calls.rename_speaker_label` (T-154, UI-only) | Call title / Speaker name (RU: Название звонка / Имя участника) — the labels of the inline editors |
| `calls.delete_keep` (T-154, UI-only) | Keep (RU: Оставить) — the delete confirmation's cancel button; its confirm button is `calls.delete`, its body `calls.delete_confirm`, no title |
| `calls.error.io` (T-255) | Could not complete the action. |
| `calls.error.io.missing` (T-143) | Could not complete the action: the file or folder is not available |
| `calls.error.io.not_a_folder` (T-143) | Could not complete the action: the path is not a folder |
| `calls.error.io.access_denied` (T-143) | Could not complete the action: access denied |
| `calls.error.io.disk_full` (T-143) | Could not complete the action: the disk is full |
| `calls.error.io.other` (T-143) | Could not complete the action: the file could not be read or written |
| `speaker.me` / `speaker.other` | Me / Other party (RU: Я / Собеседник) |
| `settings.tab.calls`; `settings.field_label.calls.hotkey` / `.reminder` / `.primary_language` / `.storage_root` (T-120) | Calls / Call recording shortcut / Remind me to record calls / Primary call language / Folder for call recordings |
| `settings.calls.provider_notice` | The other party's audio goes to provider {host} |
| `error.storage.unwritable` (T-120, no placeholder) | The generic refusal text; there is no `settings.calls.storage_unwritable` `{reason}` template (#198) |
| `settings.calls.unwritable.<reason>` (T-155, UI-only, no placeholder) | One full message per `UnwritableReason`, chosen by the Calls tab from `FieldError.reason` (decision #319 Q2): missing / not_a_folder / relative / access_denied / disk_full / other, e.g. "This folder can't be written: access denied" |

RU texts are added with the EN ones in the same task; the existing catalog checks (`Catalog::parity_problems` and the ids-exist-in-both-catalogs tests in `i18n.rs`) enforce parity. Byte counts use `formatSize`.
