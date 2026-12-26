# Call subtitles (spec 008, call mode 1b)

**Code:** `src-tauri/src/call_subtitles_trial.rs` (temporary, removed in T004), `src-tauri/src/overlay_class.rs` (`SUBTITLES_TRIAL`, `set_click_through`), `src/routes/call-subtitles-trial/+page.svelte` (temporary); `crates/voicen-core/src/call/subtitles/cutter.rs` (`PhraseCutter`, T-306) · **Tests that pin it:** `src-tauri/tests/call_subtitles_trial.rs`, `crates/voicen-core/tests/launch_args_subtitles_trial.rs`, the in-module tests of `cutter.rs` (`call::subtitles::cutter::tests`)

Tasks: T-303 (the G01 trial), T-306 (the phrase cutter, G04). Why: `specs/008-call-live-subtitles/research.md` R3, R4, R11, R12; decisions #462, #509-#511.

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
