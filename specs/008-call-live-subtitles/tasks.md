# Tasks: Call Mode 1b — Live Subtitles

**Input**: `/specs/008-call-live-subtitles/`: plan.md, spec.md, research.md, data-model.md, contracts/core-subtitles.md, contracts/ipc.md, quickstart.md; `docs/decisions.md` #453–#465.

**Tests**: REQUIRED (P-004, P-005, constitution III). In every group the red tests come first, failure branches included.

**Conversion**: each **group** (`G01`…`G25`) becomes one teamwright task (`design_ref: specs/008-call-live-subtitles/tasks.md#gNN`), with one seam and one area. The orchestrator creates them; `/speckit-implement` is not used. `FR`/`SC` are the spec's numbers, `R<n>` the research items.

**Areas**: `core` (`crates/voicen-core`, Linux, `scripts/tw-run core`); `shell` (`src-tauri`, Windows CI only, tests only in `src-tauri/tests/`); `ui` (`src/`, `e2e/`); `docs`.

**Core changes that reach the shell**: a group marked **+shell compile** changes a core port, `CallDeps` or a public enum. It includes the edits that keep `src-tauri/src/call.rs` and `src-tauri/tests/call_capture.rs` compiling. The Linux gate can't see that break, so its evidence is a green Windows run on `wip/<ID>`.

**Session tests** live in `crates/voicen-core/tests/call_session.rs`, their fakes in `crates/voicen-core/tests/call_support/mod.rs`.

**Start condition**: none outside this list; **T-159** (the owner's check of 1a on Windows) comes later and blocks nothing. Until G21 lands, Subtitles isn't offered in the tray or by the hotkey, so every earlier group can ship on its own.

**Markers**: **Owner** = a step only the owner can do. **First acceptance** = must be proven before code builds on it.

## Format: `[ID] [P?] [Story?] Description`

- **[P]**: different files and no dependency on an unfinished task
- **[Story]**: US1 read both sides (P1), US2 window on top (P1), US3 independent toggles (P1), US4 missing phrases (P1), US5 engines (P2), US6 look (P3)

---

## Phase 1: Setup — trial on Windows

### G01 — Window and detection trial (area: shell) <a id="g01"></a> — First acceptance

- [ ] T001 Write trial tests in `src-tauri/tests/call_subtitles_trial.rs`: a window built like the indicator is resized, and clicked on its dismiss control with click-through on; the foreground window is the same before and after. Print the time of one speech-detection step over a 2 s window with the real Silero model (budget 50 ms per track). (R4, R11, R12)
- [ ] T002 Add the trial window to the app behind a hidden launch argument in `src-tauri/src/call_subtitles_trial.rs`, and land it on `main`: installers reach the owner only from `main` and `v*` tags, never from a `wip/` run.
- [ ] T003 **Owner**: with the build from Telegram, following the steps in `docs/decisions/call-subtitles.md`, check on a real PC: resizing by the edge without losing focus, transparency without a white flash, staying above a full-screen browser, and the dismiss control with click-through on.
- [ ] T004 Record the chosen variant or fallback for each (#462) and the detection step in `docs/decisions/call-subtitles.md`. Remove the trial window and its argument; keep the tests that still guard a chosen behaviour.

---

## Phase 2: Foundational (blocks all stories)

### G02 — Settings fields (area: core) <a id="g02"></a>

- [ ] T005 [P] Red tests in `crates/voicen-core/src/settings/`: the fields and defaults of data-model.md "Settings": `subtitle_engine` and `final_engine` "`api` | `local_server`", default `api`; `lines` "2–4", 3; `font_px` "12–40", 18; `opacity` "20–100 %", 80; `click_through` `false`; `placement` optional. A value out of range is refused. A new install has both toggles on; a file with no `calls`, no `last_combination` or no `subtitles` in it means Record only (#457). (FR-001, FR-013, FR-016, FR-018)
- [ ] T006 Implement the fields and three narrow writers (window placement, click-through, last combination) in `crates/voicen-core/src/settings/` and its `service`. A narrow writer doesn't overwrite a setting saved at the same time; a settings form opened before the tray changed click-through doesn't revert it.

### G03 — Feed with times and breaks (area: core) <a id="g03"></a> — +shell compile

- [ ] T007 Red tests in `crates/voicen-core/tests/call_session.rs`, one per rule of contracts/core-subtitles.md "Feed": order; `Break` with its time after a full channel, a loss and a drop; `Stopped` arrives with a full channel; with a 48 kHz source no sample from before a break comes out after it; a consumer that never reads doesn't delay the writer. Recorded files are byte-identical with the feed off, on, toggled and stuck. (FR-002, FR-007, FR-012)
- [ ] T008 Extend `SubtitleConsumer` and the writer thread's feed in `crates/voicen-core/src/call/session.rs`. (R1, R2)

### G04 — Phrase cutter (area: core) <a id="g04"></a>

- [ ] T009 Red tests in `crates/voicen-core/src/call/subtitles/cutter.rs` with a fake detector: a phrase ends at 600 ms without speech, at 10 s, at a break and at a gap of 600 ms or more. Audio from both sides of a break is never in one phrase. Silence gives no phrase. A failing detector falls back to the energy threshold and reports it once per track. (FR-007, FR-008)
- [ ] T010 Implement `PhraseCutter` in `crates/voicen-core/src/call/subtitles/cutter.rs`, with no thread and no clock of its own, using the detection step chosen in G01. (R3, R4)

### G05 — Engines per call role (area: core) <a id="g05"></a> — +shell compile

- [ ] T011 Red tests in `crates/voicen-core/src/call/engines.rs`: `call_engine_usable`, `call_engine_for` and `hosts_to_announce` for both roles. No key, no address, or a model whose name contains "diarize" for subtitles is not usable. A loopback host is not announced, `192.168.1.5` is; one host used by both roles is announced once; another model on the same host is not announced again (#465); hosts announced in 1a stay announced. (FR-003, FR-009, FR-018, FR-019, FR-021)
- [ ] T012 Implement `crates/voicen-core/src/call/engines.rs` and replace `new_provider_host` in `crates/voicen-core/src/call/session.rs` with it. (R7, R8)

### G06 — Final pass on its own engine (area: core) <a id="g06"></a> — +shell compile

- [ ] T013 [US5] Red tests in `crates/voicen-core/src/call/final_pass.rs`: the pass uses `final_engine` as it is when the pass starts, and never the API engine when a local server is chosen; the result names the engine used; before the first part goes to a host never announced, the notice is raised and the host remembered, also for "Transcribe again" and a queued pass; a failure to save the host doesn't stop the send. While Subtitles is on and uses the same local server, a pass on that server sends no new chunk; it resumes by itself when Subtitles goes off, and every chunk is in the result. A pass on another engine doesn't wait. (FR-018, FR-021, FR-026, FR-030)
- [ ] T014 [US5] Implement in `crates/voicen-core/src/call/{final_pass,events}.rs`: `CallNotice::ProviderNotice { host }` with a text parameter, a host-remembering port on `ApiPassRunner`, and a port that answers "is Subtitles on with this local server now", asked before each chunk (it answers no until G10 connects the session). The notice is a Windows notification that names the host, shown before the first upload and once per host. (FR-021, FR-030, decisions #467, #470)

### G07 — Placement rule and tray table (area: core) <a id="g07"></a>

- [ ] T015 [P] Red tests, then code: in `crates/voicen-core/src/call/indicator.rs`, a placement outside every monitor is moved inside by the rule of `place_indicator` (T-309: `place_subtitles`, which also limits a saved size to the work area and insets the first place by 16 px, decision #541), and no placement gives the bottom centre of the primary work area; in `crates/voicen-core/src/tray.rs`, two check rows, "Let clicks through" only while Subtitles is on, "Stop" ends both (T-309 delivers the table only: Stop enabled iff Record or Subtitles is on, the rows not offered until the shell passes a Subtitles state; that a click ends both is T-323's, decision #553), and with only Subtitles on the usual icon with the tooltip "Subtitles are on" / "Субтитры включены". (FR-001, FR-015, FR-016)

**Checkpoint**: speech becomes phrases and each call role has an engine; nothing is visible yet.

---

## Phase 3: User Story 1 — Read what both sides say (P1) 🎯

**Goal**: both sides' phrases appear as labelled lines within about 4 s.
**Independent test**: a WAV call through a mock engine gives the expected lines, labels and order.

### G08 — Queue and sending (area: core) <a id="g08"></a>

- [ ] T016 [US1] Measure the API engine's answer time on 1–10 s clips with `crates/voicen-core/examples/` (numbers only, no text) and record it in `docs/decisions/call-subtitles.md`. If two requests per track can't hold SC-001, the owner decides before T017.
- [ ] T017 [US1] Red tests in `crates/voicen-core/src/call/subtitles/queue.rs`: 2 phrases in flight per track with the API engine, 1 with a local server, and "≤ 3, oldest first" waiting; a fourth drops the oldest as `Skipped`; tracks don't wait for each other. The engine is chosen per send, so a changed engine applies to waiting phrases. A failure, time-out or malformed answer is `Failed(reason)` and the next phrase is sent. The dictation language setting is sent; a returned language is discarded. With an engine that blocks: stop returns at once, a new run sends at once, and the old answer is `Discarded`. (FR-009, FR-010, FR-011, FR-020, FR-029)
- [ ] T018 [US1] Implement `queue.rs` and `worker.rs` in `crates/voicen-core/src/call/subtitles/` by contracts/core-subtitles.md "Lifetime": the worker closes a phrase after 600 ms with no block (US1-9), assigns `seq`, and frees the audio when the answer arrives. Connections are reused between phrases. (R1, R5, R6)

### G09 — Board and view state (area: core) <a id="g09"></a>

- [ ] T019 [P] [US1] Red tests in `crates/voicen-core/src/call/subtitles/board.rs`, one per rule 1–6 of data-model.md "Board", including a lowered limit dropping the oldest-filled lines at once; and for `ViewState`: `rev` grows in the order of display calls when the worker and the session change the view at the same time. (FR-011, FR-013)
- [ ] T020 [US1] Implement `Board`, `ViewState`, `SubtitleView` and the `SubtitleDisplay` port in `crates/voicen-core/src/call/subtitles/board.rs`. (R9)

### G10 — Session with Subtitles (area: core) <a id="g10"></a> — +shell compile

- [ ] T021 [US1] Red tests in `crates/voicen-core/tests/call_session.rs`: Subtitles on opens both tracks without a recording; a track that can't be opened refuses the start with its reason; off releases both tracks when Record is off and clears the window; off, exit and shutdown don't wait for a request; off and on again starts with an empty window; `subtitles_drawn(rev)` confirms every line up to `rev`. End to end with a fake display and engine, a WAV call gives the expected views. A final pass on the same local server pauses while Subtitles is on and finishes with every chunk after it goes off. A 10-min session leaves no new file. (FR-002, FR-004, FR-022, FR-024, FR-030, SC-005)
- [ ] T022 [US1] Implement `SubtitlesRun` in `crates/voicen-core/src/call/subtitles/mod.rs` and connect it to the session, worker and view, and to the port of G06, in `crates/voicen-core/src/call/session.rs`. (R7, R10, FR-030)

### G11 — Page (area: ui) <a id="g11"></a>

- [ ] T023 [US1] Red tests in `src/lib/callSubtitles/*.test.ts` and `e2e/call-subtitles.spec.ts`, on a wire fixture of `SubtitleView`: labels "Me"/"Я" and "Other party"/"Собеседник"; order as received; an older `rev` is ignored; text is never rendered as HTML; long lines wrap, the oldest rows are hidden first and the newest phrase stays fully visible down to 280 × 96; the "off" control, the drag area and the resize edges call their commands. (FR-013, FR-014, FR-017)
- [ ] T024 [US1] Implement `src/routes/call-subtitles/` and `src/lib/callSubtitles/`, with `call_subtitles_drawn` after each drawn view and new ids in `i18n/en.json` and `i18n/ru.json`.

### G12 — Window (area: shell) <a id="g12"></a>

- [ ] T025 [US1] Red tests in `src-tauri/tests/call_subtitles.rs`: the `call-subtitles` window is built hidden, shown when the real page is ready and destroyed on close; it is always on top, has no taskbar button and is not the foreground window after show and update. A command from any other label is refused (`src-tauri/tests/app_acl.rs`). A WAV call through a local mock server reaches a view with lines. With the real Silero model, 2 min of silence and 2 min of music send nothing. (FR-014, SC-004)
- [ ] T026 [US1] Implement `src-tauri/src/call_subtitles.rs` (the `SubtitleDisplay` adapter), the commands of contracts/ipc.md in `src-tauri/build.rs` `APP_COMMANDS`, and `src-tauri/capabilities/call-subtitles.json`. (R11)

**Checkpoint**: US1 works in tests; the user can't start it yet.

---

## Phase 4: User Story 2 — Keep working while the window is on top (P1)

**Goal**: the window never takes the keyboard and returns to its place.
**Independent test**: type in another app while lines arrive, move and resize the window, restart and compare.

### G13 — Placement, focus and click-through (area: shell) <a id="g13"></a>

- [ ] T027 [US2] Red tests in `src-tauri/tests/call_subtitles.rs`: the foreground window doesn't change on move, resize or a click on "off"; the placement is saved 300 ms after the last change and restored; with `click_through` on, clicks reach the window below, and switching it applies to an open window. (FR-014, FR-015, FR-016, FR-028)
- [ ] T028 [US2] Implement placement, dragging, resizing (or the fallback from G01) and click-through in `src-tauri/src/call_subtitles.rs`. "Off" ends Subtitles only; a recording goes on.

---

## Phase 5: User Story 3 — Use Subtitles and Record independently (P1)

**Goal**: any combination, changed at any time, without harming the recording.
**Independent test**: every toggle change on recorded tracks; compare the saved files.

### G14 — Combinations, limits and saved state (area: core) <a id="g14"></a> — +shell compile

- [ ] T029 [US3] Red tests in `crates/voicen-core/tests/call_session.rs`: each row of data-model.md "SubtitlesRun" and of the stop table in contracts/core-subtitles.md; Record turned on again saves a second call; the last combination is saved when a session ends (#464); a refused toggle keeps its earlier saved value, so after "Record refused, Subtitles on" the next hotkey press tries both again; a second activation doesn't start a second session; 4 h of Subtitles only, counted again from Record off, with its own notice text (#454, #458). `meta.json` follows the toggle and keeps `subtitles: true` when both stop together. (FR-001, FR-002, FR-005, FR-023)
- [ ] T030 [US3] Implement `toggle_combination` with a result per toggle, the stop table, the 4 h rules, the saved state and the `CallSettingsPort` method for the last combination in `crates/voicen-core/src/call/{session,storage,events}.rs`, with the new texts in both i18n files.

---

## Phase 6: User Story 4 — Know when something is missing (P1)

**Goal**: every lost phrase and every device problem is visible, and the recording is safe.
**Independent test**: an engine that fails, times out or is slow; check the marks and the files.

### G15 — Track activity without a recording (area: core) <a id="g15"></a>

- [ ] T031 [US4] Red tests in `crates/voicen-core/tests/call_session.rs`: with only Subtitles on, levels arrive at most 10 times per second; a loopback that delivers no block for 60 s is declared silent; a lost track is reported. Recorded files stay byte-identical. Replace `subtitles_only_reopens_a_lost_track_silently`. (FR-006)
- [ ] T032 [US4] Move levels, silence, loss and device state out of `Recording` in `crates/voicen-core/src/call/session.rs`, so they run whenever the captures are open.

### G16 — Refusals and warnings (area: core) <a id="g16"></a> — +shell compile

- [ ] T033 [US4] Red tests in `crates/voicen-core/tests/call_session.rs`: no usable engine refuses Subtitles before any track is opened, Record still starts, and the settings open only when Subtitles was requested alone; an engine that becomes unusable leaves Subtitles on with marks; warnings not about storage move between the two windows when Record changes; with only Subtitles on, the silence, lost track, communications device and changed microphone warnings appear, the last also when the microphone fell back at the start. An engine that fails, hangs or answers nonsense leaves the recording complete. (FR-003, FR-006, FR-012, FR-020)
- [ ] T034 [US4] Implement in `crates/voicen-core/src/call/{session,indicator}.rs`. An engine panic isn't covered: the release build aborts on panic.

### G17 — Host notice for subtitles (area: core) <a id="g17"></a>

- [ ] T035 [US5] Red tests in `crates/voicen-core/tests/call_session.rs`: with Subtitles only and with both on, the notice for a new cloud host is shown and the host remembered before the first phrase goes there, also when the engine changes during a session; the worker raises it without the session lock. (FR-021)
- [ ] T036 [US5] Implement in `crates/voicen-core/src/call/session.rs` and `crates/voicen-core/src/call/subtitles/worker.rs`. (R8)

### G18 — Log lines (area: core) <a id="g18"></a>

- [ ] T037 [US3] Red tests in `crates/voicen-core/src/diag/`: the lines and fields of contracts/core-subtitles.md "Log lines", including `unconfirmed=1`; planted text, language, key, host and device name never appear. (FR-025, SC-005)
- [ ] T038 [US3] Implement the lines in `crates/voicen-core/src/diag/` and write them from the session and the worker. Replace the part of `subtitles_only_writes_nothing` that expects no log line; it still writes no file.

### G19 — Marks, warnings and levels in the page (area: ui) <a id="g19"></a>

- [ ] T039 [P] [US4] Red tests in `e2e/call-subtitles.spec.ts`: marks with reason and plural count; levels and warnings only without a recording; the dismiss control and the rectangle it reports. (FR-006, FR-011)
- [ ] T040 [US4] Implement in `src/lib/callSubtitles/` and both i18n files.

### G20 — Dismissing with click-through on (area: shell) <a id="g20"></a>

- [ ] T041 [US4] Red test in `src-tauri/tests/call_subtitles.rs`: a click on the dismiss control with click-through on dismisses the warning and doesn't change the foreground window; clicks beside it reach the window below. (FR-016, FR-028)
- [ ] T042 [US4] Implement in `src-tauri/src/call_subtitles.rs` the cursor check every 50 ms, only while click-through is on and a warning is shown, or the fallback from G01. (R12)

### G21 — Tray and hotkey (area: shell) <a id="g21"></a> — Subtitles becomes available to the user

- [ ] T043 [US3] Red tests in `src-tauri/tests/`: the tray rows act on Subtitles and click-through; the hotkey starts and stops the last combination; dictation works while Subtitles is on; `scripts/ci/` install smoke still sees its expected windows. (FR-001, FR-016)
- [ ] T044 [US3] Implement in `src-tauri/src/tray.rs` and `src-tauri/src/call.rs`.

---

## Phase 7: User Story 5 — Choose engines for calls (P2)

**Goal**: separate engines for subtitles and the final, and one notice per cloud host (G06 and G17 above are its core part).
**Independent test**: three different engines; check which one received each request.

### G22 — Engine choices in settings (area: ui) <a id="g22"></a>

- [ ] T045 [US5] Red tests in `src/lib/settings/*.test.ts` and `e2e/settings-calls.spec.ts`: two engine choices without the built-in engine; under each the host, or why it can't be used; a link to the engine's own settings. (FR-019, FR-020, FR-021)
- [ ] T046 [US5] Implement in `src/lib/settings/` and both i18n files.

---

## Phase 8: User Story 6 — Adjust how subtitles look (P3)

**Goal**: lines, font size, opacity and click-through, applied to an open window.
**Independent test**: change each setting with the window open, restart and compare.

### G23 — Window settings (area: ui) <a id="g23"></a>

- [ ] T047 [US6] Red tests: `e2e/settings-calls.spec.ts` for ranges, defaults and a tray change of click-through that a later save keeps; `e2e/call-subtitles.spec.ts` for a style change in an open window. (FR-013, FR-016, FR-020)
- [ ] T048 [US6] Implement in `src/lib/settings/` and `src/lib/callSubtitles/`.

---

## Phase 9: Polish and owner checks

### G24 — Measuring recognition (area: core) <a id="g24"></a>

- [ ] T049 Red test, then the mode `subtitles` in `crates/voicen-core/examples/wer.rs`: the same recordings through the cutter and through the final. (FR-027, SC-007)

### G25 — Docs and acceptance (area: docs) <a id="g25"></a>

- [ ] T050 Update `docs/architecture.md` (call data flow), `docs/decisions/call-subtitles.md` and the user docs: a shared screen shows the window, headphones, consent, and that with both toggles on speech is sent twice.
- [ ] T051 Run `quickstart.md` "Linux host" and "Windows CI" and record the results in `docs/decisions/call-subtitles.md`.
- [ ] T052 **Owner**: `quickstart.md` "Owner's PC", every row (SC-001, SC-002, SC-003, SC-006, SC-007).

---

## Dependencies

- **G01 first.** G01 → G04 (detection step) and G12 (window variant).
- **`session.rs`, one after another**: G03 → G05 → G10 → G14 → G15 → G16 → G17 → G18.
- G02 → G05, G07, G14. G03 → G04. G05 → G06.
- G04 + G05 → G08; G06 + G08 + G09 → G10; G09 → G11; G10 + G11 → G12.
- G07 + G12 → G13. G11 + G16 → G19. G13 + G16 + G19 → G20.
- **G21** comes after G06, G14, G17, G18 and G20: the marks, warnings, notices, log lines and click-through exist before the user can start Subtitles.
- G06 → G22. G21 + G22 → G23. G04 → G24. All → G25.

## Parallel examples (whole groups)

- **Setup and foundational**: G01 ∥ G02 ∥ G03. After G02 and G05: G06 ∥ G07.
- **US1**: G08 ∥ G09; then G10 ∥ G11.
- **US2, US3**: G12 or G13 ∥ G14.
- **US4**: G19 ∥ G17 after G16.
- **US5, US6**: G22 ∥ any `session.rs` group after G06.

## Implementation strategy

1. **Trial first** (G01): its result can change the window's design.
2. **MVP**: US1 is the core of the increment, but the first version a user can start is G21. Without the marks and warnings the user would trust incomplete text, and without the host notices the other party's voice would go to a provider unannounced.
3. **Then** the engine choices in settings (G22) and the look (G23).
4. **Close** with G24 and G25. Stage 1b is done when the owner has read one real call from start to end (SC-002).
