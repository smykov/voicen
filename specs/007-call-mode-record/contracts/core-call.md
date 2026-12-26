# Contract: Core call ports, file formats and log lines

The core API (`crates/voicen-core`) that the shell and the tests build on. Every name here is planned and becomes a contract when its task ships. Signatures are indicative: field and type names are binding, exact generics are not. The module split follows ADR-011 as amended in [plan.md](../plan.md) (OQ-48).

## Modules

| Module | Owns | Linux-tested with |
|---|---|---|
| `call::session` | `CallSession`: toggles, single session, start checks, stop reasons, tray state input | fake track sources, fake store, fake clock |
| `call::capture` | `TrackSink`, `TrackSource` ports; `Timeline` (drift, re-anchor, silence fill); levels; activity / FR-013 rule; `WavTrackSource` | WAV files, scripted drift and gaps |
| `call::codec` | `TrackEncoder` / `TrackDecoder` traits; `OpusOgg` implementation (`opus` + `ogg`) | real libopus in the core image |
| `call::storage` | `CallStore`: roots, folder creation, `meta.json`, track writers, recovery, listing (incl. `damaged`), rename, delete, disk thresholds | temp dirs, fault-injecting writer, `FakeDisk` (the existing `DiskSpace` fake) |
| `call::final_pass` | queue, chunker, `SpeechSpans` use, timed/time-less mode, per-track results, cancel | scripted spans, wiremock server |
| `call::transcript` | merge, schema 1 types + `validate`, Markdown render, export, speaker/title rename (pure functions) | fixtures |
| `call::events` | the call value types (`Track`, `CallId`, `EndpointId`, `CallState`, `StopReason`, `FailReason`, the closed log field enums), `CallNotice`, `CallWarning`; the `LogEvent` variants are in `diag::event`, the line bodies in `diag::format` (T-118) | `diag_format`, `call_events` tests |
| `settings` (extended) | `calls` section, `FieldId`s, `SettingsTab::Calls`, `LaunchArgs`, `SecondLaunchAction::StartCallRecord` (built so far: [004 core-traits.md › Built surface (T-120)](../../004-settings-and-first-run/contracts/core-traits.md)) | existing settings tests |
| `tray` (extended) | `TrayState::CallRecording`, precedence function, menu table rows | existing tray tests |
| `vad` (extended) | `SpeechSpans` port; energy-span implementation | scripted buffers |
| `engine` (extended) | `transcribe_timed`, `ResponseShape`, `Timed`, `LangCode` table | wiremock |
| `wer` | WER scoring and normalization (used by the example only) | fixtures |

## Track ports

```text
trait TrackSink: Send + Sync {
    fn block(&self, track: Track, interleaved: &[f32], rate: u32, channels: u16, at: CaptureStamp);
    fn lost(&self, track: Track, cause: LossCause, at: CaptureStamp);
}
trait TrackSource {                                   // shell: CpalTrackSource; tests: WavTrackSource
    fn open(&self, track: Track, device: TrackDevice, sink: Arc<dyn TrackSink>)
        -> Result<(Box<dyn CaptureHandle>, EndpointId), OpenError>;   // OpenError: no_device / access_denied / busy / other
    fn now(&self) -> CaptureStamp;                    // QPC on Windows
}
enum TrackDevice { Selected(DeviceId), DefaultInput, DefaultOutputLoopback }
struct CaptureStamp(u64);                             // ns on the QPC timeline
enum DeviceEvent { DefaultOutputChanged, DefaultInputChanged, DeviceRemoved(DeviceId) }
trait DeviceEvents: Send { fn next(&self) -> Option<DeviceEvent>; }   // non-blocking; fed by the shell's IMMNotificationClient
trait DeviceEventsFactory: Send + Sync { fn open(&self) -> Box<dyn DeviceEvents>; }   // called on the call's device thread
trait CommunicationsCheck: Send + Sync { fn differs(&self) -> Result<bool, i32>; }   // Err: the HRESULT; only Ok(true) is a difference
// no call-side disk-space port: the call side reuses `local_models::download::DiskSpace`
// (`fn available_bytes(&self, dir: &Path) -> io::Result<u64>`, T-016); the OS code is
// `io::Error::raw_os_error()`, as in `CallStorageFailed { os }` (no `OsCause` type).
```

Dictation's `FrameSink` / `AudioSource` stay unchanged (FR-009).

Built (T-124, `call/capture.rs`, `call/wav_source.rs`; the invariants are in the module docs and the task's analysis): the names above are as built, plus `OpenError` → `RefusedReason` (`From`), `LossCause { Invalidated, NotAvailable, Other }`, `ChannelSink::new(capacity)` (bounded, `try_send`, drop counter; the consumer side is one `TrackReceiver` per track yielding `TrackEvent::{Block, Lost, Dropped}`), and `Timeline::{new(track, call_start), push, lost, dropped(blocks, ms), advance_to, flush}` (`flush`, T-126: the resampler's tail at the end of a recording) returning `Step { pcm, reports, levels }` with `Report::{Gap, Dropped}` (`Dropped` carries no position; the session reads `Timeline::written()` first, T-126). `WavTrackSource` (`test-fakes` only) has no thread: the test calls `pump(until)`.

Built (T-125, `call/storage.rs`; invariants in `docs/decisions/call-storage.md`): `CallStore::new(roots: Arc<dyn CallRoots>, clock: Arc<dyn MonotonicClock>)`; `create(&CallSettings, &NewCall) -> Result<ActiveCallFiles, CreateError>` and `create_with(.., open)` (the opener of a track file, for a fault-injecting writer); `list(&CallSettings) -> CallList { entries: Vec<CallEntry>, unavailable: Vec<PathBuf> }`. `NewCall { started: SystemTime, seconds_east, mic, system, lang, app_version }`. `CreateError::{Root(UnwritableReason), Storage(StorageKind)}`; `ActiveCallFiles { mic, system: OpusOgg<W> }` with `dir()`, `meta()` and `write_meta(&CallMeta)`. `CallMeta` (and `Failure`, `Mode`, `TrackMeta`, `DeviceChange`, `Engines`, `Results`, `TrackResult`) is `meta.json` schema 1 with `deny_unknown_fields`; `DeviceChange.cause` is `DeviceCause` and `pass_mode` is `Option<PassMode>` (call/events.rs, serde names = the `call_device cause=` / `final_finished mode=` log literals), so a value outside those sets lists as damaged. `TrackResult` was only `Pending` here; since T-138 it also has `Done` and `Failed` (see "Built (T-138)" below), and a `meta.json` carrying a result outside those three lists as damaged. `ListState` = `Recording | Queued | Transcribing | Ready | Failed(FailReason) | Recovered | Damaged`. Also `pub fn write_meta(dir, &CallMeta)`, `pub(crate) fn write_atomic(dir, name, bytes)` (T-138 reuses it; T-141's `export_to` reuses only its tail, `storage::fill_and_rename`) and `pub fn storage_kind(StorageOp) -> StorageKind`. Not built yet: rename, delete (later tasks); recovery and the disk thresholds are built in T-144 below.

Built (T-126, `call/session.rs`, `call/indicator.rs`; invariants in `docs/decisions/call-session.md`): `CallSession::new(CallDeps)` and `toggle_record(on, CallSource) -> Toggled { Started, AlreadyOn, Refused { part, reason }, Stopped, AlreadyOff }`, `toggle_subtitles(on, CallSource) -> Toggled` and `is_subtitles` (FR-019; 1a's UI never calls it), `stop(StopReason)`, `is_recording`, `tick` / `next_deadline` (the 10 s reminder, driven by the shell's timer). Ports owned by the session: `CallIndicator` (`set_state`, `set_tick`, `set_call_recording`; inside the lock), `CallShell` (`notice`, `open_calls_tab`, `call_ready(dir)`; after the lock; T-139: `call_ready` runs after the stop's notice, at most once per stop, only when `finish` wrote `meta.json` ready-to-transcribe, so nothing for a `storage_error` or failed-meta stop, which recovery picks up later), `CallSettingsPort` (`snapshot`, `remember_warned_host`, implemented for `SettingsService`) and `SubtitleConsumer` (`audio(track, &[f32])`: 16 kHz mono blocks in capture order, on the writer thread, only while subtitles is on). The two captures are open while `record || subtitles`; the first toggle opens them, the other reuses them. Subtitles on never reaches `CallStore`, the probe, the Calls tab, the indicator or the log; record off with subtitles on finishes the call folder and keeps the captures; the captures close when both are off. `call_started` keeps `subtitles=0` and `meta.json` `mode.subtitles` stays `false` in 1a, also for a record start while subtitles run (the 1b task decides the value). Start order system, mic, root; every `part=root` refusal opens the Calls tab (#243 D1); a create failure after the probe is `call_storage_failed kind=<kind>` then `call_refused part=root reason=other` (D2), as is a writer thread that cannot be spawned (without the first line). One writer thread per capture lifetime drains both tracks; while record is on it places each through a `Timeline` into the encoders (flushed at record off) and publishes `IndicatorTick` (at most 10 per second; `mic_silent` / `system_silent` stay `false` until the FR-013 task, T-149 below). Each `Report::Dropped` gives one `call_track_dropped` line and one `meta.json` `drops[]` entry (#244); `Report::Gap` gives neither. `CallWarning::ProviderNotice { host }` (typed `ProviderHost`, serialized as its text) and `SettingsService::remember_warned_host` (`docs/decisions/settings.md`). Wire fixture `e2e/fixtures/call-indicator-wire.json`.

Built (T-149, `call/capture.rs`, `call/session.rs`, `call/indicator.rs`; invariants I8-I11 in `docs/decisions/call-session.md`): the ports above as written; `CallDeps` gains `devices: Arc<dyn DeviceEventsFactory>` and `comms: Arc<dyn CommunicationsCheck>`. One device thread per capture lifetime (spawned with the writer, stopped and joined first when the captures close; the join runs under the session lock, so a stop during an in-flight open waits for it, at most `OPEN_BUDGET` 3 s, `docs/decisions/call-session.md` I8 residual) owns both `CaptureHandle`s after start and is the only code that stops or opens one: a `TrackSink::lost` of a track or a `DeviceEvent` (`DefaultOutputChanged` -> system; `DefaultInputChanged` -> mic only when the mic follows the default; `DeviceRemoved(id)` -> the track on that device) stops the old handle, then opens the new one at once (system `DefaultOutputLoopback`, mic `DefaultInput`); not opened 2 s after the trigger (monotonic clock) -> `call_device to=none` (cause `track_lost`, or `no_device` when the last open said `NoDevice`), `call_track_silent rule=lost`, `CallWarning::TrackLost { track }`, then one attempt per 2 s until it opens (cause `reopened`) or the captures close; a trigger while a reopen is pending is absorbed. The writer advances a lost or stalled track to the other track's latest block (both to `TrackSource::now` when neither delivers), measures each change's gap (from the `Lost` to the new stream's first block) into one `call_device` line and one `device_changes` entry written at once (a loss that finds the channel's loss slot occupied is counted in `TrackEvent::Lost { cause, at, merged }`, the oldest loss's cause and `at`, and still gives its own line and entry: `merged + 1` per `Lost`, earlier ones `gap_ms` 0; T-278, `docs/decisions/call-session.md` I7 / I9), and runs FR-013 per second of placed audio (`cant_hear_other_party` / `cant_hear_you`, `call_track_silent rule=cant_hear`, `IndicatorTick.*_silent` true from the warning until the next speech second). `Timeline::position_ms(at)` (a stamp's ms on the call axis). `begin_call` asks `CommunicationsCheck::differs` once per record start (`comms_differs=1` and `CallWarning::CommunicationsDeviceDiffers` only for `Ok(true)`). `WarningList` (`raise` -> `Option<id>`, no duplicate while listed; `dismiss(id)`; `items(lang)`) is the call's one list, and `CallSession::dismiss_warning(id) -> bool` removes an entry and republishes the state under the lock (false for an unknown id or when no call records); a dismissed kind re-arms on its next trigger. With subtitles only, reopens happen and nothing is logged, stored or shown; the writer keeps each track's device state meanwhile, so a record start over a track that is down gets its timeline lost with a gap open from position 0 (a track already declared silent is declared once for the new call after `call_started`), and its later reopen records the whole silence of the call from position 0 (T-222, decisions #344; `docs/decisions/call-session.md` I9).

Built (T-141, `call/storage.rs`, `call/transcript.rs`; wire details in `ipc.md` › Built T-141): `resolve_call`, `CallStore::get(calls, root, id, lang) -> Result<CallDetail, CallError>`, `CallStore::export_bytes(calls, root, id, Format) -> Result<Vec<u8>, CallError>` (copy and export; `transcript::export_markdown` is `render_markdown` with the `meta.json` title and names, `export_json` is `to_json` of the same transcript with them), `export_to(target, bytes)`. `write_atomic` and `export_to` differ only in how the tmp is opened; the tmp+sync+rename tail is core's one `voicen_core::files::fill_and_rename` (T-251; `docs/decisions/call-storage.md`).

Built (T-144, `call/storage.rs`, `call/session.rs`, `call/codec.rs`; invariants in `docs/decisions/call-storage.md` (recovery) and `docs/decisions/call-session.md` I12): `CallStore::recover(&CallSettings, &Log) -> Recovery { recovered, queue }` and `CallStore::release(&Path)` (the store keeps a set of active folders; `create_with` adds). Ownership is per `CallStore` instance: the session (`CallDeps.store`), the Calls IPC (`list`, `get`) and the start-up `recover` share one `Arc<CallStore>`; the T-139/T-145 wiring builds no second store (`docs/decisions/call-storage.md`). `CallDeps` gains `disk: Arc<dyn DiskSpace>` and its `open_track` returns `TrackFile = Box<dyn SyncWrite + Send>` (`TrackOpener` is the boxed opener; `impl SyncWrite for Box<W: ?Sized>`). `CallSession::tick` stops a call on a storage failure, 4 h (`MaxLength`) or low disk (< 1 GB one warning, < 200 MB `call_storage_failed kind=low_disk` then `LowDisk`); any stop of a call whose track write failed (`stop`, `toggle_record(false, _)`, a `tick` stop) is a `StorageError` stop (meta.json left `recording`, `call_stopped reason=storage_error`, notice `Stopped{StorageError}`); `stop` still returns `true` when a call was recording; `next_deadline` is now after a failure, else the minimum of the reminder, the next disk poll and the 4 h limit, never more than 10 s ahead while recording.

Built (T-127, shell `src-tauri/src/win/track_capture.rs`; why: `docs/decisions/windows-shell.md`): `CpalTrackSource: TrackSource` (QPC `now()` on cpal's 100 ns grid, stamps from cpal's capture instant, cpal errors mapped onto `LossCause`, once per stream); disk space is the existing `local_models::WinDiskSpace`. No caller until the shell's call wiring (T029).

Built (T-150, shell `src-tauri/src/win/audio_notify.rs`; why: `docs/decisions/windows-shell.md`): `NotifyFactory: DeviceEventsFactory` (an `IMMNotificationClient` that only posts `DeviceEvent`s; registered and unregistered on the device thread; a failed registration gives a stream that yields `None`) and `ComCheck: CommunicationsCheck` (bounded on a helper thread; `Err` carries the OS code, `1460` on timeout). No caller until the shell's call wiring.

Built (T-145, `call/session.rs` core; shell `src-tauri/src/call.rs`, `win/exit_dialog.rs`; why: `docs/decisions/windows-shell.md` (call part at exit) and `docs/decisions/call-session.md` D1-D5): `CallSession::notice_stopped` reports `Stopped{Sleep}` for a `Sleep` stop (`CallSavedTranscribing` stays for `User`, `Hotkey`, `Exit`, `SystemEnd`). The start-up `CallStore::recover` is owned by the shell's call worker (`Worker::recover`, its first job): one recover over the one managed `Arc<CallStore>`, each `Recovery.queue` folder enqueued oldest first. T-147 must not add a second recover or store. `CallPorts` gains `exit_confirm: Arc<dyn ExitConfirm>` (`fn ask(&self, text: &str) -> bool`, true = Yes). `CallRequest` gains `Exit`, `ExitConfirmed`, `Sleep`, `Resumed`; `CallPort` (hotkey) gains `on_suspend` / `on_resume`. `call::finalize_on_exit` runs `stop(SystemEnd)` through `lib.rs::end_of_process`, which has two callers: the `RunEvent::Exit` arm of `on_run_event` and the `win::end_session` hook on `WM_ENDSESSION(TRUE)`; whichever comes first does the end, the second does nothing again.

Built (T-152, `call/storage.rs`, `call/transcript.rs`, `call/final_pass.rs`; why: `docs/decisions/call-storage.md` › Rename, delete and the meta lock, `docs/decisions/call-final-pass.md`): `CallStore::rename(calls, root, id, title) -> CallSummary`, `CallStore::rename_speaker(calls, root, id, speaker, name) -> CallDetail`, `CallStore::delete_folder(calls, root, id, &dyn FolderDeleter) -> ()`, `PassQueue::delete(calls, root, id, &dyn FolderDeleter) -> ()`; `trait FolderDeleter { claim(&Path) -> Result<Box<dyn Send>, InUse> }`, `InUse(String)` (bare file name), `StdFolderDeleter`; `transcript::{RenameError, check_name, rename_speaker}`. Errors per `ipc.md` (#317): `emptyName`, `recordingCall`, `notFound`, `inUse{file}`, `ioFailed`. Every non-session `meta.json` read-modify-write runs under one process-wide meta lock, so a rename during a pass is kept. No caller until the shell's `calls_rename`, `calls_rename_speaker`, `calls_delete` and the Windows `FolderDeleter` (T-153).

Built (T-138, `call/final_pass.rs`, `call/storage.rs`; why: `docs/decisions/call-final-pass.md`): the pass runner. `PassQueue` (T-146: FIFO, one worker, `PassRunner` / `ApiPassRunner`, `CancelToken`, `run_pass_with_cancel`, `QueuePosition`, `transcribe_transition`; Q1–Q5 in the decisions file) runs every product pass; the shell has no caller until T-139 / T-147.

Built (T-308; why: `docs/decisions/call-final-pass.md` › the send gate, `docs/decisions/call-session.md` I5 and I14): the production pass is gated. `ApiPassRunner::new(settings: Arc<dyn CallSettingsPort>, creds, primary, events, clock, pause: Arc<dyn PausePort>)`; `ApiPassRunner::run` takes one snapshot per pass and runs `run_pass_with_gate(call, engine, request, engine_ref, sources, deps, PassGate { settings, pause, local_server, base_url, cancel })`. `run_pass`, `run_pass_with` and `run_pass_with_cancel` stay ungated: no pause port is asked and no provider notice is raised on them (tests, `examples/wer.rs`). `trait PausePort { fn subtitles_use(&self, base_url: &str) -> bool }` ("does Subtitles use this local server now?"). `CallNotice` gains `ProviderNotice { host }`. The shell's pause port answers `false` until T-312 (spec 008) connects the session.

- **Entry points.** `run_pass(PassCall { dir, meta }, Arc<Settings>, &dyn CredentialStore, PassDeps { primary: Option<Arc<dyn SpeechSpans>>, events: &dyn PassEvents, clock: Arc<dyn MonotonicClock> }) -> PassOutcome { outcome: FinalOutcome, mode: PassMode }` is the whole pass from `ready-to-transcribe`. `run_pass_with(call, &dyn TimedTranscriber, &TranscribeRequest, EngineRef, PassSources { mic, system: Box<dyn TrackDecoder> }, deps)` is the same pass with the engine and the open tracks given (scheduling tests, no HTTP). `run_pass_with_cancel(call, engine, request, engine_ref, sources, deps, &CancelToken)` adds the token; all three are ungated. `run_pass_with_gate(call, engine, request, engine_ref, sources, deps, PassGate)` is the pass behind the send gate (below), the one the production runner runs. `TimedTranscriber: Send + Sync` is the `transcribe_timed` signature above, implemented for `OpenAiCompatibleEngine`. `PassEvents: Send + Sync { log(LogEvent), notice(CallNotice), changed(&self, dir: &Path) }` is the only way the pass reports; T-139 wires the first two to `diag::Log` and the notifier, and T-291 wires `changed` (the listed state of the call folder `dir` changed on disk: once after the pass's `transcribing` write succeeded, once at the pass's end before its notice; `docs/decisions/call-final-pass.md`) to the shell's `calls://changed` ([ipc.md](ipc.md)). Stage times come from the injected `MonotonicClock`.
- **Engine setup (`run_pass`).** One `Settings` snapshot and one key read, on the engine's own slot, per pass. Since T-308 the engine is the one `call::engines::call_engine_for(settings, creds, CallRole::Final)` builds from `calls.final_engine` (the API engine or the local server, whatever `settings.engine` is; the rules: [core-subtitles.md](../../008-call-live-subtitles/contracts/core-subtitles.md) › Engines; until T-308 always the API engine): `TranscribeRequest { language: speech_language, timeouts: Timeouts::from_settings }`, `EngineRef::new(engine.kind(), engine.model().unwrap_or(""))`, the string `"<kind>:<model>"` built from the engine (`api:<model>`, or `local_server:<model>`, `local_server:` for a local server without a model). A base URL `check_base_url` refuses is `failed: engine_not_set_up`; so is, for the API engine, a key that is absent or blank after trim, or a model name blank after trim; a local server needs neither a key nor a model (decisions #540); a credential-store read `Err` is `failed: key`. Either way no request is sent, both results are `failed{reason}`, `failure.track` is `null`, `pass_mode` is `timed`, and only the failed `meta.json` is written (no `transcribing` state). A settings or key change after the start is not picked up: the next pass reads it.
- **Dispatch.** The calling thread is the dispatcher: it decodes both tracks one window at a time (asks `TIMED_MAX_MS - carry_ms()`), feeds a `ChunkPlanner` per track (window start = sum of the floored window lengths) and keeps at most one ready chunk set per track. At most 3 requests are in flight, drawn from both tracks, the next one being the head chunk with the smaller call time (`start_offset_ms` + chunk start), mic first on a tie. Each request runs on its own scoped thread.
- **Send gate (T-308).** In the dispatcher's loop, for every chunk: first `pick()` only finds that there is a chunk to send (`None` ends the drive), and the gate sits right there, before the chunk that leaves is chosen. First the pause, asked only while the pass's engine is a local server, with the engine's own normalized base URL (the address the pass really sends to; a pass on the API engine never asks). While `PausePort::subtitles_use(base_url)` says yes nothing new is sent; the chunks in flight finish and their answers count (the pause takes them); the port is asked again on every poll (`PAUSE_POLL`, 200 ms); a pass with nothing in flight does not end while it waits; the cancel token is seen within one poll and ends the pass as a cancelled one. Then, once per pass, the announce step: the host of the engine's address (`provider_host_of`; never a loopback) through `call::engines::announce_host`, the step the call start goes through too (one process-wide hosts lock; a fresh settings snapshot decides; `ProviderNotice { host }` is raised, then the host remembered; a failed remember stops nothing; the order for the call start is OQ-93). An unusable engine, a pass cancelled before its first chunk and a silent call announce nothing. Then the chunk that leaves is chosen, after the gate: a second `pick()` over the lanes as they are then (an answer the pause took may have failed the lane picked before it, emptying its queue, or re-sorted the queues), and that chunk goes (the drive ends when no lane has a chunk left, or on cancel; never on a lane that failed under the gate while another still has one). A paused pass keeps the one worker slot; later calls wait behind it.
- **Time-less switch.** When a `Segments` request answers `Timeless`, the pass mode becomes `timeless` for good: that chunk and every chunk dispatched after it, answered, in flight or queued, is re-cut by `recut_timeless` and sent `Plain`; an answer with times of a later chunk is dropped and the chunk re-sent (at most 2 extra requests); chunks dispatched before it keep their times. A `Timeless` answer to a `Plain` request fails the track with `provider`.
- **VAD fallback.** Each window's spans are the primary detector's `Ok`. With no primary (`cause=unavailable`) or on its first `Err` (`VadError::Unavailable` gives `unavailable`, any other `error`), the pass logs one `vad_fallback` for the track and uses `EnergyDetector` spans for that window and the rest of the track; an `Err` is never empty spans. If the energy detector itself returns `Err`, the whole window counts as speech.
- **Track failure.** A track's first `Failed(reason)` answer, or a decode `Unreadable` / `Codec` end (`storage`), stops that track: its queue is cleared, its later answers are dropped, the other track runs on. `Ok(None)`, an empty window and `Damaged` end a track normally (the CRC-valid prefix was already returned). When both fail, the reason is the first failure in dispatch order and `failure.track` is `null`; with one failed, `failure.track` is that track.
- **`TrackResult`** (`meta.json` `results.<track>`, snake_case, no longer `Copy`): `"pending"`, `{"done": {"segments": [SegmentV1…]}}` (the call-relative lines `merge` gave that track alone) or `{"failed": {"reason": <FailReason>}}`.
- **Files written**, each through `write_atomic`, in this order: `meta.json` as `transcribing` with `engines.transcription` (before any decoding); then, only when both tracks are done and `validate()` passed, `transcript.md`, `transcript.json`, and `meta.json` as `ready` (`failure` cleared, `pass_mode`, both results `done`). A failed track gives only `meta.json` as `failed{reason, track}` with `pass_mode` and the per-track results; no `transcript.*`. A `validate()` `Err` logs `transcript_invalid` and any write `Err` logs `call_storage_failed kind=transcript` (`transcript.*`) or `kind=meta`; each gives `failed: storage` with a best-effort failed `meta.json` (if that write fails too, it logs `kind=meta` and the pass still ends `storage`). A file is whole or absent. `meta.duration_ms: null` uses the smaller of (track offset + decoded length).
- **Log events and notices.** `final_stage` for `decode`, `vad` and `upload` per track (summed ms, `chunks` = chunks cut for that track); `merge` and `write` run once over both tracks and are logged once per track with the shared ms; exactly one `final_finished` per pass (`mode` = the mode the pass ended in), then exactly one end notice: `TranscriptReady { call, root }` (T-139: `root` is the folder's parent as the pass found it, wire text `storage::wire_root`, keys `call` and `root`) or `PassFailed { reason }`, except a cancelled pass (T-146, `outcome=cancelled`), which sends no end notice. One notice may come before it, since T-308: `ProviderNotice { host }` at the pass's first send, once per host (the Send gate bullet above; a Windows notification over `warning.provider_notice {host}`, no action; [ipc.md](ipc.md)). A request panic is not turned into a reason: it is re-raised on the dispatcher thread.

## Codec

```text
trait TrackEncoder { fn push(&mut self, pcm16k: &[f32]) -> Result<(), StorageError>; fn finish(self) -> Result<(), StorageError>; }
trait TrackDecoder { fn next_window(&mut self, max_ms: u32) -> Result<Option<AudioBuffer>, DecodeEnd>; }
```

Error and result types (`call::codec` and `call`, as in the code):

```text
struct StorageError { pub op: StorageOp, pub kind: std::io::ErrorKind }
enum StorageOp { Write, Flush, Sync, Encode }
enum DecodeEnd { Unreadable, Damaged, Codec }
enum ReadEnd { Complete, Truncated, Damaged }
struct TrackScan { pub duration_48k: u64, pub end: ReadEnd }
fn scan<R: Read + Seek>(inner: R) -> Result<TrackScan, DecodeEnd>
```

- `StorageOp::Encode` is libopus refusing to set up the encoder or to encode a frame; it is not an I/O error and its `kind` is `Other`.
- `DecodeEnd::Unreadable`: no valid `OpusHead` on the first page. `Damaged` iff the reader's forward walk reaches a CRC-valid page after a bad one; the readable prefix before it was returned first. A bad page whose segment count or lacing runs past the end of the file reads as `Truncated`, with the same recoverable prefix. `Codec`: libopus refused to set up the decoder or to decode a packet of a CRC-valid page (not an I/O error).
- `next_window(max_ms)` treats `0` as 1 ms. After a damaged end the reader keeps returning `Err(DecodeEnd::Damaged)`.
- `OpusOgg::create(inner: impl SyncWrite, serial, clock)` is the encoder; `OpusOggReader::open(inner: impl Read + Seek)` is the decoder. `scan` reads a track without decoding: `duration_48k` = last good granule - pre-skip, `end` = how the readable data ended (`Complete` EOS page read, `Truncated` data ends early, `Damaged` as above).

`push` runs on the session's writer thread, never in the audio callback. The audio callback only hands blocks to a bounded channel; a full channel drops blocks and the timeline fills that time with silence and logs it.

## `mic.opus` / `system.opus`

| Property | Value |
|---|---|
| Container | Ogg, one logical stream (one serial) per file |
| Page 1 | BOS, `OpusHead` only: version 1, channels 1, pre-skip = lookahead × 3, input rate 16000, gain 0, mapping 0; granule 0 |
| Page 2 | `OpusTags`: vendor `voicen <version>`, 0 comments; granule 0 |
| Audio | Opus Voip, 16 kHz encoder, 20 ms packets, VBR 24 kbit/s; granule in 48 kHz units (+960 per packet) |
| Paging | `EndPage` every 50 packets (1 s), `flush` after each page, `sync_data` every 5 s |
| End | Last page with EOS; final granule trims the tail |
| Truncated tail | Read up to the last page with a valid CRC; never rewritten (research R7) |

## `meta.json` (schema 1 of the call metadata)

A JSON object with the fields of data-model.md "Call", in that order, snake_case keys, written with temp + rename. Example states: `"state": "recording"`, `"state": "failed", "failure": {"reason": "timeout", "track": "system"}`. `engines` is `{"transcription": "api:<model>", "diarization": null}` once a pass has started (`EngineRef`, the same string as in `transcript.json`; data-model.md "Call"; since T-308 `"local_server:<model>"`, or `"local_server:"` without a model, for a pass on the local server).

## `transcript.json` (requirements §7 schema 1)

Exactly the §7 keys. In 1a:
- `engines.transcription` is the `EngineRef` string `"<kind>:<model>"` (`"api:<model>"`; since T-308 also `"local_server:<model>"`), also stored in `meta.json` (one representation in both files; §7 gives `engines.transcription` as a single value);
- `engines.diarization` is `null`;
- every segment has `source: "final"`;
- no `hidden` or `confidence`.

Line times, including the clamps to the chunk and to `duration_ms`: `data-model.md` "Segment".

On read, an unknown key in any schema-1 object (`speakers` entries included) is a parse error. A non-null `engines.diarization` is also a parse error (no R17 rule); a missing key reads as `null`; so does a segment with no `lang` key (core always writes the key). `engines.transcription` is not parsed on read: its `"<kind>:<model>"` form comes from `merge`/`EngineRef`.

`validate()` (research R17) checks each line's `speaker` against the value's own `speakers` ids (`merge` copies them from the caller's `meta.json` speakers), not against `meta.json` directly. It runs before every write, and `export_json` (T-251, decision #372) validates the exact value it serializes (the transcript with the `meta.json` title and speakers): a `meta.json` speakers list missing a segment's speaker is `ioFailed{other}` on rename and export with nothing written, and ends the final pass `failed: storage` with `transcript_invalid` logged and no `transcript.json`. A validate failure is a programming error logged as `transcript_invalid rule=<…> segment=<n>` (see "Log lines") that leaves the call `failed: storage`. Writes use temp + rename, so a crash never leaves a partial file.

## `transcript.md`

```text
# <title>
<started_at local, "YYYY-MM-DD HH:MM"> · <duration H:MM:SS>

**[00:00:03] Me:** text
**[00:00:05] Other party:** text
```

Times are `start_ms` as `HH:MM:SS`, and names come from `meta.json`. `render_markdown` folds every whitespace run in a line's text, the title and the names to one space; `transcript.json` keeps the original text. A speaker id with no name in `meta.json` renders as the id itself. A `started_at` not of the `YYYY-MM-DDTHH:MM` shape is shown whole on the date line, whitespace folded. "Copy as Markdown" and the Markdown export use the same renderer.

## Final-pass engine call

```text
fn transcribe_timed(&self, audio: &AudioBuffer, req: &TranscribeRequest, shape: ResponseShape)
    -> Result<Timed, TimedFailure>;
enum ResponseShape { Segments /* verbose_json + timestamp_granularities[]=segment */, Plain /* json */ }
struct Timed { text: String, language: Option<LangCode>, segments: Option<Vec<EngineSegment>> }
enum TimedFailure { Timeless, Failed(FailReason) }
```

`transcribe_timed` (on `OpenAiCompatibleEngine`, not the `Engine` trait, T-136) decides the row of the table below itself: `Timeless` only for `Segments` on 400/422 or a 2xx whose `segments` is absent/null (or empty while `text` is not blank; empty with blank text is `Ok(Some([]))`); every other failure is `Failed(reason)` through `failure::classify` (`InvalidApiKey` → `key`, `NetworkUnavailable`/`CannotReach` → `network`, `Timeout` → `timeout`, `EngineNotConfigured` → `engine_not_set_up`, the rest → `provider`). A `segments` value that is not an array of objects with finite non-negative numeric `start <= end` and string `text` is `provider`. Language values (top-level onto `Timed.language`, per segment onto `EngineSegment.lang`) are ASCII-lowercased, then a `WHISPER_ISO_639_1` code or one of whisper.cpp's 97 names, else `None`.

Mapping to the pass:

| Outcome | Pass effect |
|---|---|
| `Segments` OK with segments | lines at chunk start + segment times |
| `Segments` → 400/422, or 2xx without `segments` | engine time-less for the rest of the pass; same chunk sent as `Plain` and re-cut into ≤ 30 s phrases |
| 401 / 403 | track `failed: key` |
| connect error / DNS / TLS | `failed: network` |
| timeout (FR-24 values per chunk) | `failed: timeout` |
| other 4xx/5xx, 429, malformed body | `failed: provider` |
| no API key / no base URL | pass `failed: engine_not_set_up` before any request |

## Launch arguments

`LaunchArgs::parse(argv)` recognises `--autostart` and `--call record`: `LaunchArgs { autostart: bool, call: Option<CallSwitch>, embedding: bool }`, `CallSwitch` = `Record` | `Unknown`; `embedding` is an argument equal to exactly `-Embedding` (T-213: COM starts the app that way for a toast button clicked while Voicen was not running). It becomes the one parser of `--autostart`: the shell's `autostart::launched_by_autostart` (`src-tauri/src/autostart.rs`, also read at primary startup in `src-tauri/src/lib.rs`) delegates to it, and `AUTOSTART_ARG` stays the constant pinned by `src-tauri/tests/autostart.rs`.

**Signature change of an existing function.** Today `crates/voicen-core/src/settings/gate.rs` has `pub fn second_launch_action(launched_by_autostart: bool) -> SecondLaunchAction` (`FrontSettings` | `TrayOnly`). It becomes `pub fn second_launch_action(args: &LaunchArgs) -> SecondLaunchAction`, and `SecondLaunchAction` gains `StartCallRecord`:
- `call: Some(Record)` → `StartCallRecord` (with or without `--autostart`);
- `call: Some(Unknown)` → `TrayOnly` (no action), and the primary logs `CallSwitchRefused { reason: unknown_value }`;
- otherwise the existing table, unchanged: `autostart` or `embedding` (T-213) → `TrayOnly`, else `FrontSettings`.

No `settings_open` argument: whether a settings window is open stays the shell's concern inside `FrontSettings`, as today. The existing callers change with it:
- `src-tauri/src/tray.rs` `on_second_instance`, which today calls `second_launch_action(second_launched_by_autostart(&argv))`; it calls `second_launch_action(&LaunchArgs::parse(&argv))`, and `StartCallRecord` posts one request to the main loop (exercised by `src-tauri/tests/single_instance.rs`);
- the core test `second_launch_action_table` in `gate.rs`, rewritten over `LaunchArgs` with its existing rows kept.

## Log lines

One line per event, `key=value` after the 006 prefix. The smoke and tests grep the starred lines; the install smoke greps `call_requested source=switch` and `call_refused part=system reason=no_device` (FR-043; the session opens the system track first, data-model.md "CallSession").

| Event | Line body |
|---|---|
| `CallRequested` ★ | `call_requested source=<tray\|hotkey\|switch>` |
| `CallRefused` ★ | `call_refused part=<mic\|system\|root> reason=<no_device\|access_denied\|busy\|unwritable\|missing\|other>` |
| `CallStarted` | `call_started record=1 subtitles=0 mic=<EndpointId> system=<EndpointId> comms_differs=<0\|1>` |
| `CallDeviceChanged` | `call_device track=<mic\|system> cause=<…> gap_ms=<n> to=<EndpointId\|none>` |
| `CallTrackSilent` | `call_track_silent track=<…> rule=<lost\|cant_hear>` |
| `CallStopped` | `call_stopped reason=<StopReason> duration_ms=<n> mic_bytes=<n> system_bytes=<n>` |
| `CallStorageFailed` | `call_storage_failed kind=<write\|flush\|sync\|meta\|transcript\|low_disk> [os=<code>]` (`os` left out when unknown) |
| `CallTrackDropped` | `call_track_dropped track=<mic\|system> blocks=<n> ms=<n> at_ms=<n>` (T-126, #244: a full track channel dropped `blocks` blocks spanning `ms`, at track position `at_ms`; a stall gap has no line) |
| `CallRecovered` | `call_recovered calls=<n>` |
| `FinalPassStage` | `final_stage track=<…> stage=<decode\|vad\|upload\|merge\|write> ms=<n> chunks=<n>` |
| `FinalPassFinished` | `final_finished outcome=<ready\|failed\|cancelled> [reason=<…>] mode=<timed\|timeless> ms=<n>` (`reason` only on `failed`; `cancelled` is INFO and has no notice, T-146) |
| `CallSwitchRefused` | `call_switch_refused reason=unknown_value` |
| `VadFallback` | `vad_fallback track=<mic\|system> cause=<unavailable\|error>` (#188: the pass goes on with energy spans) |
| `TranscriptInvalid` | `transcript_invalid rule=<unsorted\|out_of_range\|unknown_speaker\|unknown_track\|bad_source\|bad_lang\|empty_text> segment=<n>` (research R17; `segment` is the index, never the text) |

Levels: WARN for `call_refused`, `call_track_silent`, `call_storage_failed`, `call_track_dropped`, `final_finished outcome=failed`, `call_switch_refused`, `vad_fallback`, `transcript_invalid` and `call_device` with `to=none`; INFO for the rest. The `<EndpointId>` rule (closed charset and length, else `invalid`): `docs/decisions/diagnostics-log.md`.

Never logged: transcript text, titles, speaker names, folder or root paths, hosts, device friendly names, audio (FR-042, SC-009).

## Message ids

All new user-visible text goes through `messages!` with EN and RU entries (FR-046). The ids are listed in [ipc.md](ipc.md) "Message catalog".
