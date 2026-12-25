# Call subtitles (spec 008, call mode 1b)

**Code:** `src-tauri/src/call_subtitles_trial.rs` (temporary, removed in T004), `src-tauri/src/overlay_class.rs` (`SUBTITLES_TRIAL`, `set_click_through`), `src/routes/call-subtitles-trial/+page.svelte` (temporary) · **Tests that pin it:** `src-tauri/tests/call_subtitles_trial.rs`, `crates/voicen-core/tests/launch_args_subtitles_trial.rs`

Tasks: T-303 (the G01 trial). Why: `specs/008-call-live-subtitles/research.md` R4, R11, R12; decisions #462, #509-#511.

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
