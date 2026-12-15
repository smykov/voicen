# Calls window (UI)

**Code:** `src/routes/calls/+page.svelte`, `src/lib/calls/{callsApi,view}.ts`, the IPC mock handlers in `e2e/support/tauriMock.ts`, catalog ids `calls.error.io.{missing,not_a_folder,access_denied,disk_full,other}` in `i18n/{en,ru}.json` (T-143), the UI-only ids `calls.rename`, `calls.rename_save`, `calls.rename_cancel`, `calls.rename_title_label`, `calls.rename_speaker_label`, `calls.delete_keep`, `calls.error.not_found` (T-154, decisions #422) · **Tests that pin it:** `src/lib/calls/callsApi.test.ts`, `src/lib/calls/view.test.ts`, `e2e/calls.spec.ts` (data derived from `e2e/fixtures/calls-wire.json`, pinned by T-141). Contract: `specs/007-call-mode-record/contracts/ipc.md`. Core side: `docs/decisions/call-storage.md`. Mutation record: `docs/tasks/T-143.md` › Tests.

The page renders only what the `calls_*` commands and `settings_get` return, through the one IPC module `callsApi.ts`. Transcript text reaches the DOM only as text nodes. Every rendered string is a catalog id present in EN and RU.

## Invariants

### D1 — List order is core's

- **What breaks if you violate it:** core sorts with `newest_first` (stamp, numeric suffix); a client sort puts calls in a different order than the rest of the app.
- **Where it is enforced:** `e2e/calls.spec.ts` (reversed-list case, AC-1, AC-2).
- **Don't:** sort, reverse or re-title the list in the page. Titles and names are wire text (a damaged title is rendered by core in the UI language).

### D2 — Date and time are the digits as written

- `YYYY-MM-DD` and `HH:MM` are taken from the `startedAt` text (with or without offset) and shown as `DD.MM.YYYY HH:MM` in both languages, matching `calls.title_default`. The wall clock of the recording is the local time FR-033 means, and the result does not depend on the host's timezone. Duration is `H:MM:SS` (`MM:SS` under 1 h), `durationMs: null` shows `—`. Line time from `startMs` has the same form.
- **Where it is enforced:** `view.test.ts` (`+03:00`, `-05:00`, `Z`, no offset, near midnight and year end), e2e AC-1.
- **Don't:** use `Date` or `Intl` on `startedAt`.

### D3 — The action set of a row is one pure function of its state

- `actionsFor(state)` (order as listed): ready = copy, export md, export json, transcribe again, open folder, delete; failed = transcribe again, open folder, delete; recovered = transcribe, open folder, delete; recording = open folder; queued, transcribing = open folder, delete; damaged = open folder, delete, and the row does not open the detail (`calls_get` is `ioFailed` for it).
- Transcribe (recovered) and Transcribe again (failed, ready) invoke `calls_transcribe` through `transcribeCall(root, id)` (T-148). On success the page replaces the row with the returned `CallSummary` (now `queued`), reloads an open detail and refetches the list; a refusal (`recordingCall`, `notFound`, `ioFailed`) goes through the shared catch to `callErrorMessage` (D4). Delete asks first (D9).
- **Known survivor (T-148 bite check):** the in-place row replacement is not observable by the mock, because the following `refreshList` overwrites it; a test would need a held `calls_list`. Not covered by design.
- Rename is not a row action (decisions #422 Q1): the open detail offers it for the title (`call-rename` next to the heading) and for each speaker (`speaker-rename` in `call-speakers`) when `canRename(state)`, which is false for `recording` (core: `recordingCall`) and `damaged` (core: `ioFailed`; it opens no detail anyway). So the recording call offers neither Delete nor Rename.
- **Where it is enforced:** `view.test.ts` (`actionsFor`, `canRename`), e2e D3, T-154 (5), (7), (9).

### D4 — A failed action shows its reason

- `callErrorMessage(error)` returns `{id, args}` (`args` is `{}` when the text has no placeholder; T-154 replaced `callErrorMessageId`, which returned an id only):
  - `ioFailed{reason}` → `calls.error.io.<reason>`; an unknown or absent reason → `calls.error.io.other`;
  - `inUse{file}` → `calls.error.in_use` with `{file}` ("Could not delete: {file} is in use", decisions #422 Q5); `inUse` with no string `file` → `calls.error.io.other`, so the text never says "undefined";
  - `emptyName` → `calls.error.empty_name`, `recordingCall` → `calls.error.recording`, `notFound` → `calls.error.not_found` ("This call is no longer available.", decisions #422 Q4; names no folder);
  - anything else (another code, a rejection that is not a `CallError`) → the base `calls.error.io`, a neutral text that names no folder, file or command (T-255, decisions #377). Only an `inUse`'s `file` is carried; no other text of a rejection reaches the screen.
- One mapper serves list, detail, copy, export, open-folder, rename, rename-speaker and delete failures; one `role=alert` shows `t(id, args)` (the file name is text, never markup). A cancelled export (`saved: false`) shows nothing.
- **Alert scoping:** the error is tagged by its source (`list`, `detail`, `other`). A successful list refetch clears only a `list` error, a successful `calls_get` only a `detail` error; an action, a rename, a delete or a selection clears any.
- **Where it is enforced:** `view.test.ts` (mapper table for every code, args fill exactly the text's placeholders, ids exist in EN and RU), the failure-branch e2e tests (T-143 mutant record, T-255, T-154 (3), (6), (8)).
- **Don't:** swallow a rejection at the call, map every reason to a constant, or carry a rejection's own text into `args`.

### D5 — Search is text, never markup

- Case-insensitive substring over `line.text` (`segmentsFor` matches `RegExp(escaped query, "giu")`: Unicode case folding, Cyrillic included, original case kept); all lines stay visible; matches are `<mark>` built from text segments (`segmentsFor`). Zero matches over a non-empty query shows `calls.no_matches`.
- **Don't:** `{@html}` for marks; transcript text is untrusted.

### D6 — Speaker colour is never alone

- The label is `speakers[].name` for `line.speaker`; a fixed colour per speaker id (`me`, `s1`) sits next to the label text.

### D7 — Test data comes from the wire fixture

- The `tauriMock` helpers derive every case from `calls-wire.json` (a slice of `list.calls`, `detail` with only `text` replaced, an empty list with the fixture's `unavailableRoots`, errors from `errors.*`). No hand-written wire object; the fixture is core-generated and is not edited by hand. The default `calls_transcribe` answer of `tauriMock` (T-148) takes the stored row, sets it `queued`, drops `failReason`, and records the call.

### D8 — Events

- `calls://changed` refetches the list and, if its `{root,id}` matches, the open detail (not while that call's `calls_delete` is in flight, D9); `calls://open` selects that call; `settings://changed` updates the language and the hotkey and refetches the list, because titles are rendered in the UI language.

### D9 — Rename and delete (T-154, decisions #422)

- **Rename.** One inline editor at a time: a text input labelled `calls.rename_title_label` / `calls.rename_speaker_label`, prefilled with the current wire name, with `calls.rename_save` and `calls.rename_cancel`; Enter saves, Escape or Cancel closes it and sends nothing. The typed text goes to `calls_rename` / `calls_rename_speaker` exactly as typed: the page never trims or validates a name (core's name check decides, `docs/decisions/call-storage.md`). Save is disabled while a rename is in flight.
- **A shown name changes only from the shell.** On success the heading takes the returned `CallSummary` (title) or the returned `CallDetail` (speakers), the list is refetched, and the editor closes. On a refusal (`emptyName`, `recordingCall`, `notFound`, `ioFailed`, anything else) the alert shows `callErrorMessage` (D4), the shown name stays, and the editor stays open with the typed text (#422 Q2).
- **Delete asks first.** A row's Delete opens a modal `<dialog role="alertdialog">` (the `BuiltinLocal.svelte` pattern): body `calls.delete_confirm` (its accessible name), buttons `calls.delete_keep` and `calls.delete`, no title (#422 Q3). Keep and Escape close it and send nothing; Delete closes it and sends one `calls_delete {root, id}`. On success the page closes the detail if that call was open (and drops a pending `calls_get` reply and a `detail` alert for it), then refetches the list; on a refusal the alert shows the mapped text (`inUse` with the file) and the row stays.
- **No alert for a deleted call.** The shell may emit `calls://changed` for the call before `calls_delete` returns; while a call's delete is in flight its `calls://changed` refetches only the list, so a `calls_get` `notFound` cannot flash an alert for the call the user just deleted.
- **Where it is enforced:** e2e `T-154 (1)`–`(9)` in `e2e/calls.spec.ts`; `callsApi.test.ts` (the three wrappers hand values over unchanged).
- **Don't:** call `calls_delete` without the dialog's confirm, show the typed text as the new name, or close the editor on a refusal.

## Deviations the developer made (T-143)

- **Listener payload types are generic** (`onCallsChanged<P extends CallRef = CallRef>`, same for the other listeners), so svelte-check accepts handlers typed on a narrower payload.
- **`callsApi.ts` re-exports `onSettingsChanged` from `settingsApi.ts`**, so `settings://changed` and `settings_get` (`getSettings`) are each declared once; the listener is generic in its payload type (`docs/decisions/settings-ui.md` C).
- **Any non-`ioFailed` code maps to `calls.error.io` for now.** Superseded by T-154: every `CallError` code has its own text (D4).
- **A failed `settings_get` or a refused listen shows `error.ipc_unavailable`** in the same alert.

## Open

- none. Closed by T-142 (2026-11-16): `capabilities/calls.json` grants `allow-settings-get` and the event listen to the `calls` label (`docs/decisions/ipc-acl.md`; pinned by `src-tauri/tests/app_acl.rs`, Windows CI). T-143's own tests use the mocked IPC. D8's order (all listeners, then the first `calls_list`) is what the shell's `calls://open` delivery relies on: `docs/decisions/calls-window.md`.
