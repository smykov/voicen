# Call subtitles (spec 008, call mode 1b)

**Code:** `src-tauri/src/call_subtitles_trial.rs` (temporary, removed in T004), `src-tauri/src/overlay_class.rs` (`SUBTITLES_TRIAL`, `set_click_through`), `src/routes/call-subtitles-trial/+page.svelte` (temporary); `crates/voicen-core/src/call/subtitles/cutter.rs` (`PhraseCutter`, T-306); the page, T-313: `src/routes/call-subtitles/+page.svelte` through `src/lib/callSubtitles/{subtitlesApi,view}.ts` (the "Page (G11)" section) · **Tests that pin it:** `src-tauri/tests/call_subtitles_trial.rs`, `crates/voicen-core/tests/launch_args_subtitles_trial.rs`, the in-module tests of `cutter.rs` (`call::subtitles::cutter::tests`), `src/lib/callSubtitles/*.test.ts` and `e2e/call-subtitles.spec.ts` on `e2e/fixtures/call-subtitles-wire.json`, pinned by `crates/voicen-core/tests/call_subtitles_wire.rs`

Tasks: T-303 (the G01 trial), T-306 (the phrase cutter, G04), T-313 (the page, G11). Why: `specs/008-call-live-subtitles/research.md` R3, R4, R11, R12; decisions #462, #509-#511.

## Trial (G01): owner check

Task T-303, step T003. The trial window is a throwaway: it exists only behind the hidden argument `--subtitles-trial` and is removed in T004.

**Build.** The installer from Telegram, sent from `main` after T-303 lands. The version is the one in the repo's version source (`Cargo.toml` `[workspace.package]`, `src-tauri/tauri.conf.json`): 0.1.0 at the time of writing; take the newest installer that carries the T-303 merge.

**Start.**

1. Quit Voicen from the tray (Exit). A second launch with the flag only brings Settings to the front (#509).
2. Run `voicen.exe --subtitles-trial`. A small translucent window appears with a bar on top: a warning text and a Dismiss button, and two lines of sample text below.

**Shape of the window.** Only the top bar (40 logical px, `CONTROL_BAR_HEIGHT`) takes clicks. The rest of the window is click-through. So resize by the top edge or the top corners: drag the top edge.

**Checks.** Each has an expected result; report pass or fail.

1. Resize without taking focus. Open Notepad and start typing. Drag the top edge of the trial window. Expected: the window resizes and the caret in Notepad keeps typing (Notepad stays the active window).
2. No white frame. Close the trial window by quitting it, start it again over the desktop and watch it appear. Expected: no white frame or flash; the background is transparent from the first frame.
3. Above a full-screen browser. Put a browser in full screen (F11). Expected: the trial window stays above it.
4. Click-through and Dismiss. With Notepad behind the window, click the sample text below the bar. Expected: Notepad (behind) gets the click. Then click Dismiss. Expected: the warning goes away (the bar reads "Dismissed") and Notepad keeps the focus (keep typing).

**What to report.** Pass or fail per check (1-4), and for a failed check the fallback from #462 (R11, R12):

| Failed check | Fallback |
|---|---|
| 1 resize | The size is set in settings; the window is only dragged (#462 A) |
| 2 white frame, 3 above full screen | Transparency: an opaque page and a layered window with one alpha value, which also fades the text (R11) |
| 4 Dismiss with click-through on | Click-through pauses while a warning is shown (R12) |

Check 3 failing is not covered by a named fallback in R11 (it names one for transparency only): report it as a failure and the planning answers.

The detection step is not an owner check: its time is printed by CI (`subtitles-detect-timing:`) and nothing is timed on the owner's PC (#511).

## Decided

Placeholder for T004. Filled from the owner's report and the CI line, never before.

| Item | Decided |
|---|---|
| 1 Resize by the top edge without losing focus | to fill (T004) |
| 2 Transparency without a white frame | to fill (T004) |
| 3 Above a full-screen browser | to fill (T004) |
| 4 Dismiss with click-through on | to fill (T004) |
| Detection step, 250 ms or 500 ms (R4: 500 ms if over the 50 ms budget), from CI's `subtitles-detect-timing:` line | to fill (T004) |

## Phrase cutter (G04)

Task T-306 (steps T009 and T010), 2026-12-25. The what is the contract, `specs/008-call-live-subtitles/contracts/core-subtitles.md` › Phrase cutter; the tests and the wrong sketches they catch are in `docs/tasks/T-306.md` › Tests. This section is the why: the contract's first draft against what the code keeps, as the task record's Investigation states it (the six differences, then the rules the contract's text did not carry). No owner decision is recorded here (`analysis.decides_on` is empty); the tests that pin each rule are named in the task record, and the two rules without one are marked below.

| Was (the contract's first draft) | Decided | Why |
|---|---|---|
| `new(track, spans: Box<dyn SpeechSpans>, fallback)` | `spans: Option<Arc<dyn SpeechSpans>>`; `None` uses the energy threshold from the first detection and reports it in that output | FR-008: the detector may not be loaded. `PassRunner`'s `primary` and the shell's `detector` have this shape; an `Arc` lets both tracks share the worker's one detector |
| `break_at(at) -> Option<Phrase>` | `break_at(at) -> CutOutput`, like `audio` | up to one step (250 ms) of audio is unanalysed at a break, so `break_at` runs one more detection over the tail. That call can be the first to fail (the flag must travel with it) and it can close two phrases (the open one at its pause inside the tail, then new speech) |
| `Phrase` with `seq` (data-model.md) | `Phrase { track, start, speech_end, audio }`, no `seq` | the worker assigns `seq`, one count for both tracks (`board::PhraseKey`) |
| `Phrase.audio` unspecified | an `AudioBuffer` | the feed carries `Vec<f32>`; `SpeechSpans` and `Engine::transcribe` take `AudioBuffer`; `AudioBuffer::from_frames` converts at 16 kHz mono without resampling |
| a jump of ≥ 600 ms ends a phrase (R3), with no word on who finds it | the cutter ends the phrase itself at a stamp jump of 600 ms or more away from the last block's end | `SubtitleFeed::block` resets its resampler only above 200 ms and sends no `Break` for a smaller jump; the consumer sees a gap only as a jump in `at` (T-305's follow-up r1#2) |
| (nothing) | each block's samples are placed by that block's own stamp | the resampler holds back some ms and empty outputs are not sent, so `at + len / 16 kHz` is not exactly the next `at`; anchored to the first block, small differences would add up over a call or count as gaps |

Rules the code keeps that the contract's text did not carry:

- `audio` advances in steps of 250 ms on the capture clock, whatever the blocks are like, so one long block and many short ones give the same phrases.
- 10 s is measured from the first speech; the cut is exactly there with no padding after it, and the next phrase starts at the cut with none before it (the final pass's rule: padding never crosses the previous chunk's end).
- The pause is measured in capture stamps: a hole under 600 ms counts as time without speech and stays inside one phrase (FR-007 sets the limit at the pause length).
- The 600 ms floor: speech before `speech_end + 600 ms` of the last phrase closed at its pause, or before the last cut, is that phrase's own and never opens a second one while it stays in the window.
- Padding is clamped at a break, a gap, the cut and the start of the window.
- An error of the energy threshold keeps the whole window as speech, as the final pass does. Not covered by a test: the concrete detector returns no error.
- Memory: the history holds the last 2 s, or while a phrase is open its audio, from `PAD_MS` before its first speech to at most 600 ms plus one step past its last speech. Not covered by a test.

The detection step: `STEP_MS` is 250 by R4's rule on T-303's measured time, 5.3 to 8.9 ms per 2 s window against the 50 ms budget (CI run 51763787232, `docs/tasks/T-303.reviews/4.md`), as the task record's analysis states it. The `Decided` row above stays T-303's and is filled in T004; this line does not fill it.

## Page (G11)

Task T-313 (spec 008 group G11), 2027-01-02. The what is the contract: `specs/008-call-live-subtitles/contracts/ipc.md` › Window `call-subtitles`, Commands and Page. The tests and the wrong implementations they catch are in `docs/tasks/T-313.md` › Tests. This section is the why behind the page's rules. No owner decision is recorded here (`analysis.decides_on` is empty); the one the page relies on is decisions #542: a newest phrase that does not fit loses its first rows and its end stays visible.

**Code:** `src/routes/call-subtitles/+page.svelte` (draws only) through `src/lib/callSubtitles/subtitlesApi.ts` (the page's only invoke / listen / window calls and the one TS declaration of the wire; the e2e mock re-exports the types) and `src/lib/callSubtitles/view.ts` (`newer`, `clampStyle`) · **Tests that pin it:** `src/lib/callSubtitles/{subtitlesApi,view}.test.ts`, `e2e/call-subtitles.spec.ts`, every case from `e2e/fixtures/call-subtitles-wire.json`, which `crates/voicen-core/tests/call_subtitles_wire.rs` compares both ways with the views `ViewState` produces (the `call_indicator_wire.rs` pattern) · Catalog ids: `subtitles.off`, `subtitles.off_hint` (new) and `speaker.me` / `speaker.other` (reused) in `i18n/{en,ru}.json`.

**Not built here.** Nothing opens the route: the window, its capability and the `APP_COMMANDS` entries are T-314's; `call_subtitles_dismiss`, `call_subtitles_hit_area`, the `warnings` display and `subtitles://tick` are T-321's. Until then the page is reached only by the e2e mock.

| Was (a first draft, or what the indicator page does) | Decided | Why |
|---|---|---|
| The `call_subtitles_state` reply is applied when it arrives, with a flag (`sawEvent`) that keeps it from replacing an earlier event | One rule for both roads: `newer(shown, next)` is true iff nothing is shown or `next.rev > shown.rev`; the reply and every `subtitles://view` event go through it, and an older view changes nothing and is never confirmed | the contract: an older `rev` is ignored. `rev` may jump (the shell skips views; `contracts/core-subtitles.md`) and never goes back within a `ViewState`, so "greater than" is the whole rule; an equal rev is the same view, not a new one (and `drawn` ends `shown_ms`, so each rev is confirmed once) |
| `call_subtitles_state` first, then the listener | The listener is registered, then `call_subtitles_state` is invoked | a webview that loads late must not miss the first view (the overlay's and the indicator's order) |
| A refused listen or a rejected reply shows an error text, or is retried | Both show nothing of their own and raise no page error. A refused listen stops the page (the reply is not taken: nothing could update what it shows); a rejected reply keeps the listener, so the shell's next view is shown | the shell sends the whole state on every change, so the next event repairs a missed reply; the page catches only its IPC calls, never its own exceptions, and no rejection text reaches the screen |
| A top-anchored column, entries shrunk to fit, or rows measured in script and whole entries dropped | A full-height column with `overflow: hidden` and `justify-content: flex-end`, entries `flex: none`, text `overflow-wrap: anywhere`; nothing is measured in script | the browser clips at the top only, so the oldest rows go first and the newest phrase's end stays visible (#542); shrinking entries cuts every line, a top anchor cuts the newest, and dropping whole entries (option B) needs a resize observer and a second pass before `drawn` |
| A mark row of its own under the newest line | A `failed` / `waiting` entry is a labelled mark (`!` / `…`) that flows inline after what precedes it, so the marks after the newest line share that line's last row | a row of its own pushes the newest phrase out at 96 px (in the e2e image's DejaVu at 18 px the fixture's 55-char phrase takes three rows); the mark keeps its place in the wire's order |
| `opacity` on the panel element | The opacity is the alpha of the panel's background colour, never on an element that holds text | the contract: the panel is painted at the chosen opacity, text at full opacity |
| `call_subtitles_drawn` on receipt of a view | In the `requestAnimationFrame` after the DOM update, once per shown rev, with the rev shown then; two views within one frame give one call with the newer rev; an ignored view is never confirmed | the contract: `drawn` ends `shown_ms`, so it must follow the frame that shows the lines; core confirms every line first shown at or before the rev, so the newer of two views in one frame is enough. To check in T-314: a hidden webview may not run animation frames, so the shell must not take `drawn` as "page ready" (the indicator's `on_page_load` pattern, `docs/decisions/overlay.md` › Call indicator) |
| The page's own texts in the settings language (`settings_get`, `settings://changed`), as the Calls page does | `setLanguage(view.lang)` in the same update as the view; the page reads no settings and no browser language | every text in the view is rendered in `lang` by core, and the labels beside it must match; the window is never activated, so nobody chooses a language there |
| A hand-edited `subtitle_window` out of range is drawn as is | `clampStyle`: a new object with `fontPx` and `opacity` kept to the product ranges of `data-model.md` (`subtitle_window`), `clickThrough` as is; the argument is not mutated | data-model.md says the consumer clamps and `ViewState` passes the style through; `opacity` is a percentage (80 is 80 %, not 0.8) |
| `data-tauri-drag-region` on the bar (the indicator) and the native border alone (the trial) | An explicit primary-button `pointerdown` on the top strip, outside the "off" button, calls `getCurrentWindow().startDragging()`; eight thin handles call `startResizeDragging(direction)` with the tauri api's own direction names (`North` to `West`) | the attribute is served by a script tauri injects, which the e2e mock does not have, so a test could only see the attribute, not the command; the trial proved the native border without the page's command, and T-314 / T-315 check that the native border and the handles do not conflict; `getCurrentWindow()` keeps the window label in one place (read 2027-01-02 from the api's `window.d.ts` by T-313's Investigation; both permissions are outside `core:window:default`, so T-314 grants them to this label) |
| The "off" control stays active under click-through | Under `style.clickThrough` the `<button>` is `disabled` and the tray hint `subtitles.off_hint` shows beside it; a forced click records nothing | the contract: with click-through on, clicks reach the window behind, so only the tray can turn subtitles off; a dead control without a hint reads as a bug |
| A sort by entry id in the page | Entries are drawn in the wire's order, top to bottom, each a `listitem` of `subtitles-lines`; the track is marked by its label text, never by colour alone | core sorts by (start, mic before system, seq) while ids follow the answer order, so the two disagree (the fixture's `ids_unsorted`: 3, 2, 1); the Calls page's D1 (`docs/decisions/calls-ui.md`) is the same rule |
| Hand-written views in the e2e mock | Every case is read from `e2e/fixtures/call-subtitles-wire.json` through `subtitlesWire(key)`, the rule of `docs/decisions/calls-ui.md` D7; the one derived value is the default reply, a spread of `seq_oldest` with `entries: []` (core's "nothing yet" view is not a fixture key) | a hand-written wire drifts from serde silently; the core test compares the fixture both ways |
