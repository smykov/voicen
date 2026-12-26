# Research: Call Mode 1b — Live Subtitles

Decisions behind [plan.md](plan.md). Each states what was chosen, why, and what was rejected. **Confirm** marks a behaviour that the Linux host can't show; it is the first acceptance item of the task that depends on it.

## R1. Where the live path runs

- **Decision**: one core worker, `LiveSubtitles`, on its own thread. The call writer thread only forwards audio to it over a bounded channel with `try_send`. The worker cuts phrases; each run's own sender threads send them, two per track.
- **Rationale**: the writer thread also writes the recording. FR-012 forbids subtitles from slowing it, so it never waits for detection, a request or the window. A full channel is a break in that track (R3), never back-pressure.
- **Alternatives**: cutting in the writer thread (a slow detector would delay the recording); an async runtime (the core call code is threads and channels, and nothing here needs more than four requests at once).

## R2. What the writer passes on

- **Decision**: `SubtitleConsumer` changes from `audio(track, samples)` to `event(SubtitleEvent)`: `Started`, `Audio { track, at, samples }`, `Break { track, at }`, `Stopped`. `at` is the block's existing `CaptureStamp`.
- **Rationale**: ordering lines on one clock (FR-013), measuring from the end of speech (FR-025) and not joining audio across a gap (FR-007) all need times and losses. The writer already has both; 1a drops them.
- **Alternatives**: stamping on arrival in the worker (wrong by the channel delay, and blind to gaps).

## R3. Gaps

- **Decision**: a phrase closes on `Break` (track lost, blocks dropped, channel full), on a jump of ≥ 600 ms between the end of one block and the start of the next, and when 600 ms of wall time pass with no block. Audio after the gap starts a new phrase.
- **Rationale**: Windows loopback delivers nothing while nothing plays, so "no audio" is the usual form of silence on the system track. Without the wall-time rule the last phrase before the other party stops would wait forever.
- **Confirm**: how real call apps behave. The spec records it as not verified; the rule is safe either way.

## R4. Cutting phrases

- **Decision**: a pure `PhraseCutter` per track over the existing `SpeechSpans` port. Every 250 ms of new audio it runs detection over the last 2 s only and extends the open phrase. It closes a phrase after 600 ms without speech, or at 10 s of length. It keeps 200 ms of audio on both sides (`PAD_MS` of the final pass). With no open phrase it keeps only the last 2 s.
- **Rationale**: `SpeechSpans` takes a whole buffer. Detecting over a phrase that grows to 10 s on every step would cost up to 40 times real time per track; a fixed 2 s window costs 8 times, whatever the phrase length. The final pass's planner needs the whole file and can't be reused, but its padding rule can.
- **Confirm**: detection time per step on the Windows runner. Budget: ≤ 50 ms per step per track. Above it, the step grows to 500 ms, which costs 250 ms of the 4 s.
- **Alternatives**: a streaming Silero API (whisper.cpp's port exposes the buffer call we have); an energy pre-gate before Silero (kept in reserve if the budget is missed).

## R5. The speech detector

- **Decision**: the live worker opens its own `SileroDetector`. If loading or a call fails, that track switches to `EnergyDetector` spans until Subtitles is turned off, with one log line per track.
- **Rationale**: clones share one context behind a `Mutex`. A final pass of an earlier call can hold it over a long window while subtitles need an answer every 250 ms. The model is small, so a second load is cheap.
- **Alternatives**: the shared clone (contention with the final pass and dictation).
- **Accepted risk**: a crash inside the detector's native code closes the app; the fallback covers errors it returns, not crashes. The owner accepted this for 1b (decisions #468).

## R6. Queue and requests

- **Decision**: per track, up to 2 requests in flight with the API engine, 1 with a local server, and at most 3 phrases waiting. A fourth waiting phrase drops the oldest, which becomes a "skipped" failure.
- **Rationale**: the pause takes 0.6 s of the 4 s and an answer up to 3 s. With one request at a time, short phrases every 2 s would queue and be skipped on a healthy network. The view is sorted by phrase start, so answers may arrive out of order. A local server usually handles one request at a time. A phrase already sent isn't "waiting" in the sense of FR-010.
- **Confirm**: real answer times on 1–10 s clips; nobody has measured them. G08 measures them before the numbers are fixed. HTTP connections are reused between phrases.
- **Consequence**: with the network off, a track is blocked for one engine time limit (30 s API, `timeouts.local_server` for a local server), which is what SC-003 allows.
- **Alternatives**: one in flight per track (skips phrases in fast talk); no limit (more cost after an outage).

## R7. Choosing the engine per phrase

- **Decision**: at each send the worker takes a settings snapshot and builds the engine for the chosen call engine through `call::engines::call_engine_for(settings, creds, role)`, which takes the `CallEngine` directly (T-307; as first written here, "the existing `engine_for` with a clone whose `engine` is the chosen call engine and with no built-in engine", it cannot serve: `engine_for` follows `settings.engine` and returns a `Box<dyn Engine>`, and the final pass needs the concrete type; the shared constructor is `engine::http_engine_for`). The request carries `speech_language`. The returned language is dropped.
- **Rationale**: this gives FR-020 with no extra state: a change reaches every phrase not yet sent, and a request in flight finishes. Credentials are read once per build, as in dictation.
- **Usability check** (`call_engine_usable`): the engine's address is set, the API engine has a model name and a key (a local server needs neither, decisions #540), and for subtitles the model name doesn't contain "diarize" (any case). The same function answers the toggle (FR-003) and each send (FR-020).
- **Final pass**: `run_api_pass` takes the engine from `calls.final_engine` instead of always `api`; `EngineRef` in the result names the engine used. While Subtitles is on and uses the same local server, the pass sends no new chunk and resumes by itself afterwards (the owner, 2026-12-23): a local server usually works on one request at a time, and live phrases are the urgent ones. Built by T-308: one snapshot per pass fixes the engine; the pause is one gate before each chunk leaves its queue, polled every 200 ms; the shell's port is a stub until T-312 (`docs/decisions/call-final-pass.md` › the send gate).

## R8. Host notices

- **Decision**: one core rule, `hosts_to_announce(settings, roles)`, covers both roles and replaces `new_provider_host`. It returns cloud hosts not in `warned_hosts`; a host on this computer is never announced, a LAN address is. It is asked at the start of a toggle and again before each phrase or pass goes to a host. The notice is raised, then the host is remembered, then the audio is sent. Built for the final pass by T-308 (once per pass, at its first send, through the one step `announce_host`; the start of a call keeps the reverse order, OQ-93); the phrases' send time is T-319.
- **Rationale**: FR-021 needs the notice before the first audio reaches a new host, including after a change during a session. Checking at the send is the only place that can't be bypassed.
- **Once per host, not per engine**: decisions #465, which amends FR-67.

## R9. What the window shows

- **Decision**: a pure core `Board` holds lines and marks and produces the entries on each change; `ViewState` owns the whole `SubtitleView` and its `rev`. The page only draws it. Late answers become lines in the order of filling, and the view is sorted by phrase start.
- **Rationale**: FR-013 and FR-011 are the hardest rules of this feature. In core they are tested exhaustively on Linux; in the page they would need a browser for each case.
- **Alternatives**: sending single events to the page (the page would own the rules and could drift after a reload).

## R10. Session state without a recording

- **Decision**: `Inner` gains `subtitles: Option<SubtitlesRun>` with its own start time, warnings and device state. The limit, levels and warnings read from the recording when there is one, otherwise from `SubtitlesRun`. Turning Record on or off moves undismissed non-storage warnings between them.
- **Rationale**: in 1a the 4 h limit, the levels and the warnings exist only inside `Call`, which exists only while recording.
- **4 h**: `SubtitlesRun.limit_from` is set when Subtitles-only listening begins, and again when Record goes off while Subtitles stays on. `next_deadline()` covers it.

## R11. The window

- **Decision**: a Tauri window `call-subtitles`, built like `call-indicator`: hidden at build, no focus, always on top, no taskbar button, destroyed when idle. It is resizable and has a transparent background, and the page paints the panel at the chosen opacity.
- **Rationale**: ADR-007 asks for a Tauri overlay, and the indicator already proves the style, the mailbox and the placement code in CI.
- **Checked in the documentation**: `focusable(false)` and `set_ignore_cursor_events` exist; the latter covers the whole window. `startResizeDragging` needs its own permission. `setBackgroundColor` ignores alpha on Windows, so opacity can't come from it.
- **Confirm (trial, first task)**:
  1. resizing by dragging an edge never activates the window;
  2. a transparent webview paints without a white flash and stays above a full-screen window;
  3. the dismiss control takes clicks with click-through on (R12).
- **Fallbacks**: resizing → size in settings, drag only (#462). Transparency → an opaque page and a layered window with one alpha value, which also fades the text.
- **Alternatives**: a native window (text layout, wrapping, fonts and localisation would be written by hand).

## R12. Dismissing a warning with click-through on

- **Decision to try first**: while click-through is on **and** a warning is shown, the shell compares the cursor with the dismiss control's rectangle every 50 ms and turns click-through off only while the cursor is inside it. The page reports the rectangle. There is no timer otherwise.
- **Fallback** (#462): click-through pauses while a warning is shown.
- **Alternatives**: a second small window for warnings (a second placement, z-order and smoke-census entry for one button); a global mouse hook (affects all input on the machine).

## R13. Settings

- **Decision**: `CallSettings` gains `subtitle_engine`, `final_engine` and `subtitle_window`; `Toggles` gains `subtitles`. All are optional on read. A missing `last_combination.subtitles` reads as `false`; only a file created by a new install has both on.
- **Rationale**: #457. The serde default for a missing field and the value for a new install differ, so they are two separate functions with a test each.
- **Written by the app** (`last_combination`, `subtitle_window.placement`, `click_through` from the tray): through narrow writers under `save_lock`, and kept by `keep_server_owned`, so a settings save can't undo them.

## R14. Saved call and log

- **Decision**: `meta.json` `mode.subtitles` is the state of the toggle now, rewritten on each change while recording. `call_started` prints the real value. New lines: `subtitles_started`, `subtitles_stopped`, `subtitles_refused`, `subtitle_phrase`, `subtitle_vad_fallback`.
- **Rationale**: #254. The schema doesn't change: 1a already writes the field, always `false`.

## R15. Comparing word error rates

- **Decision**: a `subtitles` mode in the existing `wer` example: a recorded WAV goes through `PhraseCutter` and the chosen engine, and the text is scored in memory next to the final's. It prints ids and numbers only.
- **Rationale**: FR-027 without any product feature that stores subtitle text.

## R16. New dependencies

None. `Win32_UI_WindowsAndMessaging` (cursor position) is already enabled in `src-tauri`.
