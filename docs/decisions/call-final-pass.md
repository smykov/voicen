# Call final pass (the runner that turns a stopped call into a transcript)

**Code:** `crates/voicen-core/src/call/final_pass.rs` (`run_pass`, `run_pass_with`, `TimedTranscriber`, `PassEvents` (`log`, `notice`, `changed(dir)`), `PassCall`, `PassDeps`, `PassOutcome`, `PassSources`; the T-137 planners `ChunkPlanner`, `RangePlanner`, `recut_timeless` live in the same file), `crates/voicen-core/src/call/storage.rs` (`TrackResult::{Pending, Done, Failed}`) · **Tests that pin it:** `call::final_pass::pass_tests` (unit, fakes), `crates/voicen-core/tests/final_pass_http.rs` (wiremock, real Opus, real key path)

Tasks: T-138 (class `call-final-pass`), T-146 (the queue, cancel and "Transcribe again": `PassQueue`, `PassRunner`, `ApiPassRunner`, `CancelToken`, `run_pass_with_cancel`; tests `call::final_pass::queue_tests`); the shell wiring is T-139 / T-147; T-291 (`PassEvents::changed`, the pass's `calls://changed`: the `changed(dir)` invariant below). Contract: `specs/007-call-mode-record/contracts/core-call.md` "Built (T-138)". Decisions: #187, #188, #197, #442. Class `call-final-pass` in `docs/failures.md` has no entry yet (first sighting).

## Invariants

### A pass is one function of its inputs, and everything it reaches goes through one path

- **Defect that produced it:** none yet (found in analysis, T-138). The building blocks (T-123, T-125, T-134, T-136, T-137) had no caller; the nearest history is review findings: T-134 r1#1 (a primary `Err` must never become empty spans), T-136 r1#2 (`EngineNotSetUp` needs a call-level test), T-137 r2#1 and r2#2 (planner contiguity).
- **What breaks if you violate it:** a settings or key change mid-pass makes one transcript from two engines; a track's chunks are cut or re-ordered by a second rule; a request goes out with no key.
- **Where it is enforced:** `run_pass` takes one `Settings` snapshot and makes one key read, builds the API engine once (not `engine_for`, which follows `settings.engine` and treats a missing key as "no header"), and passes the same `TranscribeRequest` to every chunk. Cutting is `ChunkPlanner` and `recut_timeless` only; lines are built by `transcript::merge` only; files go through `storage::write_atomic` only. Tests `a_key_saved_during_the_pass_is_not_picked_up`, `a_builtin_engine_with_no_api_key_fails_engine_not_set_up_before_any_request`.
- **Don't:** call `engine_for`, read the key or the settings again per chunk, build `SegmentV1` by hand, or cut a window outside the planner.

### At most 3 requests in flight, from both tracks, in call-time start order, with one window plus carry held per track

- **Defect that produced it:** none yet (decision #187).
- **What breaks if you violate it:** serial or per-track workers take longer than the call; a longer queue or a whole-track decode holds an hour of audio in memory; a track with a late start offset is sent before an earlier chunk of the other.
- **Where it is enforced:** `Run::drive` (the dispatcher is the calling thread, `MAX_IN_FLIGHT` = 3, `Run::pick` compares offset + chunk start, mic first on a tie); `Lane::refill` asks the decoder for `TIMED_MAX_MS - carry_ms()` and advances `pos_ms` by the floored window length (the planner's own rule), so a ragged decoder cannot drift. Tests `three_requests_in_flight_from_both_tracks_in_call_time_order_with_mic_first_on_a_tie`, `dispatch_order_uses_the_system_start_offset`, `decoding_asks_one_window_at_a_time_and_keeps_audio_whole`, `a_ragged_decoder_still_gives_whole_chunks`, `a_pauseless_track_is_read_in_windows_that_leave_room_for_the_carry`, `a_thirty_minute_pair_is_decoded_in_windows_and_uploaded_in_bounded_chunks`.
- **Don't:** ask for a window without subtracting the carry, give each track its own pool, or decode ahead more than one window.

### A primary detector `Err` is never empty spans or dropped audio

- **Defect that produced it:** T-134 r1#1 (a speech port whose error reads as "no speech" drops audio silently).
- **What breaks if you violate it:** a call where Silero failed transcribes as silence, with no log line.
- **Where it is enforced:** `Lane::spans`: the primary's `Ok`, else `EnergyDetector` spans for the same window and the rest of the track, with one `vad_fallback` per track (D2). Tests `no_primary_detector_uses_energy_spans_and_logs_the_fallback_per_track`, `a_primary_error_gives_energy_spans_for_the_window_and_the_rest_of_the_track`, `an_unavailable_primary_on_a_window_logs_cause_unavailable`.
- **Don't:** `unwrap_or_default()` a span result, or retry the primary after its first `Err`.

### Once a chunk answers `Timeless`, that chunk and every chunk after it in dispatch order is time-less, never back

- **Defect that produced it:** none yet (FR-024, decision #197).
- **What breaks if you violate it:** lines of a later chunk carry segment times the server does not support, or one chunk is time-less and its neighbours timed so lines overlap or jump.
- **Where it is enforced:** `Run::go_timeless` (D1). Tests `a_400_on_chunk_k_makes_chunk_k_and_every_later_chunk_timeless`, `a_chunk_answered_with_times_before_chunk_k_said_no_times_is_sent_again_time_less`, `a_plain_request_that_is_refused_for_times_fails_the_track_with_provider`.
- **Don't:** flip only chunk k, keep an answer with times from a chunk dispatched after k, or re-cut with a second cutting rule (the planners stay `Timed`; later chunks are re-cut before dispatch).

### A track's first failure stops that track only; no `transcript.*` unless both tracks are done

- **Defect that produced it:** none yet (FR-027).
- **What breaks if you violate it:** a half transcript is presented as the call's, or one track's failure throws away the other track's finished work.
- **Where it is enforced:** `Lane::fail` (D4); `pass` merges only live tracks, stores `done{segments}` for the good track and `failed{reason}` for the other, and writes `transcript.*` only when neither failed. Tests `a_tracks_first_failure_cancels_its_remaining_chunks_and_the_other_track_finishes`, `when_both_tracks_fail_the_reason_is_the_first_failure_in_dispatch_order`, `a_codec_error_fails_the_track_with_storage`, `an_unreadable_track_fails_with_storage`, `a_damaged_tail_ends_the_track_with_the_prefix_it_returned`.
- **Don't:** keep dispatching a failed track's queue, report a half transcript as `ready`, or turn a decode error into the end of the track.

### The only files written are `transcript.md`, `transcript.json`, `meta.json`, in that order, each whole, after `validate()`; a write failure is `failed: storage`

- **Defect that produced it:** none yet (FR-018; swallowed write errors are the class every swallow test in the task bites).
- **What breaks if you violate it:** a partial or unvalidated transcript on disk; `ready` in `meta.json` for a transcript that was not written; a failure that nobody sees.
- **Where it is enforced:** `write_ready` (D6) and `write_failed`; every error is logged as `call_storage_failed kind=transcript | meta` or `transcript_invalid`, never swallowed. Tests `a_failed_markdown_write_leaves_failed_storage_and_no_transcript`, `a_failed_json_write_leaves_failed_storage_and_no_transcript_json`, `a_failed_meta_write_is_reported_not_swallowed`, `a_failed_meta_write_after_a_track_failure_is_reported_and_ends_with_storage`, `a_transcript_that_fails_validation_is_logged_and_not_written`.
- **Don't:** write a file in place, write `meta.json` `ready` before both transcript files, `let _ =` a write result without a log, or log transcript text.

### One `final_finished` ends every pass, and one notice unless the pass was cancelled

- **Defect that produced it:** none yet.
- **What breaks if you violate it:** the Calls window never learns the pass ended (its `calls://changed` goes out from `conclude`, T-291) or hears of it twice; a second line double-counts a pass.
- **Where it is enforced:** `conclude` is the only place that writes `FinalPassFinished` and the notice (`TranscriptReady { call, root }`, `root` = `dir.parent()` as the pass found it, T-139 and #298 Q3, built from the `dir` that `conclude(dir, ...)` takes; or `PassFailed { reason }`; a `Cancelled` pass logs `final_finished outcome=cancelled` and sends no notice, Q1); every exit of `run_pass` and `pass` goes through it. Since T-291 it also sends the end `PassEvents::changed(dir)` there, after the line and before the notice; the one exit that bypasses it, the unreadable-meta exit of `ApiPassRunner::run`, carries all three itself (the line, `changed`, the `PassFailed { storage }` notice).
- **Don't:** return a `PassOutcome` without `conclude`; end a pass outside `conclude` without its own line, `changed` and notice.

### Every write of the pass that changes the call's listed state is followed by exactly one `changed(dir)` (T-291)

- **Defect that produced it:** none yet (feature gap found by T-148's analysis, flagged by T-147; owner decision #442: a separate shell task). `PassEvents` had only `log` and `notice`, so no pass ever reached the Calls window: the page refetches on `calls://changed` (`calls-ui.md` D8), and a row read as Queued stayed Queued until an unrelated refetch.
- **What breaks if you violate it:** a row shows Queued while its call transcribes, or for good; a start emit sent before the `transcribing` write races the page's refetch, which then still reads Queued; a second end emit refetches twice; an end emit after the notice lets the user act on "Transcript ready" while the row still reads Transcribing.
- **Where it is enforced:** `PassEvents::changed(dir)` is a required method (no default), called at exactly three places. In `pass`, right after the `transcribing` write succeeds, never after one that failed (the disk is as it was). In `conclude`, after the `final_finished` line and before the notice: the one end of every pass, cancel included, after its last write. In the unreadable-meta exit of `ApiPassRunner::run`, the one exit that bypasses `conclude`, likewise before its notice. So a pass that ends before it wrote `transcribing` (engine not set up, key, unreadable meta, a cancel before it began, a failed `transcribing` write) emits the end one only, and the end one precedes `running = None`: by the time the queue reports the pass ended, the event is out. The shell's `ShellPassEvents::changed` maps `dir` to `{root: wire_root(dir.parent()), id}` and calls the one `emit_changed` from the pass worker thread (`calls-window.md` I7). `calls_transcribe` itself emits none (T4 below): the pass's own follow.
- **Tests:** `pass_tests`: `a_ready_pass_announces_transcribing_then_ready_and_the_end_announce_precedes_the_notice`, `a_failed_pass_announces_transcribing_then_failed_with_the_reason_in_meta_before_the_notice`, `a_pass_that_ends_before_writing_transcribing_announces_once_failed`, `a_pass_cancelled_before_it_began_announces_once_with_the_disk_untouched`, `a_pass_cancelled_before_its_first_dispatch_announces_transcribing_then_ready_to_transcribe`, `a_failed_transcribing_write_announces_no_start_only_the_end_over_an_unchanged_disk`; `queue_tests`: `a_running_pass_has_announced_transcribing_once_and_by_wait_idle_the_end_announce_is_there`, `the_unreadable_meta_exit_of_the_api_runner_announces_once_failed_storage_before_the_notice` (mutants `docs/tasks/T-291.mutants/`). The shell's two, Windows CI only: `src-tauri/tests/call_ipc.rs::a_pass_emits_one_changed_when_it_starts_and_one_when_it_ends_ready` and `a_pass_that_fails_still_emits_its_end_changed_and_the_row_then_reads_failed_with_its_reason`; `a_start_and_a_stop_emit_one_changed_each_to_the_calls_window_only` now pins three (start, stop, the stopped call's pass end).
- **Known limits (stated, not covered):** a runner panic (no `conclude`) emits nothing. A `write_failed` that cannot write after a good `transcribing` write (deviation 3 below) leaves the folder `transcribing` on disk until the next start's `recover`: the end emit shows what is on disk.
- **Don't:** emit before the `transcribing` write succeeded; send the end `changed` after the notice; observe the pass from the queue around `runner.run` (the start race); emit the pass's `calls://changed` in the shell from anywhere but `emit_changed`.

### Passes run one at a time from one queue; what a pass redoes is read from `meta.json` when it starts (T-146)

- **Defect that produced it:** none yet (feature gap found in T-146 analysis).
- **What breaks if you violate it:** two passes at once exceed the 3-request bound and race on one call folder; a call is transcribed twice; a restart after a crash redoes a different track set than the interrupted pass (done work thrown away or a failed track skipped); a key fixed while a call waits is not used; a deleted call is still uploaded.
- **Where it is enforced:** `PassQueue` (one worker thread over a FIFO of folder paths, with the running folder and its `CancelToken`) in `final_pass.rs`; every pass goes through it (stop path, `calls_transcribe`, the start-up `Recovery.queue`, delete's cancel), never a direct `run_pass`. Tests in `call::final_pass::queue_tests`, and `final_pass_http::a_401_gives_failed_key_and_after_the_key_is_fixed_transcribe_again_succeeds`.
  1. At most one pass runs; the queued plus running set holds each call folder at most once, in FIFO order of request (`enqueue` and `transcribe` of a held call are no-ops).
  2. The tracks a pass uploads are those whose `meta.json` `results.<track>` is not `done`, read when the pass starts, never from queue state; a `done` track's decoder is not opened and its kept segments are spliced into the merge in the same (start, mic first) order, so the result still passes `validate()`.
  3. Settings, speakers and the key are read when the pass starts (`ApiPassRunner`: one settings snapshot and one key read per pass, not per queue entry).
  4. Cancel: a queued call is removed and never runs; for the running call `PassQueue::cancel` sets its `CancelToken` and returns only after the pass has ended. A cancelled pass dispatches no further request (checked before each dispatch and on each answer), writes no `transcript.*`, and may wait for in-flight HTTP up to the FR-24 timeout.
  5. `transcribe` on a call this process records is `recordingCall` and changes nothing. The meta transition (`transcribe_transition`) is the one place a request becomes a `meta.json` change: `ready` clears both results and removes `transcript.*`; `failed` clears `failure` and keeps the `done` result; `recovered` sets both pending; speakers are kept.
- **Don't:** keep the track set, key or settings in a queue entry, call `run_pass` outside the queue, hold the queue lock in `CallStore` or the session (recording during a pass must work), or write `transcript.*` after the token is set.

## Developer-level choices (no owner decision; recorded so a reviewer can overturn them)

- **D1 "Every later chunk" is strict, in dispatch order.** Chunk k (pass-global dispatch order) answering `Timeless` flips the pass mode. A later chunk in flight as `Segments` has its answer dropped and is re-sent `Plain` (at most 2 extra requests); an answered later chunk keeps its audio until no earlier timed request is in flight, so it can be re-sent. Chunks before k keep their times.
- **D2 VAD fallback is per window and sticky per track.** The primary's `Err` on a window gives energy spans for that window, one `vad_fallback track= cause=` (`Unavailable` gives `unavailable`; `Failed` and any later `VadError` variant give `error`), and energy spans for the rest of the track. `primary: None` logs `unavailable` for each track at its first window.
- **D3 Engine setup.** A base URL refused by `check_base_url`, or a key that is `None` or blank after trim, is `failed: engine_not_set_up` (`failure.track` null, both results `failed{engine_not_set_up}`, no request). A credential-store read `Err` is `key` ("Transcribe again" retries). This is not T-136's private `fail_reason` default (`KeyStoreUnavailable` to `provider`), which says nothing about the cause. Either is an existing FR-027 reason, not a product change.
- **D4 Track and call failure.** The first `Failed` of a track stops its dispatch and decoding and drops its in-flight answers. One failed track gives `failure = {reason, track: Some(track)}`; both failed gives the first failure in dispatch order and `track: None`. The good track's `done{segments}` is call-relative (`merge` over that track alone), so T-146 can redo only the failed one.
- **D5 Decode ends.** `Ok(None)` and `Err(Damaged)` end the track (the CRC-valid prefix was already returned, R7). `Unreadable` and `Codec` fail the track with `storage`.
- **D6 Write order.** Validate, render, `transcript.md`, `transcript.json` (the commit point; T-141 reads lines from it), then `meta.json` (`ready`). A failure at any step gives `CallStorageFailed { kind: transcript | meta, os }`, a best-effort failed `meta.json`, and `PassFailed { storage }`. A `validate()` `Err` logs `TranscriptInvalid { rule, segment }` and gives `failed: storage`.
- **D7 Log lines.** `final_stage` for `decode`, `vad` and `upload` per track (summed ms, `chunks` = the track's chunks); `merge` and `write` run once over both tracks and are logged once per track with the shared ms, because `FinalPassStage.track` is required. One `final_finished` per pass, `mode` = the mode the pass ended in.

### Queue, cancel and "Transcribe again" (T-146; developer-level, a reviewer may overturn)

- **Q1 A cancelled pass** logs `final_finished outcome=cancelled` at INFO (`FinalOutcome::Cancelled`), sends no notice, and writes `meta.json` back to `ready-to-transcribe` with the results the pass started with. Contract row amended in `core-call.md`.
- **Q2 `transcribe` on a `recording` meta this process does not record** (listed Recovered after a write failure) recovers it in place with the same per-folder step as `CallStore::recover` (`storage::mark_recovered`), then queues it, rather than refusing `recordingCall` on a row the UI calls Recovered. If the reviewer reads this as product behaviour it becomes an OQ for the owner.
- **Q3 `transcribe` on a call already queued or transcribing** is a no-op that returns Ok (the caller shows `queued`).
- **Q4 A meta write failure** (or a `transcript.*` that cannot be removed) in the transcribe transition is `ioFailed` and queues nothing; a folder that is not a call, or is gone, is `notFound` (`storage::read_folder_meta`). `ioFailed` is added to the `calls_transcribe` row of `contracts/ipc.md`.
- **Q5 A redo of one track** records that pass's `engines.transcription` and `pass_mode` for the whole call, even though the kept track was made by an earlier pass.
- **Q6 Dropping the `PassQueue` (T-221, decisions #307, owner option A; supersedes T-146's "Drop waits for the whole running pass", T-146 r1#1).** `Drop` sets `closing`, clears the queue and sets the running pass's `CancelToken` under one lock, then joins the worker. The pass dispatches nothing more and ends `cancelled` (as in Q1: the call is back to `ready-to-transcribe`, `CallStore::recover` queues it at the next start, FR-028). Drop returns once the requests already in flight answer, bounded by the engine's request timeout (FR-24), not after the rest of the call; the engine call takes no cancel, so a shorter bound would mean detaching the worker (not done). The shell never drops the queue at exit (managed state, tao's `process::exit`; `docs/tasks/T-147.md` Notes). Test: `queue_tests::drop_while_the_engine_call_is_blocked_dispatches_nothing_more_and_returns_when_it_answers`.
- **Shell route `calls_transcribe` (T-147; developer-level, a reviewer may overturn).** What the code does: `src-tauri/src/call.rs::calls_transcribe {root, id}` resolves the folder only through `CallStore::folder` (`notFound`), then calls only `PassQueue::transcribe` on the managed queue (`recordingCall`, `ioFailed`; Q3 no-op when held), never `enqueue` or `run_pass`. T1: Ok answers `CallStore::summary` forced to `state: queued`, `fail_reason: None`. T2: `allow-calls-transcribe` is granted to `calls` before its page invokes it (T-148). T3: `CallStore::summary` (core, `open_call` + `summary_of`) reads no transcript, so a damaged `transcript.json` cannot fail the answer; `get(..).summary` would. T4: no `calls://changed` emit by the command (the contract lists none for transcribe; the pass's own two follow once it runs, T-291). The FR-028 relaunch of a pass cut while `transcribing` uses the T-145 start-up `Worker::recover` (no second recover); proven by `src-tauri/tests/call_ipc.rs` (child entry `transcribe_child`). The pass mock shared by `call_chain.rs` and `call_ipc.rs` is `src-tauri/tests/pass_mock_support/mod.rs`.
- **Rename during a pass (T-152; closes the former Known gap).** A pass no longer overwrites a rename made while it runs: its writes (start `transcribing`, the cancel write-back, `write_failed`, `write_ready` incl. its Markdown render) take the meta lock and carry the on-disk title and speakers (`carry_disk_names`); `transcribe_transition` reads under the lock. Invariant and lock order: `docs/decisions/call-storage.md` › Rename, delete and the meta lock. The cancel write-back still restores the pass-start state and results, only the names stay current.
- **`PassQueue::delete(calls, root, id, &dyn FolderDeleter)` (T-152).** `recordingCall` for an active call (nothing changed). Otherwise it takes the slots lock, drops the call from the queue, and while it is the running pass sets its `CancelToken` and waits for the pass end (the wait releases the slots lock; the loop re-checks the queue after every wait, since a request may have queued the call meanwhile). Then `CallStore::delete_folder` runs with the slots lock held again, so no stop or "Transcribe" can queue the call before the folder is gone. The cancelled pass has written `ready-to-transcribe` and no transcript before the folder goes. The wait can last up to the FR-24 request timeout: the shell (T-153) calls it off the IPC thread.
- **The pass's `changed(dir)` (T-291; developer-level, a reviewer may overturn).** The method is required (no default), so every implementor decides: the tests' recorders record it, the other test adapters drop it. No start emit for a pass that fails before the `transcribing` write, which emits the end one only. The end emit goes out before the notice, so the row already reads `ready` / `failed` when the toast offers Open. The shell maps `dir` to `{wire_root(parent), id}` as `session::announce` does (a folder whose name is not a call id emits nothing). Rejected: the two last rows of the table below. The rule itself is the `changed(dir)` invariant above.

### Deviations found in the implementation (verified against `final_pass.rs` at cb66041e)

1. **`meta.duration_ms: None`** (should not happen after stop) uses the smaller of (track offset + decoded length) over the two tracks, which is data-model's "the shorter readable track" (`pass`). It has no test.
2. **A blank model is not `engine_not_set_up`.** `api_engine` checks the base URL and the key only; an empty `api.model` is sent as is, and the server decides (`EngineRef` is `api:` plus the empty model).
3. **Failing to write the failed `meta.json`** logs `CallStorageFailed { kind: meta }` and the pass ends with `storage`, replacing the reason it was writing (`write_failed` returns `Storage`); this also covers the first `transcribing` write.
4. **An `EnergyDetector` `Err` after the fallback keeps the whole window as speech** (one span over the window); it is never empty spans and never dropped audio. The detector is infallible today, so no test reaches it (marked equivalent in the T-138 mutant catalog).
5. **An empty decoded window ends the track** (`Ok(Some(empty))` is handled like `Ok(None)`), so a decoder that returns zero samples cannot spin the loop.
6. **A `Timeless` answer to a `Plain` request fails the track with `provider`:** a request with no times to refuse means the server is at fault. Test `a_plain_request_that_is_refused_for_times_fails_the_track_with_provider`.
7. **A worker panic is re-raised on the dispatcher thread** (`catch_unwind` in the scoped worker, `resume_unwind` in `drive`), not mapped to a `FailReason`: an engine panic is the engine's bug and must not read as a provider failure.

## Reused, not copied

| Concern | The one place |
|---|---|
| Engine call | `OpenAiCompatibleEngine::transcribe_timed` (T-136), through `TimedTranscriber` |
| Cutting | `ChunkPlanner`, `recut_timeless` (T-137) |
| Speech spans | the `SpeechSpans` port; `vad::EnergyDetector` for the fallback (T-134, #188) |
| Lines, validation, Markdown | `transcript::{merge, validate, render_markdown}` (T-123) |
| Atomic files | `storage::write_atomic`, `write_meta` (T-125, T-141) |
| Base URL rule | `settings::url::check_base_url` |
| Timeouts | `Timeouts::from_settings`, once per pass |
| Monotonic time | the injected `clock::MonotonicClock` |

## Rejected approaches

| Approach | Why rejected | Ref |
|---|---|---|
| `engine_for` for the pass | follows `settings.engine`; a `None` key gives an engine with no header, but FR-022 needs the API engine and `engine_not_set_up` for no key | T-138 analysis |
| Two workers, one per track | breaks "3 in flight from both tracks in start order" | #187 |
| A tokio runtime | the engine is blocking reqwest (#42); a runtime for nothing | T-138 analysis |
| `SpeechGate` for the spans | it answers yes or no; the pass needs spans | #197 |
| A queue observer in `PassQueue::work` around `runner.run` for the pass's `calls://changed` (T-291 option B) | the start emit would precede the `transcribing` write, so the page's refetch races it and still reads Queued | T-291 analysis |
| A shell-only wrapper `PassRunner` around `ApiPassRunner` (T-291 option C) | no core change, but the same start race, and untestable in core | T-291 analysis |

## Open

- Not covered by tests: held-audio memory is not measured; the temp-file check covers the call folder only; a `duration_ms: None` call has no test; Windows-only parts are out of scope. The cancel racing a pass that has already finished its work has no deterministic test hook (T-146).
