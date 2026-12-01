//! T-099 (spec 002 T023, T026; decisions #12, #130, #142): `voicen_whisper::WhisperLoader`
//! on the real `tiny` model. Runs in the Windows CI job only (whisper.cpp builds there,
//! decisions #12), in `cargo test --workspace --exclude voicen`.
//!
//! Contract these tests pin (from the T-099 analysis):
//! - `WhisperLoader::new()` builds the loader; it implements `SpeechModelLoader`.
//! - The model: `VOICEN_WHISPER_TEST_MODELS_DIR` names a `ModelStore` directory that the CI
//!   fetch step filled through `local_models::download::Downloader` before this step (no
//!   network here: the loader reads a path, the test reads the store). A missing variable or
//!   model is red, never a skip. The cached file must carry the catalog's pinned SHA-256
//!   (invariant 5).
//! - Clip: `crates/voicen-core/assets/connection-test-speech.s16le`, about 1 s of 16 kHz
//!   s16le English speech ("speech bubble", CC0, licenses/manual.json).
//! - A load or transcription failure is `Err(FailureReason::LocalEngineFailed)`, never a
//!   panic (invariant 2); an `Abort` that is requested stops `whisper_full` (invariant 2).
//! - Nothing of whisper.cpp / ggml reaches stdout or stderr (invariant 1): checked in a child
//!   process, so its first load is the process's first load.
//! - Direct normal dependencies are exactly voicen-core and whisper-rs with default features
//!   (invariant 1).
//!
//! T-109 additions:
//! - I1: one file-level lock ([`serial`]) so at most one whisper.cpp computation runs at a
//!   time in this process (ggml's barrier is a pure spin; parallel models oversubscribe the
//!   runner). Held first by every test that loads a model, and by the parent of a child
//!   process for the child's whole run.
//! - I2: the engine's thread count comes from one policy function; the properties below hold
//!   for any measured best count.
//! - I3: the abort guarantee is asserted in units of whisper.cpp work (segments), never in
//!   time (F-013, F-021). Durations and thread timings are printed, never compared.
//!
//! New test-only surface the engine must provide (all `#[doc(hidden)]`, decision #200 D2):
//! `WhisperLoader::with_threads(NonZero<usize>) -> WhisperLoader`,
//! `WhisperLoader::load_whisper(&self, &Path) -> Result<WhisperModel, FailureReason>`,
//! `WhisperModel::threads(&self) -> usize`, `WhisperModel::last_segment_count(&self) -> usize`,
//! `voicen_whisper::thread_count_for(parallelism: usize) -> usize`.
//!
//! FR-20 / NFR-04: no assertion message carries a transcript; only lengths and booleans.

use std::fs;
use std::io::Read;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use voicen_core::clock::{MonotonicClock, SystemMonotonic};
use voicen_core::engine::speech_model::{Abort, SpeechModel, SpeechModelLoader};
use voicen_core::failure::FailureReason;
use voicen_core::local_models::catalog::{ModelId, MODELS};
use voicen_core::local_models::store::ModelStore;
use voicen_whisper::{thread_count_for, StopPoint, WhisperLoader, WhisperModel};

/// The ModelStore directory the CI fetch step filled (contract above).
const MODELS_DIR_VAR: &str = "VOICEN_WHISPER_TEST_MODELS_DIR";
/// Set by `whisper_and_ggml_print_nothing` for its child run of `quiet_child_run`.
const QUIET_CHILD_VAR: &str = "VOICEN_WHISPER_QUIET_CHILD";
/// Set by `whisper_timing_is_printed` for its child run of `whisper_timing_child_run`.
const TIMING_CHILD_VAR: &str = "VOICEN_WHISPER_TIMING_CHILD";
/// Set by `default_loader_prints_nothing` for its child run of `quiet_default_child_run`.
const QUIET_DEFAULT_CHILD_VAR: &str = "VOICEN_WHISPER_QUIET_DEFAULT_CHILD";

/// I1 (T-109): the one lock of this file. A test that loads a model takes it first and keeps
/// it to its end; the parent of a child process keeps it across the child's whole run.
static MODEL_LOCK: Mutex<()> = Mutex::new(());

/// Takes [`MODEL_LOCK`]. A test that panicked while holding it poisons the mutex; the guard
/// is recovered, so one red test does not turn every later one red.
fn serial() -> MutexGuard<'static, ()> {
    MODEL_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

const CLIP_S16LE: &[u8] = include_bytes!("../../voicen-core/assets/connection-test-speech.s16le");
const SAMPLE_RATE: usize = 16_000;

/// The clip as 16 kHz mono f32 in [-1, 1].
fn clip() -> Vec<f32> {
    assert_eq!(CLIP_S16LE.len() % 2, 0, "clip is not whole s16le samples");
    CLIP_S16LE
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
        .collect()
}

/// `seconds` of audio: the clip, then silence, repeated every 2 s.
fn long_audio(seconds: usize) -> Vec<f32> {
    let clip = clip();
    let period = 2 * SAMPLE_RATE;
    assert!(clip.len() < period, "clip longer than its 2 s period");
    let mut out = vec![0.0f32; seconds * SAMPLE_RATE];
    for start in (0..out.len()).step_by(period) {
        let end = (start + clip.len()).min(out.len());
        out[start..end].copy_from_slice(&clip[..end - start]);
    }
    out
}

/// The cached tiny model from the store, checked against the pinned catalog hash.
fn tiny_path() -> PathBuf {
    let dir = std::env::var_os(MODELS_DIR_VAR).unwrap_or_else(|| {
        panic!("{MODELS_DIR_VAR} is not set: the CI fetch step must fill a ModelStore before this test")
    });
    let store = ModelStore::new(PathBuf::from(dir), MODELS);
    store
        .path_if_downloaded(ModelId::Tiny)
        .unwrap_or_else(|| panic!("the store in {MODELS_DIR_VAR} has no downloaded tiny model"))
}

fn tiny_sha256() -> &'static str {
    MODELS
        .iter()
        .find(|m| m.id == ModelId::Tiny)
        .map(|m| m.sha256)
        .expect("catalog has tiny")
}

fn sha256_hex(path: &Path) -> String {
    let mut f = fs::File::open(path).expect("open model");
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).expect("read model");
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// An abort hook that never fires within a test run.
fn no_abort() -> Abort {
    Abort::new(
        Arc::new(SystemMonotonic),
        SystemMonotonic.now(),
        Duration::from_secs(3600),
    )
}

fn load_tiny() -> Box<dyn SpeechModel> {
    match WhisperLoader::new().load(&tiny_path()) {
        Ok(m) => m,
        Err(e) => panic!("loading the cached tiny model failed: {e:?}"),
    }
}

/// Whether the transcript names the clip; never prints it.
fn names_the_clip(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("speech") || t.contains("bubble")
}

fn assert_transcribes_clip(language: Option<&str>) {
    let _serial = serial();
    let mut model = load_tiny();
    let text = match model.transcribe(&clip(), language, &no_abort()) {
        Ok(t) => t,
        Err(e) => panic!("transcribe (language {language:?}) failed: {e:?}"),
    };
    assert!(
        !text.trim().is_empty(),
        "transcript (language {language:?}) is empty"
    );
    assert!(
        names_the_clip(&text),
        "transcript (language {language:?}, {} chars) contains neither 'speech' nor 'bubble'",
        text.chars().count()
    );
}

/// A temp directory removed on drop (best effort).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let p =
            std::env::temp_dir().join(format!("voicen-whisper-t099-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The first half of the tiny model: a valid `lmgg` header, tensors cut off.
fn write_truncated_tiny(dir: &Path) -> PathBuf {
    let full = fs::read(tiny_path()).expect("read tiny");
    assert!(
        full.starts_with(b"lmgg"),
        "cached tiny does not start with the ggml magic"
    );
    let cut = dir.join("ggml-tiny.bin");
    fs::write(&cut, &full[..full.len() / 2]).expect("write truncated tiny");
    cut
}

fn assert_load_fails(path: &Path, what: &str) {
    match WhisperLoader::new().load(path) {
        Ok(_) => panic!("{what}: load returned a model"),
        Err(e) => assert_eq!(
            e,
            FailureReason::LocalEngineFailed,
            "{what}: wrong failure reason"
        ),
    }
}

// ---- invariant 5: the model under test ------------------------------------------------

#[test]
fn cached_tiny_model_is_the_pinned_catalog_file() {
    let path = tiny_path();
    assert_eq!(
        sha256_hex(&path),
        tiny_sha256(),
        "the cached tiny model is not the catalog's pinned file"
    );
}

// ---- Acceptance 1: the bundled clip is transcribed without network --------------------

#[test]
fn clip_is_transcribed_with_fixed_language_en() {
    assert_transcribes_clip(Some("en"));
}

#[test]
fn clip_is_transcribed_with_auto_detect() {
    assert_transcribes_clip(None);
}

/// A loader that returns a fixed text would pass the two tests above.
#[test]
fn silence_is_not_transcribed_as_the_clip() {
    let _serial = serial();
    let mut model = load_tiny();
    let silence = vec![0.0f32; SAMPLE_RATE];
    let text = match model.transcribe(&silence, Some("en"), &no_abort()) {
        Ok(t) => t,
        Err(e) => panic!("transcribing 1 s of silence failed: {e:?}"),
    };
    assert!(
        !names_the_clip(&text),
        "1 s of silence was transcribed as the clip ({} chars)",
        text.chars().count()
    );
}

/// One loaded model serves more than one transcription (the residency keeps it, #133).
#[test]
fn one_model_transcribes_twice() {
    let _serial = serial();
    let mut model = load_tiny();
    for round in 0..2 {
        let text = match model.transcribe(&clip(), Some("en"), &no_abort()) {
            Ok(t) => t,
            Err(e) => panic!("transcription {round} failed: {e:?}"),
        };
        assert!(
            names_the_clip(&text),
            "transcription {round} does not name the clip"
        );
    }
}

// ---- Acceptance 3 / invariant 2: failure branches are errors, not panics -------------

#[test]
fn missing_model_path_is_a_load_error() {
    let dir = TempDir::new("missing");
    assert_load_fails(&dir.0.join("ggml-tiny.bin"), "missing path");
}

#[test]
fn truncated_model_is_a_load_error() {
    let dir = TempDir::new("truncated");
    let cut = write_truncated_tiny(&dir.0);
    assert_load_fails(&cut, "truncated tiny (valid magic, tensors cut off)");
}

/// A concrete model with an explicit ggml thread count (test-only loader).
fn load_tiny_with_threads(threads: usize) -> WhisperModel {
    let n = NonZero::new(threads).expect("thread count is not zero");
    match WhisperLoader::with_threads(n).load_whisper(&tiny_path()) {
        Ok(m) => m,
        Err(e) => panic!("loading the cached tiny model ({threads} threads) failed: {e:?}"),
    }
}

/// I3 (T-109, Acceptance 5, replaces the wall-clock ratio of T-099): an `Abort` that is
/// already requested leaves whisper.cpp's segment count of that run at 0, while the same
/// audio unaborted on the same model leaves more than 0. `whisper_full` clears its result
/// at the start of a run and asks the encoder-begin callback before the first window, so
/// with both stop callbacks removed the aborted run computes on and leaves segments > 0
/// (not the baseline's count: run 40175631024 left 12 against 24).
///
/// Not covered by design: the mel spectrogram of the whole input is computed before any
/// callback runs, so it cannot be aborted and is not what this asserts. Durations are
/// printed, never compared (F-013, F-021).
#[test]
fn pre_requested_abort_returns_promptly() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let audio = long_audio(60);

    let t0 = Instant::now();
    let full = model.transcribe(&audio, Some("en"), &no_abort());
    let baseline = t0.elapsed();
    assert!(
        full.is_ok(),
        "the unaborted 60 s baseline failed: {:?}",
        full.err()
    );
    let baseline_segments = model.last_segment_count();
    assert_eq!(
        model.last_stop_point(),
        None,
        "the unaborted baseline answered a stop point"
    );
    assert!(
        baseline_segments > 0,
        "the unaborted 60 s run left no segments: the abort assertion below would prove nothing"
    );

    // Limit zero: the first `requested()` is true and latches.
    let abort = Abort::new(
        Arc::new(SystemMonotonic),
        SystemMonotonic.now(),
        Duration::ZERO,
    );
    let t1 = Instant::now();
    let aborted = model.transcribe(&audio, Some("en"), &abort);
    let aborted_for = t1.elapsed();
    assert_eq!(
        aborted.err(),
        Some(FailureReason::LocalEngineFailed),
        "an aborted transcription must be a LocalEngineFailed (decision #133)"
    );
    assert_eq!(
        model.last_segment_count(),
        0,
        "the aborted run left segments (baseline {baseline_segments}): whisper_full was not stopped"
    );
    // T-252 (T-109 r1#7): the first stop answered is the encoder-begin callback. Removing only
    // `encoder_may_start` still ends in Err with 0 segments (the abort callback stops the
    // first encode), so only this record tells the two callbacks apart. It is a positive
    // equality on which callback answered first, not "at most N polls" inside the callbacks
    // (the rejected row "Counter inside the stop callbacks" of builtin-engine.md, where a
    // removed callback reads 0 and passes): a removed callback leaves `Graph` here.
    assert_eq!(
        model.last_stop_point(),
        Some(StopPoint::EncoderBegin),
        "the pre-requested abort was not answered by the encoder-begin callback"
    );
    eprintln!("abort-test: baseline {baseline:?}, aborted {aborted_for:?} (printed, not compared)");
}

// ---- T-184: abort decided by the stop callbacks, not by a clock read after `full` ------

/// A monotonic clock that counts its reads and answers "expired" (an hour past `base`) from
/// the `expired_from`-th read on (1-based), `base` before.
struct CountingClock {
    base: Instant,
    reads: AtomicUsize,
    expired_from: usize,
}

impl CountingClock {
    fn new(expired_from: usize) -> Arc<CountingClock> {
        Arc::new(CountingClock {
            base: SystemMonotonic.now(),
            reads: AtomicUsize::new(0),
            expired_from,
        })
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    /// An `Abort` with a 1 s limit over this clock.
    fn abort(self: &Arc<Self>) -> Abort {
        Abort::new(self.clone(), self.base, Duration::from_secs(1))
    }
}

impl MonotonicClock for CountingClock {
    fn now(&self) -> Instant {
        let n = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        if n >= self.expired_from {
            self.base + Duration::from_secs(3600)
        } else {
            self.base
        }
    }
}

/// T-184 Acceptance 1 and the failure branch's first half (T-099 r1#4): a run that reaches
/// no stop point returns its transcript. 800 samples (50 ms) make a 4-frame mel, which
/// whisper.cpp 1.8.3 refuses with "input is too short" and 0 before any callback; the
/// language is fixed, so no detection pass either. The clock answers "expired" on every read,
/// so the only way to see it is a read outside a stop callback. Asserts the result (Ok, the
/// residency's `fired` latch stays false because the clock was never read).
///
/// Red now: `Err(LocalEngineFailed)` and 1 read (the `abort.requested()` after `full`).
/// Bite: any `abort.requested()` or clock read after `full` (catalog 10).
#[test]
fn run_that_ends_without_a_stop_point_returns_its_transcript() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let clock = CountingClock::new(1);
    let abort = clock.abort();
    let audio: Vec<f32> = clip().into_iter().take(800).collect();
    assert_eq!(audio.len(), 800);

    let result = model.transcribe(&audio, Some("en"), &abort);

    assert!(
        result.is_ok(),
        "a run with no stop point was reported aborted: {:?}",
        result.err()
    );
    assert_eq!(
        clock.reads(),
        0,
        "the clock was read outside a stop callback: the residency would report Timeout"
    );
}

/// T-184 Acceptance (failure branch, second half): an abort answered at a stop point inside
/// the run (the clock expires from its 2nd read, after the first encoder graph) is still an
/// error, the clock was read at least twice, and no segment exists: read 2 is the
/// `abort_callback` after window 1's encoder graphs, so `whisper_full` fails (-6) before any
/// decode. Without that callback (catalog 01) window 1 is decoded and only window 2's
/// encoder-begin stops, so the segment count tells the two apart. Guard for the other side
/// of the invariant. Green on the current code too; bites with catalog 01 (no abort
/// callback) and 08 (a stop is not recorded).
#[test]
fn abort_at_a_stop_point_inside_the_run_is_reported() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let clock = CountingClock::new(2);
    let abort = clock.abort();

    let result = model.transcribe(&long_audio(60), Some("en"), &abort);

    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a run stopped at a stop point must be an error (decision #133)"
    );
    assert!(
        clock.reads() >= 2,
        "the clock was read {} time(s): the stop did not come from a callback",
        clock.reads()
    );
    assert_eq!(
        model.last_segment_count(),
        0,
        "window 1 was decoded: the stop did not come from the abort callback after its encoder"
    );
    // T-252 (T-109 r1#7): read 2 is the abort callback after window 1's encoder graphs. Same
    // positive equality as in `pre_requested_abort_returns_promptly`, not a poll counter:
    // removing only `abort_requested` leaves `EncoderBegin` (window 2's encoder-begin).
    assert_eq!(
        model.last_stop_point(),
        Some(StopPoint::Graph),
        "the stop did not come from the abort callback (graph)"
    );
}

/// A monotonic clock whose every read panics: a broken abort hook.
struct PanickingClock;

impl MonotonicClock for PanickingClock {
    fn now(&self) -> Instant {
        panic!("test clock: no reading")
    }
}

/// T-184 failure branch (added by the developer for the stop latch): a panic inside the
/// abort poll counts as "stop" and is reported as one. The first poll is whisper.cpp's
/// encoder-begin callback, whose "stop" only ends the window loop (`whisper_full` returns 0),
/// so only the run's stop record can turn it into an error.
/// Bite: a panic answered "stop" but not recorded (catalog 09).
#[test]
fn panic_in_the_abort_poll_is_reported_aborted() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let abort = Abort::new(
        Arc::new(PanickingClock),
        SystemMonotonic.now(),
        Duration::from_secs(1),
    );

    let result = model.transcribe(&long_audio(60), Some("en"), &abort);

    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a run stopped by a panicking abort poll must be an error"
    );
    assert_eq!(
        model.last_segment_count(),
        0,
        "the panicking poll did not stop whisper_full before its first window"
    );
}

// ---- T-184 (T-099 v3#N3): model test gaps ----------------------------------------------

fn mentions(text: &str) -> usize {
    let t = text.to_lowercase();
    t.matches("speech").count() + t.matches("bubble").count()
}

/// Two windows of 30 s: the clip at 0 s and at 30.5 s of 33 s of audio. The transcript joins
/// the segments of both: whisper.cpp left at least 2 segments, and the text names the clip
/// more often than the same model's transcript of the clip alone does. `mentions` counts two
/// words ("speech", "bubble"), so one clip already scores 2 and a bare `>= 2` passes on the
/// first segment alone; the single-clip baseline (same model, same language) makes the bound
/// "more than one clip's content" without fixing the wording tiny chooses.
/// Bite: join only the first (or last) segment in `transcribe` (catalog 03).
#[test]
fn two_windows_are_joined() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let clip = clip();
    let single = match model.transcribe(&clip, Some("en"), &no_abort()) {
        Ok(t) => t,
        Err(e) => panic!("transcribing the clip alone failed: {e:?}"),
    };
    let one_clip = mentions(&single);
    assert!(one_clip >= 1, "the clip alone names the clip 0 times");
    let mut audio = vec![0.0f32; 33 * SAMPLE_RATE];
    for start in [0, SAMPLE_RATE * 61 / 2] {
        audio[start..start + clip.len()].copy_from_slice(&clip);
    }
    let text = match model.transcribe(&audio, Some("en"), &no_abort()) {
        Ok(t) => t,
        Err(e) => panic!("transcribing 33 s failed: {e:?}"),
    };
    assert!(
        model.last_segment_count() >= 2,
        "whisper.cpp left {} segment(s) for two clips in two windows",
        model.last_segment_count()
    );
    assert!(
        mentions(&text) > one_clip,
        "the transcript ({} chars) names the clip {} time(s), the clip alone {one_clip}",
        text.chars().count(),
        mentions(&text)
    );
}

/// A non-English fixed language is accepted and decoded: `Ok` and segments > 0 (the text is
/// not compared: tiny translates English speech into German unreliably). Bite: refuse every
/// code but "en". Per-language parameter caching stays unobserved.
#[test]
fn clip_is_transcribed_with_fixed_language_de() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let result = model.transcribe(&clip(), Some("de"), &no_abort());
    assert!(
        result.is_ok(),
        "transcribe with language de failed: {:?}",
        result.err()
    );
    assert!(
        model.last_segment_count() > 0,
        "language de left no segments"
    );
}

/// No special token reaches the text: whisper.cpp prints tokens >= eot (`[_BEG_]`, `[_TT_n]`,
/// `<|...|>`) into segment text when `print_special` is on. Bite: `set_print_special(true)`.
#[test]
fn transcript_holds_no_special_tokens() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    for language in [Some("en"), None] {
        let text = match model.transcribe(&clip(), language, &no_abort()) {
            Ok(t) => t,
            Err(e) => panic!("transcribe (language {language:?}) failed: {e:?}"),
        };
        assert!(
            !text.is_empty(),
            "empty transcript (language {language:?}): the token check proves nothing"
        );
        assert!(
            !text.contains("[_") && !text.contains("<|"),
            "transcript (language {language:?}) holds a special token"
        );
    }
}

// ---- T-252 (T-109 r1#1, r1#5): error sites of transcribe and load, one run repeated -----

/// Test-side one-shot fault counters (F-024): each hook fails exactly the n-th call of its
/// kind and nothing else, so a later call cannot re-raise the error and hide a swallow at the
/// origin. Reset at the start of the test that uses them (under `serial()`).
static CREATE_CALLS: AtomicUsize = AtomicUsize::new(0);
static FULL_CALLS: AtomicUsize = AtomicUsize::new(0);
static SEGMENT_CALLS: AtomicUsize = AtomicUsize::new(0);

/// `create_state` fault: fails the 1st call.
fn fail_first_create_state() -> bool {
    CREATE_CALLS.fetch_add(1, Ordering::SeqCst) == 0
}

/// `create_state` fault (T-282): fails exactly the 2nd call of the process-wide count; the
/// load is the 1st (its probe), the first `transcribe`'s state the 2nd.
fn fail_second_create_state() -> bool {
    CREATE_CALLS.fetch_add(1, Ordering::SeqCst) == 1
}

/// `whisper_full` fault: consulted after the real `full` has run and no stop was answered;
/// `true` replaces its result by an error. Fails the 1st call.
fn fail_first_full() -> bool {
    FULL_CALLS.fetch_add(1, Ordering::SeqCst) == 0
}

/// `get_segment` fault: fails exactly the 2nd read of the process-wide count.
fn fail_second_segment_read() -> bool {
    SEGMENT_CALLS.fetch_add(1, Ordering::SeqCst) == 1
}

/// T-109 r1#1: a language whisper does not know is an engine failure, not auto-detect.
/// Bite: map an unknown language to `None` (Ok), or `.ok_or(..)?` turned into a default.
#[test]
fn unknown_language_is_an_engine_failure() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let result = model.transcribe(&clip(), Some("xx"), &no_abort());
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "an unknown language must be LocalEngineFailed"
    );
}

/// T-109 r1#1: a NUL byte in the language is an error; whisper-rs `get_lang_id` would panic.
/// Bite: remove the NUL guard in `params_for` (red as a panic).
#[test]
fn nul_language_is_an_engine_failure() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    let result = model.transcribe(&clip(), Some("e\0n"), &no_abort());
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a language with a NUL must be LocalEngineFailed"
    );
}

/// T-109 r1#1: empty audio is an error and resets the segment count of the run before.
/// whisper-rs `full` refuses empty input itself (`NoSamples`), so the `Err` alone does not
/// bite on the guard; the reset to 0 after a good run does (bite: remove the guard together
/// with its `last_segments = 0` line, or the line alone).
#[test]
fn empty_audio_is_an_engine_failure_and_resets_the_segment_count() {
    let _serial = serial();
    let mut model = load_tiny_with_threads(1);
    assert!(
        model.transcribe(&clip(), Some("en"), &no_abort()).is_ok(),
        "the good run before the empty one failed"
    );
    assert!(
        model.last_segment_count() > 0,
        "the good run left no segments: the reset below would prove nothing"
    );
    let result = model.transcribe(&[], Some("en"), &no_abort());
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "empty audio must be LocalEngineFailed"
    );
    assert_eq!(
        model.last_segment_count(),
        0,
        "the segment count of the run before survived the empty run"
    );
}

/// T-109 r1#1: a failing `create_state` is a load error. The hook fails the 1st call only.
/// Bite: swallow the error at `create_state` in `load_whisper`.
#[test]
fn failing_create_state_is_a_load_error() {
    let _serial = serial();
    CREATE_CALLS.store(0, Ordering::SeqCst);
    let loader = WhisperLoader::new().with_create_state_fault(fail_first_create_state);
    match loader.load_whisper(&tiny_path()) {
        Ok(_) => panic!("a failing create_state produced a model"),
        Err(e) => assert_eq!(e, FailureReason::LocalEngineFailed, "wrong failure reason"),
    }
    assert_eq!(
        CREATE_CALLS.load(Ordering::SeqCst),
        1,
        "create_state was not asked exactly once"
    );
}

/// T-282: each `transcribe` creates its own state from the model's context, so a failing
/// state creation inside `transcribe` is an engine failure. The hook fails exactly the 2nd
/// `create_state` of the process (F-024): the load's probe is the 1st, the run's state the 2nd,
/// so a swallow at that call (reusing a cached state) returns Ok and the count stays at 1.
/// One-shot: the next run creates its state (3rd call) and succeeds.
/// Bite: `fresh_state` in `transcribe` with `Err` turned into a reused/cached state, or
/// `transcribe` not calling `create_state` at all (red now: the run is Ok, 1 call).
#[test]
fn failing_create_state_in_transcribe_is_an_engine_failure() {
    let _serial = serial();
    CREATE_CALLS.store(0, Ordering::SeqCst);
    let mut model = WhisperLoader::with_threads(NonZero::new(1).expect("one"))
        .with_create_state_fault(fail_second_create_state)
        .load_whisper(&tiny_path())
        .expect("load tiny: the fault must spare the load's (1st) create_state");
    assert_eq!(
        CREATE_CALLS.load(Ordering::SeqCst),
        1,
        "the load did not ask create_state exactly once: the 2nd call is not the run's"
    );
    let result = model.transcribe(&clip(), Some("en"), &no_abort());
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a failing create_state inside transcribe must be LocalEngineFailed"
    );
    assert_eq!(
        CREATE_CALLS.load(Ordering::SeqCst),
        2,
        "transcribe did not create its own state exactly once"
    );
    assert_eq!(
        model.last_segment_count(),
        0,
        "a run that never reached whisper_full left segments"
    );
    assert_eq!(
        model.last_stop_point(),
        None,
        "a run that never reached whisper_full recorded a stop point"
    );
    // One-shot: the next run is untouched by the fault and makes its own state (3rd call).
    assert!(
        model.transcribe(&clip(), Some("en"), &no_abort()).is_ok(),
        "the second run failed: the fault is not one-shot"
    );
    assert_eq!(
        CREATE_CALLS.load(Ordering::SeqCst),
        3,
        "the next transcribe did not create its own state"
    );
    assert!(
        model.last_segment_count() > 0,
        "the run after the fault left no segments"
    );
}

/// T-109 r1#1: `whisper_full` returning an error with no stop answered is an error. The hook
/// lets the real `full` run first, so segments exist and no stop point was answered; only then
/// does swallowing `ran` (the `?` after the stop check) change the verdict.
/// Bite: `ran.map_err(..)?` replaced by `let _ = ran;`.
#[test]
fn failing_full_without_a_stop_is_an_error() {
    let _serial = serial();
    FULL_CALLS.store(0, Ordering::SeqCst);
    let mut model = WhisperLoader::with_threads(NonZero::new(1).expect("one"))
        .with_full_fault(fail_first_full)
        .load_whisper(&tiny_path())
        .expect("load tiny");
    let result = model.transcribe(&clip(), Some("en"), &no_abort());
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a failing whisper_full with no stop must be LocalEngineFailed"
    );
    assert!(
        model.last_segment_count() > 0,
        "the real full did not run before the fault: the verdict would not depend on `ran`"
    );
    assert_eq!(
        model.last_stop_point(),
        None,
        "a stop was answered: the error would come from the stop record, not from `ran`"
    );
    // One-shot: the next run on the same model is untouched by the fault.
    assert!(
        model.transcribe(&clip(), Some("en"), &no_abort()).is_ok(),
        "the second run failed: the fault is not one-shot"
    );
}

/// T-109 r1#1: a segment that cannot be read is an error, not a shorter transcript. The hook
/// fails exactly the 2nd `get_segment` of the run (F-024), so the 1st read succeeds and a
/// swallow at that call would return a truncated text.
/// Bite: `.ok_or(LocalEngineFailed)?` after `get_segment` replaced by `else { continue }`.
#[test]
fn failing_segment_read_is_an_error() {
    let _serial = serial();
    SEGMENT_CALLS.store(0, Ordering::SeqCst);
    let mut model = WhisperLoader::with_threads(NonZero::new(1).expect("one"))
        .with_segment_fault(fail_second_segment_read)
        .load_whisper(&tiny_path())
        .expect("load tiny");
    let result = model.transcribe(&long_audio(60), Some("en"), &no_abort());
    assert!(
        model.last_segment_count() >= 2,
        "{} segment(s): there is no 2nd read to fail",
        model.last_segment_count()
    );
    assert_eq!(
        result.err(),
        Some(FailureReason::LocalEngineFailed),
        "a failing segment read must be LocalEngineFailed"
    );
    assert!(
        SEGMENT_CALLS.load(Ordering::SeqCst) >= 2,
        "the 2nd read never happened"
    );
}

/// T-109 r1#5, owner Q2 (decisions #389): a second unaborted run on one model equals the
/// first (A2 == A1), and equals a fresh model's first run (B1 == A1): `set_no_context(true)`
/// claims each dictation stands alone. All at 1 thread, `Some("en")`, `long_audio(60)`.
/// Prints segment counts and text lengths, never the text (FR-20, NFR-04). A red result is a
/// product finding with its own task; this test is not weakened.
#[test]
fn repeat_run_on_one_model_matches_the_first() {
    let _serial = serial();
    let audio = long_audio(60);
    let run = |model: &mut WhisperModel, what: &str| -> (usize, usize) {
        let text = match model.transcribe(&audio, Some("en"), &no_abort()) {
            Ok(t) => t,
            Err(e) => panic!("{what}: transcription failed: {e:?}"),
        };
        let figures = (model.last_segment_count(), text.chars().count());
        eprintln!(
            "repeat-run: {what}: {} segments, {} chars (printed, text never)",
            figures.0, figures.1
        );
        figures
    };
    let mut a = load_tiny_with_threads(1);
    let a1 = run(&mut a, "A1");
    assert!(
        a1.0 > 0,
        "A1 left no segments: the comparison proves nothing"
    );
    let a2 = run(&mut a, "A2");
    drop(a);
    let mut b = load_tiny_with_threads(1);
    let b1 = run(&mut b, "B1");
    assert_eq!(a2, a1, "the second run on one model differs from its first");
    assert_eq!(
        b1, a1,
        "a fresh model's first run differs from model A's first"
    );
}

// ---- I2: the engine's thread count has one policy -------------------------------------

/// Properties of `max(1, min(B, P - 1))` that hold for every B >= 1, so they do not wait
/// for the measured best count: at least 1, below P when P > 1, monotone in P.
#[test]
fn thread_policy_is_at_least_one_and_below_parallelism() {
    let mut previous = 0;
    for p in 1..=256usize {
        let n = thread_count_for(p);
        assert!(n >= 1, "policy for parallelism {p} is {n}");
        if p > 1 {
            assert!(n < p, "policy for parallelism {p} is {n}: not below P");
        } else {
            assert_eq!(n, 1, "policy for parallelism 1 is {n}");
        }
        assert!(
            n >= previous,
            "policy fell from {previous} to {n} at P = {p}"
        );
        previous = n;
    }
    // Unknown parallelism reaches the policy as 1.
    assert_eq!(thread_count_for(1), 1);
    assert_eq!(thread_count_for(2), 1);
}

/// The loader without an override uses the policy on this machine's parallelism; the
/// override is used as asked.
#[test]
fn loader_uses_the_policy_and_with_threads_overrides_it() {
    let _serial = serial();
    let p = std::thread::available_parallelism().map_or(1, |n| n.get());
    let default = WhisperLoader::new()
        .load_whisper(&tiny_path())
        .expect("load tiny");
    assert_eq!(
        default.threads(),
        thread_count_for(p),
        "default thread count"
    );
    drop(default);
    let two = load_tiny_with_threads(2);
    assert_eq!(two.threads(), 2, "with_threads(2)");
}

// ---- Acceptance 1 / 2: the figure for the Windows log (print only, F-013) --------------

/// Work of the child of `whisper_timing_is_printed`; a no-op unless the parent set
/// `VOICEN_WHISPER_TIMING_CHILD`. Per thread count n in 1..=4 it loads tiny, times 3 runs of
/// the 1 s clip and of 30 s of audio, and prints one `whisper-timing:` line to stderr.
/// Print only: no figure is compared to anything.
#[test]
#[ignore = "child of whisper_timing_is_printed"]
fn whisper_timing_child_run() {
    if std::env::var_os(TIMING_CHILD_VAR).is_none() {
        return;
    }
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let clip = clip();
    let long = long_audio(30);
    let best = |model: &mut WhisperModel, audio: &[f32]| -> f64 {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                let r = model.transcribe(audio, Some("en"), &no_abort());
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                assert!(r.is_ok(), "timing run failed: {:?}", r.err());
                ms
            })
            .fold(f64::INFINITY, f64::min)
    };
    for n in 1..=4usize {
        let mut model = load_tiny_with_threads(n);
        let short_ms = best(&mut model, &clip);
        let long_ms = best(&mut model, &long);
        eprintln!(
            "whisper-timing: threads {n}, 1 s clip best {short_ms:.1} ms, 30 s best {long_ms:.1} ms, \
             available parallelism {cpus}"
        );
    }
    eprintln!(
        "whisper-timing: policy picks {} threads, available parallelism {cpus}",
        thread_count_for(cpus)
    );
    // T-282 Acceptance 4: the time to create one whisper state (print only).
    const STATE_RUNS: usize = 5;
    let model = load_tiny_with_threads(1);
    let state_ms = (0..STATE_RUNS)
        .map(|_| {
            let t = Instant::now();
            let r = model.probe_state();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            assert!(r.is_ok(), "state creation failed: {:?}", r.err());
            ms
        })
        .fold(f64::INFINITY, f64::min);
    eprintln!("state-create: tiny, best {state_ms:.1} ms of {STATE_RUNS}");
}

/// Runs the timing child with nothing else computing in this process (the lock is held for
/// its whole run) and asserts only that it passed. The child's stderr is the parent's, so
/// the Windows CI log carries the `whisper-timing:` lines past libtest's capture.
#[test]
fn whisper_timing_is_printed() {
    let _serial = serial();
    let exe = std::env::current_exe().expect("current test exe");
    let status = Command::new(exe)
        .args([
            "--exact",
            "whisper_timing_child_run",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(TIMING_CHILD_VAR, "1")
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .expect("start the timing child run");
    assert!(status.success(), "the timing child run failed: {status:?}");
}

// ---- invariant 1: no whisper / ggml text on stdout or stderr --------------------------

/// Work of the child process of `whisper_and_ggml_print_nothing`; a no-op unless the
/// parent set `VOICEN_WHISPER_QUIET_CHILD`.
#[test]
#[ignore = "child of whisper_and_ggml_print_nothing"]
fn quiet_child_run() {
    if std::env::var_os(QUIET_CHILD_VAR).is_none() {
        return;
    }
    let mut model = load_tiny();
    let _ = model.transcribe(&clip(), Some("en"), &no_abort());
    let _ = model.transcribe(&clip(), None, &no_abort());
    let dir = TempDir::new("quiet");
    let _ = WhisperLoader::new().load(&dir.0.join("absent.bin"));
    let cut = write_truncated_tiny(&dir.0);
    let _ = WhisperLoader::new().load(&cut);
}

/// Runs `child` (an ignored test of this file) in a child process with `var` set, so its
/// first model load is the process's first load, and asserts it passed and printed nothing of
/// whisper.cpp / ggml / the clip. Holds the model lock across the child's whole run.
fn assert_child_prints_nothing(child: &str, var: &str) {
    let _serial = serial();
    let exe = std::env::current_exe().expect("current test exe");
    let out = Command::new(exe)
        .args([
            "--exact",
            child,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(var, "1")
        .output()
        .expect("start the child test run");
    let stdout = String::from_utf8_lossy(&out.stdout).to_lowercase();
    let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(
        out.status.success(),
        "the child run {child} failed: {:?}",
        out.status
    );
    assert!(
        stdout.contains("1 passed"),
        "the child run did not run {child}"
    );
    for (name, text) in [("stdout", &stdout), ("stderr", &stderr)] {
        for token in ["whisper", "ggml", "speech", "bubble"] {
            let n = text.matches(token).count();
            assert_eq!(n, 0, "the child's {name} holds '{token}' {n} time(s)");
        }
    }
}

#[test]
fn whisper_and_ggml_print_nothing() {
    assert_child_prints_nothing("quiet_child_run", QUIET_CHILD_VAR);
}

/// T-184 (T-099 v3#N3): the first load of a process through `WhisperLoader::default()`, which
/// never ran `new()`, prints nothing either: `load_whisper` installs the log hooks itself.
/// Bite: drop `install_logging_hooks` from `load_whisper` (whisper.cpp then prints its model
/// banner to stderr, which the parent finds).
#[test]
fn default_loader_prints_nothing() {
    assert_child_prints_nothing("quiet_default_child_run", QUIET_DEFAULT_CHILD_VAR);
}

/// Work of the child process of `default_loader_prints_nothing`; a no-op unless the parent
/// set `VOICEN_WHISPER_QUIET_DEFAULT_CHILD`. The first and only load goes through `Default`.
#[test]
#[ignore = "child of default_loader_prints_nothing"]
fn quiet_default_child_run() {
    if std::env::var_os(QUIET_DEFAULT_CHILD_VAR).is_none() {
        return;
    }
    let mut model = WhisperLoader::default()
        .load_whisper(&tiny_path())
        .expect("load through the default loader");
    let _ = model.transcribe(&clip(), Some("en"), &no_abort());
}

// ---- invariant 1: dependencies --------------------------------------------------------

#[test]
fn direct_dependencies_are_voicen_core_and_whisper_rs() {
    let cargo = option_env!("CARGO").unwrap_or("cargo");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "cargo metadata failed: {:?}",
        out.status
    );
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("metadata JSON");
    let pkg = meta["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .find(|p| p["name"] == "voicen-whisper")
        .expect("package voicen-whisper");
    let deps = pkg["dependencies"].as_array().expect("dependencies");

    let mut normal: Vec<&str> = deps
        .iter()
        .filter(|d| d["kind"].is_null())
        .map(|d| d["name"].as_str().expect("dependency name"))
        .collect();
    normal.sort_unstable();
    assert_eq!(
        normal,
        ["voicen-core", "whisper-rs"],
        "direct normal dependencies"
    );

    let build: Vec<&str> = deps
        .iter()
        .filter(|d| d["kind"] == "build")
        .map(|d| d["name"].as_str().unwrap_or("?"))
        .collect();
    assert!(build.is_empty(), "build dependencies: {build:?}");

    for d in deps.iter().filter(|d| d["kind"].is_null()) {
        let name = d["name"].as_str().unwrap_or("?");
        assert_eq!(d["optional"], false, "{name} is optional");
        assert!(d["rename"].is_null(), "{name} is renamed");
        let features = d["features"].as_array().expect("features");
        if name == "whisper-rs" {
            assert_eq!(
                d["uses_default_features"], true,
                "whisper-rs default features off"
            );
            assert!(
                features.is_empty(),
                "whisper-rs features {features:?} (no log/tracing backend, no GPU)"
            );
        } else {
            assert!(
                !features.iter().any(|f| f == "test-fakes"),
                "voicen-core normal dependency enables test-fakes"
            );
        }
    }
}
