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
PhraseCutter::new(track, spans: Box<dyn SpeechSpans>, fallback: EnergyDetector)
  .audio(at, samples) -> CutOutput        // { phrases: Vec<Phrase>, fell_back: bool }
  .break_at(at)       -> Option<Phrase>
```

No threads and no clock of its own. The worker measures 600 ms with no block on its own clock and then calls `break_at` with the end of the last block. The worker also assigns `seq`, which is one count for both tracks. `fell_back` is `true` once per track. Constants: `PHRASE_PAUSE_MS = 600`, `PHRASE_MAX_MS = 10_000`, `STEP_MS = 250`, `WINDOW_MS = 2_000`, `PAD_MS` from `final_pass`.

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

`CallEngine { Api, LocalServer }` is defined in `voicen_core::settings` (T-304; the settings layer is below `call`) and only used here.

```rust
pub enum CallRole { Subtitles, Final }
fn call_engine_usable(&Settings, &dyn CredentialStore, CallRole) -> Result<(), FailReason>;
fn call_engine_for(&Settings, &dyn CredentialStore, CallRole) -> Result<OpenAiCompatibleEngine, FailReason>;
fn hosts_to_announce(&Settings, &[CallRole]) -> Vec<ProviderHost>;
```

The concrete type is returned because it implements both `Engine` (phrases) and `TimedTranscriber` (the final pass) and serves both choices.

The order for a new host is: notice raised, host remembered, audio sent. A failure to save the host doesn't stop the send; the notice is then shown again next time.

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
