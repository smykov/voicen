# Contract: Core

Module `crates/voicen-core/src/call/subtitles/`. Signatures show the shape; the tasks fix the details.

## Feed: writer thread → worker

```rust
pub enum SubtitleEvent<'a> {
    Started,
    Audio { track: Track, at: CaptureStamp, samples: &'a [f32] }, // 16 kHz mono
    Break { track: Track, at: CaptureStamp },                     // lost or dropped
    Stopped,
}
pub trait SubtitleConsumer: Send + Sync {
    /// Called on the writer thread. Must return at once: no lock held elsewhere, no I/O.
    fn event(&self, event: SubtitleEvent<'_>);
}
```

- `Started` precedes any `Audio`; nothing follows `Stopped` until the next `Started`.
- `Started` and `Stopped` don't travel through the bounded audio channel, so a full channel can't lose them. `Stopped` carries no cause; the session logs it.
- A full channel drops the block and delivers `Break` for that track before its next `Audio`.
- `Break.at` is the end of the last block delivered for that track (`TrackEvent::Dropped` has no time of its own).
- At every `Lost`, `Dropped`, refused block and gap the writer resets that track's `SubtitleFeed`: its resampler holds samples that must not come out after the break.
- A recording's bytes are the same with Subtitles on, off, or toggled during the call.

## Phrase cutter

```rust
PhraseCutter::new(track, spans: Option<Arc<dyn SpeechSpans>>, fallback: EnergyDetector) // None: no detector loaded (FR-008)
  .audio(at, samples: &[f32]) -> CutOutput   // { phrases: Vec<Phrase>, fell_back: bool }
  .break_at(at) -> CutOutput
Phrase { track: Track, start: CaptureStamp, speech_end: CaptureStamp, audio: AudioBuffer } // no seq: the worker assigns it
```

No threads and no clock of its own: every time is a `CaptureStamp`, and each block's samples are placed by that block's own stamp (a few ms of jitter neither split a phrase nor add up; a hole under 600 ms is time without speech on the clock).

- `audio` runs one detection per 250 ms of the capture clock, whatever the blocks are like, each over the last 2 s at most. A phrase opens at the first detected speech and ends at the first step at or past 600 ms without speech, exactly 10 s after its first speech (no padding across the cut), at a break (`break_at`) and at a stamp jump of 600 ms or more away from the last block's end, which `audio` treats as a break itself.
- `break_at` analyses the unanalysed tail (under one step) and then closes what is open: that detection can be the first to fall back and one break can close two phrases, so it returns `CutOutput`. A break with nothing open and nothing unanalysed closes nothing; nothing of one side survives into the next. The worker measures 600 ms with no block on its own clock and then calls it with the end of the last block.
- `Phrase.audio` is the speech and up to `PAD_MS` on each side, clamped at a break, a gap, the cut and the start of the window. Speech before `speech_end + 600 ms` of the last phrase closed at its pause, or before the last cut, never opens a second phrase while it stays in the window. The worker also assigns `seq`, which is one count for both tracks; `Phrase` has none.
- Every detection goes through one path: with no detector or after the detector's first error, the energy threshold answers for the rest of the cutter's life, and the call that first used it reports `fell_back` (once per cutter). An error of the energy threshold keeps the whole window as speech, as the final pass does.
- Constants: `PHRASE_PAUSE_MS = 600`, `PHRASE_MAX_MS = 10_000`, `STEP_MS = 250`, `WINDOW_MS = 2_000`, `PAD_MS` from `final_pass`.

Why the shape differs from the first draft of this contract: `docs/decisions/call-subtitles.md` › Phrase cutter (G04).

## Display port

```rust
pub trait SubtitleDisplay: Send + Sync {
    fn open(&self, view: SubtitleView);
    fn update(&self, view: SubtitleView);
    fn levels(&self, tick: IndicatorTick);   // Subtitles only, ≤ 10 per second
    fn close(&self);
}
```

Same rule as `CallIndicator`: called under a lock, so it must not block or call back.

**One owner of the view.** `Board` returns entries only. `ViewState`, behind its own mutex, holds the entries, `recording`, warnings, language, style and `rev`, and is the only caller of `SubtitleDisplay`. `rev` therefore grows in the order of the calls. Lock order: session, then view. The worker and the senders take only the view lock.

`CallSession::subtitles_drawn(rev)` receives `call_subtitles_drawn`. It confirms every line first shown at or before `rev`, because the shell may skip views in between. `CallSession::tick` writes the `unconfirmed` lines after 1 s. All these times come from the session's monotonic clock.

## Lifetime

- Each run of Subtitles has a generation number. An answer or a view change of another generation is `Discarded`.
- Each run has its own senders. They are told to stop and are never joined: one can sit in a request for its whole time limit.
- The worker is never joined under the session lock, and it never takes the session lock. A notice it raises goes through `ViewState`.
- Turning Subtitles off, exit and Windows shutdown never wait for a request. Turning Subtitles on again sends its first phrase at once and starts with an empty window.

## Session

- `toggle_subtitles(on, source)` gains `RefusedPart::Engine` with reason `EngineNotSetUp`. It is checked before any track is opened.
- `toggle_combination(source)`, used by the hotkey: with everything off it turns on `last_combination`; with anything on it turns everything off. If the engine refuses Subtitles, Record still starts and the refusal is a notice.
- The settings open on an engine refusal only when Subtitles was requested alone and Record is off.
- `toggle_combination` returns one `Toggled` per toggle, so "Record started, Subtitles refused" can be told.
- `dismiss_warning(id)`, `next_deadline()` and the 4 h limit work with only Subtitles on.

What each stop ends:

| Reason | Ends |
|---|---|
| 4 h limit, sleep, exit, Windows shutdown, tray "Stop", hotkey off | both; the recording first, so its `meta.json` keeps `subtitles: true` |
| "Stop" in the recording indicator, Record off, low disk, storage error | Record only |
| "Off" in the subtitle window, Subtitles off in the tray | Subtitles only |

A stop of Subtitles alone has its own notice texts: the 1a texts say "Recording stopped".

## Engines

`CallEngine { Api, LocalServer }` is defined in `voicen_core::settings` (T-304; the settings layer is below `call`) and only used here (T-307: also the parameter of `engine::http_engine_for`, the constructor both HTTP arms of `engine_for` and `call::engines::call_engine_for` build through).

```rust
pub enum CallRole { Subtitles, Final }
fn call_engine_usable(&Settings, &dyn CredentialStore, CallRole) -> Result<(), FailReason>;
fn call_engine_for(&Settings, &dyn CredentialStore, CallRole) -> Result<OpenAiCompatibleEngine, FailReason>;
fn hosts_to_announce(&Settings, &[CallRole]) -> Vec<ProviderHost>;
pub(crate) fn announce_host(port: &dyn CallSettingsPort, host: &ProviderHost, show: impl FnOnce(&ProviderHost));
pub(crate) fn is_local_server(engine: &OpenAiCompatibleEngine) -> bool;
```

The concrete type is returned because it implements both `Engine` (phrases) and `TimedTranscriber` (the final pass) and serves both choices.

Built (T-307, `voicen_core::call::engines`, in `crates/voicen-core/src/call/engines.rs`; the rules and their tests: `docs/decisions/call-session.md` I14): the first three functions as above, each over the role's own stored `CallEngine`, building through `engine::http_engine_for` rather than `engine_for` (R7). The host rule is built for the start of a call, the Final role only (`CallSession::begin_call`, I5), and since T-308 for the final pass too: `run_api_pass` builds the pass's engine through `call_engine_for(.., CallRole::Final)` once per pass and `EngineRef` names it (`"<kind>:<model>"`); before each chunk the pass's send gate asks the pause port (only for a pass on a local server: `is_local_server(&engine)`, which answers from the built engine's `kind()`, the engine `call_engine_for` built, never from the role's settings field; with the engine's own base URL; `PausePort::subtitles_use`; the shell's port answers no until T-312, G10) and once per pass goes through `announce_host`, the one check-notice-remember step under its own lock, shared with `begin_call` (I5). It is not built yet for the send time of the Subtitles role (T-319).

The order for a new host is: notice raised, host remembered, audio sent. The final pass keeps it (T-308, pinned by `tests/final_pass_gate.rs::the_first_send_comes_after_the_notice_and_the_remember`). A failure to save the host doesn't stop the send; the notice is then shown again next time. (The start of a call, built in 1a and kept by T-307 and T-308, does the reverse: host remembered, then notice raised, both before any audio. Which order stands is OQ-93, `docs/open-questions.md`.)

## Log lines

| Line | Fields |
|---|---|
| `call_started` | `subtitles` is now `0` or `1` |
| `subtitles_started` | `source`, `record` |
| `subtitles_stopped` | `cause`: `user`, `max_length`, `sleep`, `exit`, `internal` |
| `subtitles_refused` | `part` (`system`, `mic`, `engine`), `reason` |
| `subtitle_phrase` | `track`, and either `shown_ms` with `request_ms` or `result` (failure reason, `skipped`, `empty`, `discarded`) |
| `subtitle_vad_fallback` | `track`; once per track and session |

`shown_ms` runs from `speech_end` to the page confirming that the line is drawn (see [ipc.md](ipc.md)). If no confirmation comes within 1 s, the time of `update` is logged with `unconfirmed=1`. The device lines of 1a are also written with only Subtitles on. No line holds text, language, a host, a key or a device name.
