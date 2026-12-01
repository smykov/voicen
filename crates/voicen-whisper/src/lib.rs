//! Built-in engine of Voicen (T-099, decisions #12, #130, #142): implements
//! voicen-core's [`SpeechModelLoader`] and [`SpeechModel`] with whisper.cpp through
//! whisper-rs, and its [`SpeechDetector`](voicen_core::vad::SpeechDetector) with
//! whisper.cpp's Silero VAD ([`SileroDetector`], T-043).
//!
//! - CPU only (`use_gpu` off); whisper.cpp is one static build with the CPU baseline of
//!   decision #142 and the shell's C runtime (both set in `.cargo/config.toml` [env]).
//! - whisper.cpp and ggml print nothing: their log hooks are installed before the first
//!   model load, and every `print_*` parameter is off. Transcript text never reaches a log
//!   (FR-20, NFR-04); no error carries it either.
//! - Every failure is `Err(FailureReason::LocalEngineFailed)`, never a panic.
//!
//! Known cost: whisper-rs `FullParams::set_language` leaks its C string. A model keeps one
//! set of parameters per language it was asked for (at most the ~100 languages whisper
//! knows), so the leak is bounded per loaded model, not per transcription.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod silero;

pub use silero::{vad_context_params_debug, SileroDetector, SILERO_NAME};

use silero::cpu_supported;

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::num::NonZero;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::OnceLock;

use voicen_core::engine::speech_model::{Abort, SpeechModel, SpeechModelLoader};
use voicen_core::failure::FailureReason;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
    WhisperSysContext, WhisperSysState,
};

/// B of the thread policy ([`thread_count_for`], T-109 I2, decision #200 D1): the best ggml
/// thread count of one transcription. 2 by decision #213: the lowest 30 s figure of the
/// windows-latest `whisper-timing` table (ties to fewer threads). Measured on 4 vCPUs only;
/// a stronger PC stays at 2 threads.
const BEST_THREADS: usize = 2;

/// Loads a whisper model file (`ggml-*.bin`) for the CPU. Every load first asks whether
/// this CPU runs the whisper.cpp build (AVX2 baseline, decision #142; T-017): a CPU
/// without it is refused with `LocalEngineFailed` before any whisper.cpp call, instead of
/// dying with an illegal instruction.
#[derive(Debug)]
pub struct WhisperLoader {
    /// Test-only override of the policy ([`WhisperLoader::with_threads`]); `None` = policy.
    threads: Option<NonZero<usize>>,
    /// The CPU predicate asked at the start of every load: `silero::cpu_supported`
    /// except through [`WhisperLoader::with_cpu_check`].
    cpu_check: fn() -> bool,
    /// Test-only fault hooks (T-252): asked after the real whisper-rs call; `true` turns that
    /// call's result into an error. [`no_fault`] except through the `with_*_fault` builders.
    create_state_fault: fn() -> bool,
    full_fault: fn() -> bool,
    segment_fault: fn() -> bool,
}

impl Default for WhisperLoader {
    fn default() -> WhisperLoader {
        WhisperLoader {
            threads: None,
            cpu_check: cpu_supported,
            create_state_fault: no_fault,
            full_fault: no_fault,
            segment_fault: no_fault,
        }
    }
}

/// The default of every fault hook: the real call's result stands.
fn no_fault() -> bool {
    false
}

impl WhisperLoader {
    /// A loader. Silences whisper.cpp and ggml for the whole process (whisper-rs
    /// `install_logging_hooks`, once).
    pub fn new() -> WhisperLoader {
        whisper_rs::install_logging_hooks();
        WhisperLoader::default()
    }

    /// Test-only (T-017): a loader that asks `check` instead of the real CPU predicate at
    /// the start of every load (the CI runner has AVX2, so the refusal needs an injected
    /// `false`). Not a user setting. Silences whisper.cpp like [`new`].
    ///
    /// [`new`]: WhisperLoader::new
    #[doc(hidden)]
    pub fn with_cpu_check(check: fn() -> bool) -> WhisperLoader {
        whisper_rs::install_logging_hooks();
        WhisperLoader {
            cpu_check: check,
            ..WhisperLoader::default()
        }
    }

    /// Test-only (T-109, decision #200 D2): a loader whose models use `threads` ggml threads
    /// instead of the policy's count. Not a user setting. Silences whisper.cpp like [`new`].
    ///
    /// [`new`]: WhisperLoader::new
    #[doc(hidden)]
    pub fn with_threads(threads: NonZero<usize>) -> WhisperLoader {
        whisper_rs::install_logging_hooks();
        WhisperLoader {
            threads: Some(threads),
            ..WhisperLoader::default()
        }
    }

    /// Test-only (T-252, T-282): asked after every real `create_state` (the load's probe and
    /// each `transcribe`'s state, through `fresh_state`); `true` replaces its result by an
    /// error (`LocalEngineFailed`). Not a user setting.
    #[doc(hidden)]
    pub fn with_create_state_fault(self, fault: fn() -> bool) -> WhisperLoader {
        WhisperLoader {
            create_state_fault: fault,
            ..self
        }
    }

    /// Test-only (T-252): the loaded models' `transcribe` asks `fault` after the real `full`
    /// whenever no stop was answered; `true` replaces its result by an error
    /// (`LocalEngineFailed`). Not a user setting.
    #[doc(hidden)]
    pub fn with_full_fault(self, fault: fn() -> bool) -> WhisperLoader {
        WhisperLoader {
            full_fault: fault,
            ..self
        }
    }

    /// Test-only (T-252): the loaded models' `transcribe` asks `fault` after each real
    /// `get_segment`; `true` makes that read an error (`LocalEngineFailed`). Not a user setting.
    #[doc(hidden)]
    pub fn with_segment_fault(self, fault: fn() -> bool) -> WhisperLoader {
        WhisperLoader {
            segment_fault: fault,
            ..self
        }
    }

    /// Test-only (T-109): the concrete load behind [`SpeechModelLoader::load`] (the one load
    /// path), so a test can read [`WhisperModel`]'s thread and segment counts.
    #[doc(hidden)]
    pub fn load_whisper(&self, path: &Path) -> Result<WhisperModel, FailureReason> {
        // First, before any whisper.cpp call (decision #142): a CPU without the build's
        // baseline would die with an illegal instruction in the load.
        if !(self.cpu_check)() {
            return Err(FailureReason::LocalEngineFailed);
        }
        // Also here: a loader built through `Default` has not installed the hooks.
        whisper_rs::install_logging_hooks();
        let threads = match self.threads {
            None => thread_count(),
            Some(n) => c_int::try_from(n.get()).unwrap_or(c_int::MAX),
        };
        let mut params = WhisperContextParameters::new();
        params.use_gpu(false);
        let context = WhisperContext::new_with_params(path, params)
            .map_err(|_| FailureReason::LocalEngineFailed)?;
        // Probe (T-282): a model that cannot make a state fails here, at load; the state is
        // dropped at once, every `transcribe` makes its own.
        drop(fresh_state(&context, self.create_state_fault)?);
        Ok(WhisperModel {
            context,
            threads,
            params: HashMap::new(),
            last_segments: 0,
            last_stop: None,
            create_state_fault: self.create_state_fault,
            full_fault: self.full_fault,
            segment_fault: self.segment_fault,
        })
    }
}

/// The crate's only maker of a [`WhisperState`] (T-282): the load's probe and each
/// `transcribe`'s state. A new state carries whisper.cpp's freshly seeded decoder rng
/// (`whisper_init_state`), so no `whisper_full` runs on a state an earlier one touched.
/// `fault` (test-only, T-252) is asked after the real `create_state`; `true` turns its result
/// into an error. Every failure is `LocalEngineFailed`.
fn fresh_state(
    context: &WhisperContext,
    fault: fn() -> bool,
) -> Result<WhisperState, FailureReason> {
    let state = context.create_state().map_err(drop);
    let state = if fault() { Err(()) } else { state };
    state.map_err(|_| FailureReason::LocalEngineFailed)
}

impl SpeechModelLoader for WhisperLoader {
    /// [`WhisperLoader::load_whisper`], the one load path (its CPU check comes first).
    fn load(&self, path: &Path) -> Result<Box<dyn SpeechModel>, FailureReason> {
        Ok(Box::new(self.load_whisper(path)?))
    }
}

/// A loaded whisper model: its context, from which each `transcribe` makes a fresh decoding
/// state through [`fresh_state`] (T-282); no state outlives a run.
pub struct WhisperModel {
    context: WhisperContext,
    threads: c_int,
    /// Parameters per language: `None` = auto-detect, `Some(code)` = whisper's code for it.
    params: HashMap<Option<&'static str>, FullParams<'static, 'static>>,
    /// whisper.cpp's segment count of the last `transcribe` (0 before the first, and after
    /// a run that ended before `whisper_full` or was stopped before its first window).
    last_segments: usize,
    /// The first stop point that answered "stop" in the last `transcribe` (`None` before the
    /// first, and after a run no stop point stopped).
    last_stop: Option<StopPoint>,
    /// Test-only fault hooks carried from the loader ([`WhisperLoader::with_create_state_fault`],
    /// [`WhisperLoader::with_full_fault`], [`WhisperLoader::with_segment_fault`]).
    create_state_fault: fn() -> bool,
    full_fault: fn() -> bool,
    segment_fault: fn() -> bool,
}

/// Where whisper.cpp asked whether to stop (T-252, T-109 r1#7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopPoint {
    /// whisper.cpp's encoder-begin callback, before a window's encode.
    EncoderBegin,
    /// ggml's abort callback, polled while a graph computes.
    Graph,
}

impl std::fmt::Debug for WhisperModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhisperModel")
            .field("threads", &self.threads)
            .finish_non_exhaustive()
    }
}

impl WhisperModel {
    /// Test-only measurement hook (T-282): creates one whisper state from this model's
    /// context, exactly as `transcribe` does, and drops it.
    #[doc(hidden)]
    pub fn probe_state(&self) -> Result<(), FailureReason> {
        drop(fresh_state(&self.context, self.create_state_fault)?);
        Ok(())
    }

    /// Test-only (T-109): the ggml thread count this model computes with.
    #[doc(hidden)]
    pub fn threads(&self) -> usize {
        usize::try_from(self.threads).unwrap_or(1)
    }

    /// Test-only (T-109 I3): whisper.cpp's segment count (`whisper_full_n_segments`) of the
    /// last [`SpeechModel::transcribe`], on every path (success, error and abort); 0 when
    /// that run never reached `whisper_full` or was stopped before its first window.
    #[doc(hidden)]
    pub fn last_segment_count(&self) -> usize {
        self.last_segments
    }

    /// Test-only (T-252): the first stop point that answered "stop" in the last
    /// [`SpeechModel::transcribe`]; `None` when no stop point stopped it (also when that run
    /// ended before `whisper_full`).
    #[doc(hidden)]
    pub fn last_stop_point(&self) -> Option<StopPoint> {
        self.last_stop
    }

    /// The parameters for `language`, built on first use.
    fn params_for(
        &mut self,
        language: Option<&str>,
    ) -> Result<FullParams<'static, 'static>, FailureReason> {
        // whisper's own code for the language: a static string of whisper.cpp's table.
        let code: Option<&'static str> = match language {
            None => None,
            Some(asked) => {
                // whisper-rs panics on a NUL byte in `get_lang_id`.
                if asked.contains('\0') {
                    return Err(FailureReason::LocalEngineFailed);
                }
                let id = whisper_rs::get_lang_id(asked).ok_or(FailureReason::LocalEngineFailed)?;
                Some(whisper_rs::get_lang_str(id).ok_or(FailureReason::LocalEngineFailed)?)
            }
        };
        if let Some(p) = self.params.get(&code) {
            return Ok(p.clone());
        }
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(self.threads);
        p.set_print_special(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        // Each dictation stands alone: no text of the previous one is fed back as a prompt.
        p.set_no_context(true);
        // None: a null language makes whisper.cpp detect it and transcribe in it (whisper-rs
        // `set_detect_language` would only detect). Some: leaked once (see the crate doc).
        p.set_language(code);
        self.params.insert(code, p.clone());
        Ok(p)
    }
}

impl SpeechModel for WhisperModel {
    fn transcribe(
        &mut self,
        pcm: &[f32],
        language: Option<&str>,
        abort: &Abort,
    ) -> Result<String, FailureReason> {
        self.last_stop = None;
        self.last_segments = 0;
        // whisper-rs passes the length as a C int; an empty slice is refused there.
        if pcm.is_empty() || c_int::try_from(pcm.len()).is_err() {
            return Err(FailureReason::LocalEngineFailed);
        }
        let mut params = self.params_for(language)?;
        // T-184: this run's stop latch. Only the stop callbacks read `abort`, and they record
        // their stop point in `first` on every "stop" they answer (the first one wins, T-252);
        // the result is decided on it, never on a clock read after `full` (that read would
        // latch `Abort::fired` on a finished run).
        let stop = StopRecord {
            abort,
            first: OnceLock::new(),
        };
        let user_data = &stop as *const StopRecord<'_> as *mut c_void;
        // SAFETY: both callbacks only read the `StopRecord` behind `user_data`, which outlives
        // the synchronous `full` call below that is the only user of `params`; `StopRecord`
        // is `Sync` (`&Abort` and an atomic), so ggml's compute threads may call
        // `abort_requested` concurrently.
        unsafe {
            params.set_abort_callback(Some(abort_requested));
            params.set_abort_callback_user_data(user_data);
            params.set_start_encoder_callback(Some(encoder_may_start));
            params.set_start_encoder_callback_user_data(user_data);
        }
        // T-282: this run's own state, dropped at the end of the run (decoder 0's rng is seeded
        // only when a state is made). A failure leaves the figures reset above (0, None).
        let mut state = fresh_state(&self.context, self.create_state_fault)?;
        let ran = state.full(params, pcm);
        // Recorded before any early return: the abort and error paths count too (T-109 I3).
        self.last_segments = usize::try_from(state.full_n_segments()).unwrap_or(0);
        self.last_stop = stop.first.get().copied();
        if self.last_stop.is_some() {
            // A callback answered "stop": `Abort::fired` is set, and the engine reports
            // Timeout (decision #133). whisper.cpp may still have returned 0 (an encoder-begin
            // stop only ends the window loop), so this is decided before `ran`.
            return Err(FailureReason::LocalEngineFailed);
        }
        // Test-only fault (T-252): asked after the real `full`, only when no stop was answered.
        let ran = if (self.full_fault)() {
            Err(())
        } else {
            ran.map(drop).map_err(drop)
        };
        ran.map_err(|_| FailureReason::LocalEngineFailed)?;
        let mut text = String::new();
        for i in 0..state.full_n_segments() {
            let segment = state.get_segment(i);
            // Test-only fault (T-252): asked once per read, after the real call.
            let segment = if (self.segment_fault)() {
                None
            } else {
                segment
            };
            let segment = segment.ok_or(FailureReason::LocalEngineFailed)?;
            let part = segment
                .to_str_lossy()
                .map_err(|_| FailureReason::LocalEngineFailed)?;
            text.push_str(&part);
        }
        Ok(text.trim().to_owned())
    }
}

/// The engine's ggml thread policy (T-109 I2, decision #200 D1), its single source:
/// `max(1, min(B, P - 1))` for `parallelism` P, B = [`BEST_THREADS`]. Below P whenever
/// P > 1 (ggml's barrier spins, so a thread per CPU stalls whenever anything else needs a
/// core) and at least 1. Public only for the tests.
#[doc(hidden)]
pub fn thread_count_for(parallelism: usize) -> usize {
    BEST_THREADS.min(parallelism.saturating_sub(1)).max(1)
}

/// [`thread_count_for`] on this machine's available parallelism (1 when the OS does not say).
fn thread_count() -> c_int {
    let p = std::thread::available_parallelism().map_or(1, |n| n.get());
    c_int::try_from(thread_count_for(p)).unwrap_or(1)
}

/// One transcription's stop record (T-184): the `Abort` the stop callbacks poll, and the first
/// stop point that answered "stop" during this run (T-252); set = the run was stopped.
struct StopRecord<'a> {
    abort: &'a Abort,
    first: OnceLock<StopPoint>,
}

/// Whether `user_data` (a `&StopRecord`) asks to stop at stop point `at`; a panic counts as a
/// stop. Every "stop" is recorded in the record before it is answered (only the first stop
/// point is kept), so `transcribe` sees it.
fn requested(user_data: *mut c_void, at: StopPoint) -> bool {
    // SAFETY: `transcribe` sets `user_data` to a `&StopRecord` that lives through `full`.
    let Some(stop) = (unsafe { (user_data as *const StopRecord<'_>).as_ref() }) else {
        return true;
    };
    let answer = catch_unwind(AssertUnwindSafe(|| stop.abort.requested())).unwrap_or(true);
    if answer {
        // The first stop point wins; a later one finds the record already set.
        let _ = stop.first.set(at);
    }
    answer
}

/// ggml's abort callback: true stops the running graph. whisper.cpp checks it only after the
/// encoder graph, so [`encoder_may_start`] stops a transcription before the next encode.
unsafe extern "C" fn abort_requested(user_data: *mut c_void) -> bool {
    requested(user_data, StopPoint::Graph)
}

/// whisper.cpp's encoder-begin callback: false ends `whisper_full` before the next window.
unsafe extern "C" fn encoder_may_start(
    _ctx: *mut WhisperSysContext,
    _state: *mut WhisperSysState,
    user_data: *mut c_void,
) -> bool {
    !requested(user_data, StopPoint::EncoderBegin)
}
