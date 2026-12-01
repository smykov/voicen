# Built-in engine (whisper.cpp threads and abort)

**Code:** `crates/voicen-whisper/src/lib.rs` (`BEST_THREADS`, `thread_count_for`, `thread_count`, `WhisperModel::transcribe`, `StopRecord`, `StopPoint`, `requested`, `last_stop_point`, the `with_*_fault` hooks), `crates/voicen-whisper/src/silero.rs` (`VAD_THREADS`, `vad_context_params`, `SILERO_NAME`) · **Tests that pin it:** `transcribe_wav.rs`: `thread_policy_is_at_least_one_and_below_parallelism`, `loader_uses_the_policy_and_with_threads_overrides_it`, `pre_requested_abort_returns_promptly`, `run_that_ends_without_a_stop_point_returns_its_transcript`, `abort_at_a_stop_point_inside_the_run_is_reported`, `repeat_run_on_one_model_matches_the_first`; `MODEL_LOCK` / `serial()` on every model test, print-only `whisper_timing_is_printed`; `silero_clips.rs`: `vad_context_runs_one_ggml_thread`, print-only `silero_lock_wait_during_a_two_minute_scan_is_printed`

Why: the engine ran about 16 ggml threads on 4 vCPUs and one 1 s clip took about 90 s (T-109; `transcribe_wav` 280.73 s, run 40030080179). No test went red, so there is no F-entry for this class.

## Mechanism

ggml's CPU barrier (`ggml_barrier`, whisper.cpp 1.8.3 in whisper-rs-sys 0.15.0) is a pure spin, and OpenMP is off (`GGML_OPENMP` OFF unless the `openmp` feature, which is not enabled). A thread waiting at a barrier burns the CPU that the thread it waits for needs, at every node of every graph. With one thread the barrier returns at once. So the number of runnable ggml threads in the process must stay at or below the free CPUs, or the cost grows far beyond the gain.

## Invariants

### The VAD decision runs on 1 ggml thread

- **Defect that produced it:** T-043 review 1 #1: Silero at 4 threads cost minutes per clip set; on 4 pinned CPUs with 4 detectors at once about 48 s per decision against about 20 ms at 1 thread (figures and conditions in the `VAD_THREADS` doc comment).
- **What breaks if you violate it:** the decision, which runs next to a transcription, stalls both.
- **Where it is enforced:** one constant, `VAD_THREADS = 1`, in `silero.rs`, applied by the one params constructor `vad_context_params` that `SileroDetector::open` uses; the detector is not routed through `thread_count`. `vad_context_params_debug` (`doc(hidden)`, same constructor) lets `vad_context_runs_one_ggml_thread` read `n_threads: 1,` from the params' `Debug` text (whisper.cpp has no getter, T-184). That pins the value handed to whisper.cpp, not the runtime cost, which stays timing-only and printed (F-013).
- **Don't:** give the detector the engine's count, or "a few threads for speed".

### The engine's thread count comes from one policy function

`thread_count() = max(1, min(B, P - 1))`, P = available parallelism (1 when unknown), B = `BEST_THREADS` = 2 (decision #213). Always below P when P > 1, at least 1.

B is the count with the lowest 30 s figure in the windows-latest `whisper-timing` table (decision #200 D1, ties to fewer threads). Run 40168449583 @ 282df633, tiny model, best of 3 runs, available parallelism 4, one transcription alone in the process:

| threads | 1 s clip best | 30 s best |
|---|---|---|
| 1 | 1366.6 ms | 4295.4 ms |
| 2 | 778.4 ms | 3077.8 ms |
| 3 | 746.1 ms | 3235.8 ms |
| 4 | 677.1 ms | 3182.2 ms |

Limit (#213): measured on 4 vCPUs only, with the tiny model. A stronger PC stays at 2 threads; raising B for it needs a new measurement on that class of machine, not a guess.

- **Defect that produced it:** none logged (cost, not a red run); T-109, T-043 r2#1.
- **What breaks if you violate it:** a count equal to P, or a policy that ignores `- 1`, makes a spinning thread compete with the UI, the VAD decision and the paste for the last core.
- **Where it is enforced:** the single function `thread_count_for` (`thread_count` is its only production caller, reached only through `WhisperLoader::load_whisper`); `thread_policy_is_at_least_one_and_below_parallelism` holds for any B >= 1. The value of B is deliberately not asserted (a statement about one machine class, F-013, F-021); it is shown by the printed line `whisper-timing: policy picks N threads, available parallelism P`.
- **Don't:** add a settings field or env variable for the count (#200 D2); `WhisperLoader::with_threads` is `doc(hidden)` and for tests only. Don't set B from a Linux surrogate.

### At most one multi-thread whisper.cpp computation runs at a time in a test process (I1)

- **What breaks if you violate it:** libtest runs 4 tests at once; each loads a model with its own threads and the spin barrier multiplies the time (about 90 s per 1 s clip; suite 280.73 s before, 91.26 s after, about 71 s of it the timing child; the 91.26 s is from run 40168449583 at the B = 8 placeholder (3 threads), not at B = 2. The `transcribe_wav` result line of the B = 2 run 41073157416 @ 5ae85975 is `test result: ok. 13 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 105.62s`, read from its log on 2026-11-28 and recorded in T-109's `## Tests` by T-252 (T-109 r1#6): slower than 91.26 s, so 91.26 s is not the figure at B = 2).
- **Where it is enforced:** a file-level `MODEL_LOCK` taken by `serial()` (recovers a poisoned guard) first in every `transcribe_wav` test that loads a model, and held by the parent of a child process (quiet child, whisper-timing child) for the child's whole run. Load-failure tests build no graph and take no lock. No test asserts "only one at a time" (that would be a clock verdict); the evidence is the suite time in the Windows log.
- **Don't:** drop the lock for speed, or add a model test without `serial()`. Don't add `--test-threads=1` to `ci.yml` instead (it touches the owned windows job).

### The abort guarantee is asserted in units of work, not time (I3)

A run whose `Abort` is already requested leaves whisper.cpp's segment count for that run at 0; the same audio unaborted on the same model leaves more than 0. `pre_requested_abort_returns_promptly` asserts exactly that, and, since T-252, that the stop came from the encoder-begin stop point (`last_stop_point() == Some(EncoderBegin)`, `None` on the baseline), through `WhisperModel::last_segment_count()` (`WhisperState::full_n_segments`), on one concrete model from `WhisperLoader::load_whisper`.

- **Defect that produced it:** T-099 v3#N2: the old test decided by `aborted * 4 <= baseline`, two wall-clock readings; with both stop callbacks removed it passed 1 run in 4. Its other check, clock reads >= 1, was always met by `transcribe`'s own `abort.requested()` after `whisper_full`. Class: F-013, F-021.
- **What breaks if you violate it:** the test would pass without the stop callbacks, and a cancelled recording would keep the engine busy.
- **Where it is enforced:** the segment-count assertions. Mutant `01-no-stop-callbacks` (both `set_abort_callback` and `set_start_encoder_callback` removed): red on `last_segment_count() == 0`, run 40175631024, the aborted run left 12 segments, assertion expected 0. Honest limit of that observation: the baseline run printed 24 segments, the aborted one 12. The assertion relies on the aborted count being > 0 under the mutant, not on equality with the baseline; why it is 12 and not 24 was not established. T-252 measures the cause with `repeat_run_on_one_model_matches_the_first` (one model: run A twice, then run B; asserts A2 == A1 and B1 == A1 as (segment count, text length); owner decisions #389 Q2, so a red result is a product finding with its own task and the test is not weakened). It was red before T-282 (run 46459195325: A1 24 segments / 234 chars, A2 12/197, B1 24/234) and is green with T-282's fresh state (runs 46597758895 and 46611344270). A passing test's counts are not printed (the harness captures them), so the green figures are the asserted equality A2 == A1 == B1. T-282 explains the 12: it is the second-run figure of a model that reused one state (run A2 in decisions #405: 24 segments, 12 on the second run); with a fresh state per run (below) the runs are equal.
- **Mel caveat:** `whisper_full_with_state` computes the mel of the whole input before any callback runs, so that part is not abortable and grows with the audio length. The assertion does not cover it, by design. Creating the state (`fresh_state`, T-282) also runs before any stop point and is not abortable. The segment count alone does not tell apart "only `encoder_may_start` removed" (the first encoder graph runs to its end, then the abort check after it returns with 0 segments) from the intact code; whisper.cpp exposes no per-state encode count. Since T-252 (T-109 r1#7) the stop-point record does: `last_stop_point()` is `Some(EncoderBegin)` for a pre-requested abort and `Some(Graph)` for `abort_at_a_stop_point_inside_the_run_is_reported`, so removing either callback turns a test red. The record is written by the callbacks but read only by the tests; if a callback is removed it stays `None` and the positive equality fails, so it is not the rejected "counter inside the stop callbacks".
- **Don't:** put a time bound back; count inside the stop callbacks (the counter vanishes with them); use `whisper_get_timings` (null under whisper-rs's no-state init, and wall-clock anyway).

### A run is reported aborted iff a stop callback answered "stop" (T-184)

`WhisperModel::transcribe` hands both stop callbacks a per-run `StopRecord` (`&Abort` plus `first: OnceLock<StopPoint>`, `StopPoint` = `EncoderBegin` | `Graph`; T-252 replaced the former `stopped` flag); `requested(user_data, at)` records its stop point on every "stop" it answers, a panic included (the first stop point wins), and `transcribe` copies it to `last_stop` and decides on `first` being set first, then on `whisper_full`'s result. It never reads `Abort::requested` before or after `whisper_full`.

- **Defect that produced it:** T-099 r1#4: a post-`full` `abort.requested()` decided "aborted"; it latched `Abort::fired`, and `ModelGuard::transcribe_within` reports `Timeout` on `fired`, so a run that finished with every callback answering "go on" but returned past the limit lost its transcript. No red run, so no F-entry.
- **What breaks if you violate it:** any clock read outside a stop callback latches `fired`, and the residency turns a finished run into `Timeout`. Deciding on `whisper_full`'s result alone is also wrong: an encoder-begin "stop" only ends the window loop, and `whisper_full` returns 0 with partial segments.
- **Where it is enforced:** `run_that_ends_without_a_stop_point_returns_its_transcript` (50 ms of audio, no callback runs, a clock that is always expired: `Ok` and 0 clock reads) and `abort_at_a_stop_point_inside_the_run_is_reported` (expired from the 2nd read, the `abort_callback` after window 1's encoder: `Err`, reads >= 2, 0 segments, `Some(Graph)`; since T-252 the stop point, not only the segment count, tells it from window 2's encoder-begin stop when `set_abort_callback` is dropped); `pre_requested_abort_returns_promptly` pins the encoder-begin stop (`Some(EncoderBegin)`, T-252), `panic_in_the_abort_poll_is_reported_aborted` a panicking poll. Mutants `docs/tasks/T-252.mutants/06` (no encoder-begin callback) and `07` (no abort callback), then `docs/tasks/T-184.mutants/01` (`set_abort_callback` dropped, the case explained above), `08`-`10` (a stop not recorded, a panic not recorded, a post-`full` read kept), Windows CI. The join of segments is pinned by `two_windows_are_joined` (the joined text of two clips must name the clip more often than the clip alone; mutant `03`, first segment only).
- **Don't:** add a "late check" of the abort after `whisper_full`; decide on `Abort::fired` from the model (a core API change, and a `requested` panic would not be latched).

### A fresh WhisperState per transcription (T-282)

- **Rule:** `WhisperModel` holds the `WhisperContext`, not a state; each `transcribe` makes its own `WhisperState` through `fresh_state`, the crate's one private constructor, and drops it at the end of the run. `load_whisper` calls `fresh_state` once as a probe (a model that cannot make a state fails at load) and drops the result.
- **Why:** whisper.cpp seeds decoder 0's `rng` only when a state is created (`whisper.cpp:3470`), and the temperature fallback samples from it, so a second run on one state continued the stream (T-252's `repeat_run_on_one_model_matches_the_first` was red, decisions #405). A fresh state gives exact repeatability and keeps the fallback.
- **Cost:** state creation is per run. Its cost for the tiny model is printed as `state-create:` by the `whisper_timing_is_printed` child: `state-create: tiny, best 8.9 ms of 5` on Windows CI run https://github.com/smykov/voicen/actions/runs/46597758895 @ d42a318b. The figure is printed, not compared. Against a dictation's run time it is immaterial, so the spare-state alternative (keep the load-time state for the first run) is not taken.
- **Don't:** keep a state across runs; build a state anywhere but `fresh_state` (it asks the `with_create_state_fault` hook, so the load probe and every run are covered).

### Test-only fault hooks and one Silero name (T-252)

- **Fault hooks:** `WhisperLoader::with_create_state_fault`, `with_full_fault`, `with_segment_fault` (`doc(hidden)`, builders taking `fn() -> bool`, default `no_fault`) make a test fail exactly one `LocalEngineFailed` path after the real call ran: `create_state` (the load probe and, since T-282, each run's state), `whisper_full` when no stop was answered, one `get_segment` read. They kill the swallow mutants of T-109 r1#1 (`failing_create_state_is_a_load_error`, `failing_full_without_a_stop_is_an_error`, `failing_segment_read_is_an_error`; catalog `docs/tasks/T-252.mutants/` 01, 08, 09). Same precedent as `with_cpu_check` and `with_threads` (#200 D2): test-only, not a setting; owner decisions #389 Q1. Don't promote one to a setting or env variable.
- **One Silero name:** `SILERO_NAME` (`doc(hidden)`, re-exported at the crate root) is what both `SpeechDetector::name` and `SpeechSpans::name` of `SileroDetector` return, so the two cannot drift (T-135 r1#1; catalog `10`); `detector_is_named_silero` and `one_load_serves_the_gate_and_the_span_port_at_once` compare against it.

## Rejected approaches

| Approach | Why rejected | Ref |
|---|---|---|
| Only the lock, engine count unmeasured | leaves the policy a guess; Silero's answer (1 thread) does not carry over | #200 |
| `--test-threads=1` as a `ci.yml` step | touches the owned windows job, and hides the production cost | T-109 analysis |
| Engine count = P (min(P, 8), the old code) | spin barrier with as many threads as CPUs stalls whenever anything else takes a CPU | #200 D1 |
| B = 4 | 3182 ms against 3078 ms at 2 threads for 30 s: no gain, one more spinning thread | #213 |
| Progress-callback counter or encoder counter for the abort test | adds a production callback only for the test; shows nothing the segment count misses | T-109 analysis |
| Stop-point record read only by the tests (T-252) | not rejected, a distinction: unlike a counter it reads `None` when a callback is removed, so a positive equality fails | T-252 |
| Counter inside the stop callbacks | disappears with them: the v3#N2 mutant would read 0 and pass | T-099 v3#N2 |
| Post-`full` `abort.requested()` as the abort decision | latches `fired` on a finished run, which the residency reports as `Timeout` | T-184 |
| Test-clock stepping (`Abort::requested` latches) | reads after the stop are not counted, so post-stop work is invisible | T-109 analysis |
| User setting or env variable for the thread count | product surface for a tuning knob | #200 D2 |

## Open

- A third ggml user next to a transcription shows the same symptom: open an rca for a process-wide ggml thread budget. The candidate is T-135 (Silero speech spans); the shell VAD gate of T-102 is not one: on the dictation path `Pipeline::process` decides and then transcribes on the session's one FIFO worker, so a decision never overlaps a transcription there, and the gate keeps `VAD_THREADS` (1) without routing it through `thread_count`. That is read from the code, not measured.
- Lock wait of a long scan (T-135 r1#2): `SileroDetector::native_segments` holds the shared `Mutex` for the whole native call, so a two-minute scan keeps other users of that detector waiting. T-252 adds the print-only `silero_lock_wait_during_a_two_minute_scan_is_printed` (a `silero-lock-wait:` line, no timing assertion: F-013, F-021; owner decisions #389 Q3 (a)). Figures (Windows CI, printed, not compared): run 46611344270 @ 87eadc8c: the 120 s scan took 0.9 s, the 3 s clip got 3 decisions meanwhile, max decision latency 908.0 ms, median 22.7 ms; run 46597758895 @ d42a318b: scan 0.5 s, max 525.3 ms, median 13.5 ms. A decision during a long scan waits up to about the scan's time, under a second on the CI runner. Scanning the final pass in shorter windows (Q3 (b)) was not chosen.
- Non-AVX2 CPUs: since T-102 `voicen.exe` itself contains the `/arch:AVX2` ggml code (decisions #198). `SileroDetector::load` refuses such a CPU before any native call, but a start of the process on one is not tested (no CI runner lacks AVX2), and #142 accepted the illegal-instruction failure only for the built-in engine. Residual risk accepted by #198; see `docs/decisions/dictation-session.md` for the `panic = "abort"` side.
