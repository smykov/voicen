//! T-138: the pass runner (spec 007 FR-023..FR-027, research R9) against fakes, no HTTP.
//!
//! Audio here is *marked*: millisecond `m` of a track is 16 samples `[m % 30000, m / 30000,
//! track flag, 0, ..]`, so a fake engine reads from the request audio which track and which
//! track-relative range it got, and checks that the audio is contiguous (a slice cut wrong, a
//! carry lost or a window dropped fails there). `MarkedSpans` is a primary detector that answers
//! from per-track speech intervals and the markers of the window it is handed.
//!
//! No test calls `Instant::now` (banned outside `crate::clock`); the pass clock is a
//! stepping fake. Error fakes fail exactly one call (F-024).
//!
//! The tests that need HTTP (a wiremock server, the real key store path, real Opus tracks) are
//! in `tests/final_pass_http.rs`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::*;
use crate::call::codec::TrackEncoder;
use crate::call::storage::{write_meta, CallStore, Failure, NewCall, TrackResult};
use crate::call::transcript::render_markdown;
use crate::call::{
    CallState, DecodeEnd, EndpointId, EngineSegment, FailReason, FinalStage, InvalidRule,
    SegmentV1, StorageKind, Track, TranscriptV1, VadFallbackCause,
};
use crate::clock::SystemMonotonic;
use crate::i18n::UiLanguage;
use crate::secrets::FakeCredentialStore; // gitleaks:allow
use crate::settings::roots::FsCallRoots;
use crate::settings::{defaults, LangCode};
use crate::test_support::fixtures::speech_3s;
use crate::test_support::spans::ScriptedSpans;
use crate::test_support::TempDir;
use crate::timeouts::Timeouts;
use crate::vad::energy::EnergyDetector;
use crate::vad::VadError;

// ---- small helpers ----------------------------------------------------------------

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ok<T, E: std::fmt::Debug>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("unexpected error: {e:?}"),
    }
}

fn some<T>(o: Option<T>, what: &str) -> T {
    match o {
        Some(v) => v,
        None => panic!("missing: {what}"),
    }
}

/// The stepping pass clock: every read is one second later than the one before.
type BeforeHook = Box<dyn FnMut(&Req) + Send>;
type PrepHook = Box<dyn FnOnce(&mut CallMeta, &Path)>;

struct StepClock {
    base: Instant,
    ticks: AtomicU64,
}

impl MonotonicClock for StepClock {
    fn now(&self) -> Instant {
        self.base + Duration::from_millis(1_000 * self.ticks.fetch_add(1, Ordering::SeqCst))
    }
}

fn step_clock() -> Arc<StepClock> {
    Arc::new(StepClock {
        base: SystemMonotonic.now(),
        ticks: AtomicU64::new(0),
    })
}

/// What the pass told the shell so far, in call order (T-291): a `changed(dir)` (its folder
/// and meta are in [`Rec::changed`], at the same index) or a notice.
#[derive(Debug, Clone, PartialEq)]
enum Mark {
    Changed,
    Notice(CallNotice),
}

/// The events sink of a pass.
#[derive(Default)]
struct Rec {
    logs: Mutex<Vec<LogEvent>>,
    notices: Mutex<Vec<CallNotice>>,
    /// Every `changed(dir)`, with the `meta.json` of `dir` as read from disk at the moment
    /// of the call (`None` when it could not be read): the state the shell's refetch sees.
    changed: Mutex<Vec<(PathBuf, Option<CallMeta>)>>,
    /// `changed` and `notice` in call order.
    marks: Mutex<Vec<Mark>>,
}

impl Rec {
    /// Every `changed(dir)` so far: the folder and its `meta.json` as read at the call.
    fn changed(&self) -> Vec<(PathBuf, Option<CallMeta>)> {
        lock(&self.changed).clone()
    }

    fn marks(&self) -> Vec<Mark> {
        lock(&self.marks).clone()
    }
}

impl PassEvents for Rec {
    fn log(&self, event: LogEvent) {
        lock(&self.logs).push(event);
    }

    fn notice(&self, notice: CallNotice) {
        lock(&self.notices).push(notice.clone());
        lock(&self.marks).push(Mark::Notice(notice));
    }

    fn changed(&self, dir: &Path) {
        let meta = fs::read(dir.join("meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CallMeta>(&bytes).ok());
        lock(&self.changed).push((dir.to_path_buf(), meta));
        lock(&self.marks).push(Mark::Changed);
    }
}

/// The states [`Rec::changed`] read for `dir`, in call order: every call names the pass's own
/// folder and finds a readable `meta.json`.
#[track_caller]
fn announced(rec: &Rec, dir: &Path) -> Vec<CallState> {
    rec.changed()
        .into_iter()
        .map(|(at, meta)| {
            assert_eq!(at, dir, "changed must name the pass's call folder");
            some(meta, "a readable meta.json at the call").state
        })
        .collect()
}

// ---- marked audio -------------------------------------------------------------------

const MARK_UNIT: i64 = 30_000;

/// `ms` milliseconds of marked audio of the track with `flag` (0 mic, 1 system).
fn marked(flag: i16, ms: u64) -> Vec<i16> {
    let mut out = Vec::with_capacity(usize::try_from(ms).unwrap_or(0) * 16);
    for m in 0..i64::try_from(ms).unwrap_or(0) {
        let lo = (m % MARK_UNIT) as i16;
        let hi = (m / MARK_UNIT) as i16;
        out.extend_from_slice(&[lo, hi, flag, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    out
}

/// The track, the first track ms and the length in ms of marked `audio`; panics when the
/// audio is not whole milliseconds, not contiguous or mixes tracks.
fn marks(audio: &AudioBuffer) -> (Track, u64, u64) {
    let samples = audio.samples();
    assert!(
        !samples.is_empty() && samples.len().is_multiple_of(16),
        "audio is not whole milliseconds"
    );
    let (mut start, mut flag, mut count) = (0i64, 0i64, 0usize);
    for (i, ms) in samples.as_chunks::<16>().0.iter().enumerate() {
        let v = |k: usize| i64::from(ms.get(k).copied().unwrap_or(-1));
        let m = v(1) * MARK_UNIT + v(0);
        if i == 0 {
            start = m;
            flag = v(2);
        }
        assert_eq!(m, start + i as i64, "audio is not contiguous at ms {i}");
        assert_eq!(v(2), flag, "audio mixes tracks at ms {i}");
        count = i + 1;
    }
    let track = if flag == 1 { Track::System } else { Track::Mic };
    (track, start as u64, count as u64)
}

/// A primary detector answering from per-track speech intervals (track ms).
struct MarkedSpans {
    mic: Vec<(u64, u64)>,
    system: Vec<(u64, u64)>,
}

impl SpeechSpans for MarkedSpans {
    fn name(&self) -> &'static str {
        "marked"
    }

    fn speech_spans(&self, audio: &AudioBuffer) -> Result<Vec<SpeechSpan>, VadError> {
        let (track, start, len) = marks(audio);
        let own = if track == Track::System {
            &self.system
        } else {
            &self.mic
        };
        Ok(own
            .iter()
            .filter_map(|&(a, b)| {
                let (a, b) = (a.max(start), b.min(start + len));
                (a < b).then(|| SpeechSpan {
                    start_ms: a - start,
                    end_ms: b - start,
                })
            })
            .collect())
    }
}

/// Speech at [1 s, 100 s), [130 s, 230 s) and [260 s, 340 s) of a 400 s track: with 120 s
/// windows the timed chunks are about [0.8, 100.2), [129.8, 230.2) and [259.8, 340.2) s.
const SPEECH: [(u64, u64); 3] = [(1_000, 100_000), (130_000, 230_000), (260_000, 340_000)];

fn marked_primary(spans: &[(u64, u64)]) -> Option<Arc<dyn SpeechSpans>> {
    Some(Arc::new(MarkedSpans {
        mic: spans.to_vec(),
        system: spans.to_vec(),
    }))
}

// ---- the decoder fake ----------------------------------------------------------------

/// One track as the decoder hands it out.
struct Src {
    samples: Vec<i16>,
    /// A window is never longer than this (a ragged decoder), whole ms.
    cap_ms: Option<u32>,
    /// What the decoder says after the data (`Ok(None)` when `None`).
    end: Option<DecodeEnd>,
    /// Set at every ask: a cancel the pass sees before it dispatches anything.
    cancel: Option<CancelToken>,
}

impl Src {
    fn marked(flag: i16, ms: u64) -> Src {
        Src {
            samples: marked(flag, ms),
            cap_ms: None,
            end: None,
            cancel: None,
        }
    }

    /// `secs` seconds of the speech fixture, repeated.
    fn speech(secs: usize) -> Src {
        let one = speech_3s();
        Src {
            samples: one
                .samples()
                .iter()
                .copied()
                .cycle()
                .take(secs * 16_000)
                .collect(),
            cap_ms: None,
            end: None,
            cancel: None,
        }
    }

    fn cap(mut self, ms: u32) -> Src {
        self.cap_ms = Some(ms);
        self
    }

    fn ending(mut self, end: DecodeEnd) -> Src {
        self.end = Some(end);
        self
    }

    fn cancelling(mut self, cancel: &CancelToken) -> Src {
        self.cancel = Some(cancel.clone());
        self
    }
}

struct GenDecoder {
    src: Src,
    pos: usize,
    asks: Arc<Mutex<Vec<u32>>>,
}

impl TrackDecoder for GenDecoder {
    fn next_window(&mut self, max_ms: u32) -> Result<Option<AudioBuffer>, DecodeEnd> {
        lock(&self.asks).push(max_ms);
        if let Some(cancel) = &self.src.cancel {
            cancel.cancel();
        }
        if self.pos >= self.src.samples.len() {
            return match self.src.end {
                Some(e) => Err(e),
                None => Ok(None),
            };
        }
        let want = max_ms.min(self.src.cap_ms.unwrap_or(u32::MAX)) as usize * 16;
        let to = self.pos.saturating_add(want).min(self.src.samples.len());
        let out = self
            .src
            .samples
            .get(self.pos..to)
            .unwrap_or_default()
            .to_vec();
        self.pos = to;
        Ok(Some(AudioBuffer::from_16k_mono(out)))
    }
}

// ---- the engine fake -----------------------------------------------------------------

#[derive(Debug, Clone)]
struct Req {
    /// Arrival number.
    n: usize,
    shape: ResponseShape,
    track: Track,
    /// Track ms of the first sample (0 when the audio is not marked).
    start: u64,
    len: u64,
    language: Option<String>,
}

fn label(r: &Req) -> String {
    format!("{}@{}", r.track.as_str(), r.start)
}

type Answer = Box<dyn Fn(&Req) -> Result<Timed, TimedFailure> + Send + Sync>;

/// Releases requests in groups: the last of a group of `size` arrivals frees the others, so a
/// group is released only when `size` requests are in flight at once. A group that never fills
/// is released by the timeout.
struct Gate {
    size: usize,
    released: Mutex<usize>,
    cv: Condvar,
}

impl Gate {
    fn pass(&self, n: usize) {
        let group = n / self.size;
        let mut released = lock(&self.released);
        if (n + 1).is_multiple_of(self.size) {
            *released = group + 1;
            self.cv.notify_all();
            return;
        }
        let _ = self
            .cv
            .wait_timeout_while(released, Duration::from_millis(1_500), |r| *r <= group)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

struct FakeEngine {
    answer: Answer,
    marked: bool,
    log: Mutex<Vec<Req>>,
    inflight: AtomicUsize,
    peak: AtomicUsize,
    gate: Option<Gate>,
    before: Mutex<Option<BeforeHook>>,
    /// The call folder to watch: names other than the pass's own files are recorded.
    watch: Option<PathBuf>,
    strays: Mutex<Vec<String>>,
}

impl FakeEngine {
    fn new(
        marked: bool,
        answer: impl Fn(&Req) -> Result<Timed, TimedFailure> + Send + Sync + 'static,
    ) -> FakeEngine {
        FakeEngine {
            answer: Box::new(answer),
            marked,
            log: Mutex::new(Vec::new()),
            inflight: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            gate: None,
            before: Mutex::new(None),
            watch: None,
            strays: Mutex::new(Vec::new()),
        }
    }

    fn gated(mut self, size: usize) -> FakeEngine {
        self.gate = Some(Gate {
            size,
            released: Mutex::new(0),
            cv: Condvar::new(),
        });
        self
    }

    fn on_request(self, f: impl FnMut(&Req) + Send + 'static) -> FakeEngine {
        *lock(&self.before) = Some(Box::new(f));
        self
    }

    fn log(&self) -> Vec<Req> {
        lock(&self.log).clone()
    }
}

impl TimedTranscriber for FakeEngine {
    fn transcribe_timed(
        &self,
        audio: &AudioBuffer,
        req: &TranscribeRequest,
        shape: ResponseShape,
    ) -> Result<Timed, TimedFailure> {
        let (track, start, len) = if self.marked {
            marks(audio)
        } else {
            (Track::Mic, 0, (audio.samples().len() / 16) as u64)
        };
        let r = {
            let mut log = lock(&self.log);
            let r = Req {
                n: log.len(),
                shape,
                track,
                start,
                len,
                language: req.language.clone(),
            };
            log.push(r.clone());
            r
        };
        let now = self.inflight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        if let Some(dir) = &self.watch {
            for entry in ok(fs::read_dir(dir)) {
                let name = ok(entry).file_name().to_string_lossy().into_owned();
                if !["meta.json", "meta.json.tmp", "mic.opus", "system.opus"]
                    .contains(&name.as_str())
                {
                    lock(&self.strays).push(name);
                }
            }
        }
        if let Some(gate) = &self.gate {
            gate.pass(r.n);
        }
        if let Some(f) = lock(&self.before).as_mut() {
            f(&r);
        }
        let out = (self.answer)(&r);
        self.inflight.fetch_sub(1, Ordering::SeqCst);
        out
    }
}

fn timed(segments: Vec<EngineSegment>) -> Timed {
    Timed {
        text: String::new(),
        language: None,
        segments: Some(segments),
    }
}

fn seg(from_s: f64, to_s: f64, text: &str, lang: Option<&str>) -> EngineSegment {
    EngineSegment {
        start_s: from_s,
        end_s: to_s,
        text: text.to_string(),
        lang: lang.and_then(LangCode::parse),
    }
}

/// The good server: one segment `[1 s, 2 s)` labelled with the chunk for a `Segments` request,
/// a `de` plain text `p<start>` for a `Plain` one.
fn answer_ok(r: &Req) -> Result<Timed, TimedFailure> {
    Ok(match r.shape {
        ResponseShape::Segments => timed(vec![seg(1.0, 2.0, &label(r), None)]),
        ResponseShape::Plain => Timed {
            text: format!("p{}", r.start),
            language: LangCode::parse("de"),
            segments: None,
        },
    })
}

// ---- the run harness -----------------------------------------------------------------

struct Opts {
    /// The system track's `start_offset_ms`.
    offset: u64,
    /// `meta.duration_ms`; the longer track end when `None`.
    duration: Option<u64>,
    primary: Option<Arc<dyn SpeechSpans>>,
    language: Option<String>,
    /// Edits the meta before it is written, and prepares the folder.
    prep: Option<PrepHook>,
    /// The mic decoder's `next_window` ask log, shared with the test (a fresh one when `None`).
    mic_asks: Option<Arc<Mutex<Vec<u32>>>>,
    /// The system decoder's `next_window` ask log, shared with the test (a fresh one when
    /// `None`).
    system_asks: Option<Arc<Mutex<Vec<u32>>>>,
}

impl Opts {
    fn new(primary: Option<Arc<dyn SpeechSpans>>) -> Opts {
        Opts {
            offset: 0,
            duration: None,
            primary,
            language: None,
            prep: None,
            mic_asks: None,
            system_asks: None,
        }
    }

    fn mic_asks(mut self, asks: Arc<Mutex<Vec<u32>>>) -> Opts {
        self.mic_asks = Some(asks);
        self
    }

    fn system_asks(mut self, asks: Arc<Mutex<Vec<u32>>>) -> Opts {
        self.system_asks = Some(asks);
        self
    }

    fn offset(mut self, ms: u64) -> Opts {
        self.offset = ms;
        self
    }

    fn language(mut self, code: &str) -> Opts {
        self.language = Some(code.to_string());
        self
    }

    fn prep(mut self, f: impl FnOnce(&mut CallMeta, &Path) + 'static) -> Opts {
        self.prep = Some(Box::new(f));
        self
    }
}

struct Out {
    out: PassOutcome,
    rec: Arc<Rec>,
    engine: Arc<FakeEngine>,
    dir: PathBuf,
    asks: [Arc<Mutex<Vec<u32>>>; 2],
    _tmp: TempDir,
}

impl Out {
    fn log(&self) -> Vec<Req> {
        self.engine.log()
    }

    fn logs(&self) -> Vec<LogEvent> {
        lock(&self.rec.logs).clone()
    }

    fn notices(&self) -> Vec<CallNotice> {
        lock(&self.rec.notices).clone()
    }

    fn meta(&self) -> CallMeta {
        ok(serde_json::from_slice(&ok(fs::read(
            self.dir.join("meta.json"),
        ))))
    }

    fn transcript(&self) -> Option<TranscriptV1> {
        let text = fs::read_to_string(self.dir.join("transcript.json")).ok()?;
        Some(ok(TranscriptV1::from_json(&text)))
    }

    fn names(&self) -> BTreeSet<String> {
        ok(fs::read_dir(&self.dir))
            .map(|e| ok(e).file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn finished(&self) -> Vec<(FinalOutcome, PassMode, u64)> {
        self.logs()
            .into_iter()
            .filter_map(|e| match e {
                LogEvent::FinalPassFinished { outcome, mode, ms } => Some((outcome, mode, ms)),
                _ => None,
            })
            .collect()
    }

    fn fallbacks(&self) -> Vec<(Track, VadFallbackCause)> {
        self.logs()
            .into_iter()
            .filter_map(|e| match e {
                LogEvent::VadFallback { track, cause } => Some((track, cause)),
                _ => None,
            })
            .collect()
    }

    fn stage_chunks(&self, track: Track, stage: FinalStage) -> Vec<u32> {
        self.logs()
            .into_iter()
            .filter_map(|e| match e {
                LogEvent::FinalPassStage {
                    track: t,
                    stage: s,
                    chunks,
                    ..
                } if t == track && s == stage => Some(chunks),
                _ => None,
            })
            .collect()
    }
}

/// Creates a call (real folder, two finished tracks, `meta.json` `ready-to-transcribe` with
/// `duration_ms` and the system track's start at `offset`); `prep` edits the meta and prepares
/// the folder before the meta is written. The folder is the test's: a pass is run over it by
/// [`run_call`], or by the test itself through `run_pass`.
fn ready_call(
    duration_ms: Option<u64>,
    offset: u64,
    prep: Option<PrepHook>,
) -> (PassCall, TempDir) {
    let tmp = TempDir::new();
    let store = CallStore::new(
        Arc::new(FsCallRoots::new(tmp.path().join("calls"))),
        Arc::new(SystemMonotonic),
    );
    let new = NewCall {
        started: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        seconds_east: 0,
        mic: EndpointId::new("mic-1"),
        system: EndpointId::new("sys-1"),
        lang: UiLanguage::En,
        app_version: "0.0.0".to_string(),
    };
    let files = ok(store.create(&defaults(None).calls, &new));
    let dir = files.dir().to_path_buf();
    let mut meta = files.meta().clone();
    ok(files.mic.finish());
    ok(files.system.finish());
    meta.state = CallState::ReadyToTranscribe;
    meta.duration_ms = Some(duration_ms.unwrap_or(0));
    if let Some(track) = meta.tracks.get_mut(1) {
        track.start_offset_ms = offset;
    }
    if let Some(prep) = prep {
        prep(&mut meta, &dir);
    }
    ok(write_meta(&dir, &meta));
    (PassCall { dir, meta }, tmp)
}

/// Creates a call (real folder, `meta.json` `ready-to-transcribe`), runs the pass on the two
/// sources with the fake engine and returns everything the tests look at.
fn run_with(mic: Src, system: Src, engine: FakeEngine, opts: Opts) -> Out {
    run_with_token(mic, system, engine, opts, &CancelToken::new())
}

/// [`run_with`] with the pass's cancel token.
fn run_with_token(
    mic: Src,
    system: Src,
    engine: FakeEngine,
    mut opts: Opts,
    cancel: &CancelToken,
) -> Out {
    let mic_ms = (mic.samples.len() / 16) as u64;
    let system_ms = (system.samples.len() / 16) as u64;
    let (call, tmp) = ready_call(
        Some(opts.duration.unwrap_or(mic_ms.max(opts.offset + system_ms))),
        opts.offset,
        opts.prep.take(),
    );
    run_call(call, tmp, mic, system, engine, opts, cancel)
}

/// Runs the pass of [`run_with`] over the call [`ready_call`] made, on the two sources with the
/// fake engine, honouring `cancel`; returns everything the tests look at.
fn run_call(
    call: PassCall,
    tmp: TempDir,
    mic: Src,
    system: Src,
    engine: FakeEngine,
    opts: Opts,
    cancel: &CancelToken,
) -> Out {
    let dir = call.dir.clone();
    let mut engine = engine;
    if engine.watch.is_none() {
        engine.watch = Some(dir.clone());
    }
    let engine = Arc::new(engine);
    let rec = Arc::new(Rec::default());
    let asks = [
        opts.mic_asks
            .unwrap_or_else(|| Arc::new(Mutex::new(Vec::new()))),
        opts.system_asks
            .unwrap_or_else(|| Arc::new(Mutex::new(Vec::new()))),
    ];
    let sources = PassSources {
        mic: Box::new(GenDecoder {
            src: mic,
            pos: 0,
            asks: asks[0].clone(),
        }),
        system: Box::new(GenDecoder {
            src: system,
            pos: 0,
            asks: asks[1].clone(),
        }),
    };
    let request = TranscribeRequest {
        language: opts.language,
        timeouts: Timeouts::from_settings(&defaults(None).timeouts),
    };
    let deps = PassDeps {
        primary: opts.primary,
        events: &*rec,
        clock: step_clock(),
    };
    let out = run_pass_with_cancel(
        call,
        &*engine,
        &request,
        EngineRef::new("api", "m1"),
        sources,
        deps,
        cancel,
    );
    Out {
        out,
        rec,
        engine,
        dir,
        asks,
        _tmp: tmp,
    }
}

/// `(start_ms, end_ms, track, speaker, text, lang)` of every line.
type Line = (i64, i64, String, String, String, Option<String>);

fn lines(t: &TranscriptV1) -> Vec<Line> {
    t.segments
        .iter()
        .map(|s| {
            (
                s.start_ms,
                s.end_ms,
                s.track.clone(),
                s.speaker.clone(),
                s.text.clone(),
                s.lang.clone(),
            )
        })
        .collect()
}

fn line(start: u64, end: u64, track: Track, text: &str, lang: Option<&str>) -> Line {
    let speaker = if track == Track::System { "s1" } else { "me" };
    (
        start as i64,
        end as i64,
        track.as_str().to_string(),
        speaker.to_string(),
        text.to_string(),
        lang.map(str::to_string),
    )
}

fn sorted(mut v: Vec<Line>) -> Vec<Line> {
    v.sort_by_key(|l| (l.0, l.2 == "system"));
    v
}

/// Every speech millisecond (sampled each 100 ms) is in exactly one request.
fn assert_covered_once(reqs: &[&Req], speech: &[(u64, u64)]) {
    for &(a, b) in speech {
        let mut t = a;
        while t < b {
            let n = reqs
                .iter()
                .filter(|r| r.start <= t && t < r.start + r.len)
                .count();
            assert_eq!(n, 1, "speech ms {t} is in {n} requests");
            t += 100;
        }
    }
}

/// The all-good outcome of the 400 s pair: ready, timed, whole files, one request per chunk.
fn assert_ready_timed(out: &Out, offset: u64) {
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timed
        }
    );
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Ready);
    assert_eq!(meta.failure, None);
    assert_eq!(meta.pass_mode, Some(PassMode::Timed));
    assert_eq!(
        meta.engines.transcription,
        Some(EngineRef::new("api", "m1"))
    );
    assert_eq!(
        out.names(),
        [
            "meta.json",
            "mic.opus",
            "system.opus",
            "transcript.json",
            "transcript.md"
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<BTreeSet<_>>(),
        "the call folder holds exactly the call's files"
    );
    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    assert_eq!(
        ok(fs::read_to_string(out.dir.join("transcript.md"))),
        render_markdown(&t, &meta.title, &meta.speakers)
    );
    for (name, res) in [("mic", &meta.results.mic), ("system", &meta.results.system)] {
        let want: Vec<SegmentV1> = t
            .segments
            .iter()
            .filter(|s| s.track == name)
            .cloned()
            .collect();
        assert_eq!(res, &TrackResult::Done { segments: want }, "{name} result");
    }
    // One line per request: `[1 s, 2 s)` into the chunk, on the call timeline.
    let log = out.log();
    let want = sorted(
        log.iter()
            .map(|r| {
                let at = r.start + 1_000 + if r.track == Track::System { offset } else { 0 };
                line(at, at + 1_000, r.track, &label(r), None)
            })
            .collect(),
    );
    assert_eq!(lines(&t), want);

    let logs = out.logs();
    assert_eq!(out.finished().len(), 1, "one final_finished");
    let (outcome, mode, ms) = some(out.finished().first().copied(), "final_finished");
    assert_eq!((outcome, mode), (FinalOutcome::Ready, PassMode::Timed));
    assert!(
        ms >= 1_000,
        "final_finished.ms {ms} is not from the pass clock"
    );
    for track in [Track::Mic, Track::System] {
        for stage in [
            FinalStage::Decode,
            FinalStage::Vad,
            FinalStage::Upload,
            FinalStage::Merge,
            FinalStage::Write,
        ] {
            assert_eq!(
                out.stage_chunks(track, stage).len(),
                1,
                "one final_stage {stage:?} for {track:?}"
            );
        }
        assert_eq!(out.stage_chunks(track, FinalStage::Upload), vec![3]);
    }
    assert!(
        out.fallbacks().is_empty(),
        "a working primary logs no fallback"
    );
    assert!(!logs.iter().any(|e| matches!(
        e,
        LogEvent::TranscriptInvalid { .. } | LogEvent::CallStorageFailed { .. }
    )));
    // T-139 (decisions #298 Q3): the ready notice carries the root the folder was created
    // under, the folder's parent as the pass found it (`<root>/<id>`). Bite: no root, the
    // folder itself, a root from anywhere but the call's dir.
    assert_eq!(
        out.notices(),
        vec![CallNotice::TranscriptReady {
            call: meta.id,
            root: out._tmp.path().join("calls"),
        }]
    );
    assert!(
        lock(&out.engine.strays).is_empty(),
        "stray files in the call folder during the pass: {:?}",
        lock(&out.engine.strays)
    );
}

// ---- characterization (green today, must stay green) ------------------------------------

#[test]
fn characterization_energy_detector_finds_the_speech_fixture() {
    // The VAD fallback tests rely on this: the energy rule finds speech in the fixture.
    let spans = ok(EnergyDetector::new().speech_spans(&speech_3s()));
    assert!(!spans.is_empty(), "energy spans of the speech fixture");
}

// ---- scheduling ---------------------------------------------------------------------------

/// Two 400 s tracks, three timed chunks each, six requests held in groups of three.
fn scheduled(offset: u64) -> Out {
    let engine = FakeEngine::new(true, answer_ok).gated(3);
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 400_000),
        engine,
        Opts::new(marked_primary(&SPEECH)).offset(offset),
    );
    assert_ready_timed(&out, offset);
    assert_eq!(out.engine.peak.load(Ordering::SeqCst), 3, "peak in flight");
    let log = out.log();
    assert_eq!(log.len(), 6, "one request per chunk");
    assert!(log.iter().all(|r| r.shape == ResponseShape::Segments));
    let mut order: Vec<&Req> = log.iter().collect();
    order.sort_by_key(|r| {
        let system = r.track == Track::System;
        (r.start + if system { offset } else { 0 }, system)
    });
    for (g, want) in order.chunks(3).enumerate() {
        let want: BTreeSet<(bool, u64)> = want
            .iter()
            .map(|r| (r.track == Track::System, r.start))
            .collect();
        let got: BTreeSet<(bool, u64)> = log
            .iter()
            .skip(g * 3)
            .take(3)
            .map(|r| (r.track == Track::System, r.start))
            .collect();
        assert_eq!(
            got,
            want,
            "requests {}..{} in call-time order",
            g * 3,
            g * 3 + 3
        );
    }
    out
}

#[test]
fn three_requests_in_flight_from_both_tracks_in_call_time_order_with_mic_first_on_a_tie() {
    // Both tracks start together: the first three are mic 0, system 0 and mic 1 (mic first on
    // a tie), the next three system 1, mic 2, system 2.
    scheduled(0);
}

#[test]
fn dispatch_order_uses_the_system_start_offset() {
    // The system track starts 300 s into the call: all three mic chunks go first.
    scheduled(300_000);
}

// ---- decoding: one window at a time --------------------------------------------------------

#[test]
fn decoding_asks_one_window_at_a_time_and_keeps_audio_whole() {
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&SPEECH)),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let asks = lock(&out.asks[0]).clone();
    assert!(
        asks.len() >= 4,
        "a 400 s track is read in windows: {asks:?}"
    );
    assert!(
        asks.iter().all(|&a| (1..=120_000).contains(&a)),
        "windows over TIMED_MAX_MS: {asks:?}"
    );
    assert!(
        lock(&out.engine.strays).is_empty(),
        "stray files in the call folder: {:?}",
        lock(&out.engine.strays)
    );
}

#[test]
fn a_ragged_decoder_still_gives_whole_chunks() {
    // Windows shorter than asked (7.777 s): the chunk audio still equals the source (the fake
    // engine checks contiguity) and every speech ms goes up once.
    let speech = [(1_000u64, 200_000u64)];
    let out = run_with(
        Src::marked(0, 250_000).cap(7_777),
        Src::marked(1, 0),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let log = out.log();
    assert!(log.len() >= 2, "a 200 s speech is more than one chunk");
    assert_covered_once(&log.iter().collect::<Vec<_>>(), &speech);
    assert!(lock(&out.asks[0]).iter().all(|&a| a <= 120_000));
}

// ---- time-less fallback --------------------------------------------------------------------

#[test]
fn a_400_on_chunk_k_makes_chunk_k_and_every_later_chunk_timeless() {
    // Chunk 1 (the one starting in [100 s, 200 s)) answers "no times"; chunk 2 would answer
    // fine (a flaky server): it is still sent as plain pieces. Chunk 0 keeps its times.
    let engine = FakeEngine::new(true, |r| {
        let k = r.shape == ResponseShape::Segments && (100_000..200_000).contains(&r.start);
        if k {
            Err(TimedFailure::Timeless)
        } else {
            answer_ok(r)
        }
    });
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&SPEECH)),
    );
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timeless
        }
    );
    assert_eq!(out.meta().pass_mode, Some(PassMode::Timeless));
    assert_eq!(out.meta().state, CallState::Ready);
    assert_eq!(out.finished().len(), 1);
    assert_eq!(
        some(out.finished().first().copied(), "final_finished").1,
        PassMode::Timeless
    );

    let log = out.log();
    let plain: Vec<&Req> = log
        .iter()
        .filter(|r| r.shape == ResponseShape::Plain)
        .collect();
    assert!(!plain.is_empty(), "later chunks go as plain requests");
    assert!(plain.iter().all(|r| r.len <= TIMELESS_MAX_MS), "{plain:?}");
    assert!(
        plain.iter().all(|r| r.start >= 100_000),
        "chunk 0 is not re-sent: {plain:?}"
    );
    assert_covered_once(&plain, &SPEECH[1..]);

    // Lines: chunk 0's own segment, and one line spanning each plain piece.
    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    let mut want = vec![line(1_800, 2_800, Track::Mic, "mic@800", None)];
    want.extend(plain.iter().map(|r| {
        line(
            r.start,
            r.start + r.len,
            Track::Mic,
            &format!("p{}", r.start),
            Some("de"),
        )
    }));
    assert_eq!(lines(&t), sorted(want));
    assert_eq!(
        out.meta().results.system,
        TrackResult::Done { segments: vec![] },
        "a track without audio is done with no lines"
    );
}

// ---- language -----------------------------------------------------------------------------

#[test]
fn language_is_the_segments_the_requests_or_null() {
    // mic: reply language ru, segment 1 en, segment 2 none -> en, ru. system: no reply
    // language and none on the segment -> null. The request's own setting (de) is only sent.
    let engine = FakeEngine::new(true, |r| {
        Ok(if r.track == Track::Mic {
            Timed {
                text: String::new(),
                language: LangCode::parse("ru"),
                segments: Some(vec![
                    seg(1.0, 2.0, "a", Some("en")),
                    seg(3.0, 4.0, "b", None),
                ]),
            }
        } else {
            timed(vec![seg(2.5, 3.0, "c", None)])
        })
    });
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        engine,
        Opts::new(marked_primary(&speech)).language("de"),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    assert!(out
        .log()
        .iter()
        .all(|r| r.language.as_deref() == Some("de")));
    let t = some(out.transcript(), "transcript.json");
    assert_eq!(
        lines(&t),
        vec![
            line(1_800, 2_800, Track::Mic, "a", Some("en")),
            line(3_300, 3_800, Track::System, "c", None),
            line(3_800, 4_800, Track::Mic, "b", Some("ru")),
        ]
    );
}

// ---- the speech detector ----------------------------------------------------------------------

#[test]
fn no_primary_detector_uses_energy_spans_and_logs_the_fallback_per_track() {
    let out = run_with(
        Src::speech(21),
        Src::speech(21),
        FakeEngine::new(false, |_| Ok(timed(vec![seg(0.0, 1.0, "x", None)]))),
        Opts::new(None),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let mut got = out.fallbacks();
    got.sort_by_key(|(t, _)| *t == Track::System);
    assert_eq!(
        got,
        vec![
            (Track::Mic, VadFallbackCause::Unavailable),
            (Track::System, VadFallbackCause::Unavailable)
        ],
        "one vad_fallback per track"
    );
    let log = out.log();
    assert!(log.len() >= 2, "the energy spans of both tracks are sent");
    assert!(log.iter().map(|r| r.len).sum::<u64>() >= 10_000);
}

/// 132 s of speech (two windows) on `track`, nothing on the other track; the primary answers
/// `first` for the first window and `Ok(vec![])` after that.
fn primary_error_run(track: Track, first: VadError) -> (Out, Arc<ScriptedSpans>) {
    let primary = Arc::new(ScriptedSpans::new(vec![Err(first)], Ok(Vec::new())));
    let (speech, empty) = (Src::speech(132), Src::marked(0, 0));
    let (mic, system) = if track == Track::System {
        (empty, speech)
    } else {
        (speech, empty)
    };
    let out = run_with(
        mic,
        system,
        FakeEngine::new(false, |_| Ok(timed(vec![seg(0.0, 1.0, "x", None)]))),
        Opts::new(Some(primary.clone())),
    );
    (out, primary)
}

/// A primary `Err` on the first window of `track` (the other track empty): energy spans for
/// that window and the rest of the track, never an empty span list.
fn primary_error_falls_back(track: Track) {
    let (out, primary) = primary_error_run(track, VadError::Failed);
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    assert_eq!(
        out.fallbacks(),
        vec![(track, VadFallbackCause::Error)],
        "one vad_fallback for the track"
    );
    assert_eq!(primary.calls(), 1, "the fallback is sticky for the track");
    // The engine fake is unmarked here (the speech fixture): the other track is empty, so
    // every request is of `track`, and its lines say so.
    let sent: u64 = out.log().iter().map(|r| r.len).sum();
    assert!(
        sent >= 60_000,
        "the error is not an empty span list: {sent} ms of {track:?} sent"
    );
    let t = some(out.transcript(), "transcript.json");
    assert!(!t.segments.is_empty(), "the {track:?} speech is lined");
    assert!(
        t.segments.iter().all(|s| s.track == track.as_str()),
        "every line is of the {track:?} track: {:?}",
        lines(&t)
    );
}

#[test]
fn a_primary_error_gives_energy_spans_for_the_window_and_the_rest_of_the_track() {
    primary_error_falls_back(Track::Mic);
}

#[test]
fn a_primary_error_on_the_system_track_gives_energy_spans_for_the_window_and_the_rest() {
    primary_error_falls_back(Track::System);
}

#[test]
fn an_unavailable_primary_on_a_window_logs_cause_unavailable() {
    let (out, _) = primary_error_run(Track::Mic, VadError::Unavailable);
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    assert_eq!(
        out.fallbacks(),
        vec![(Track::Mic, VadFallbackCause::Unavailable)]
    );
    assert!(!out.log().is_empty());
}

// ---- a track fails --------------------------------------------------------------------------

#[test]
fn a_tracks_first_failure_cancels_its_remaining_chunks_and_the_other_track_finishes() {
    // Mic chunk 1 fails with `key`. The system requests wait for that failure (and then a
    // moment), so the three slots stay taken until the pass has seen it: mic chunk 2 must not
    // be dispatched afterwards; the system track still gets all its chunks.
    let failed = Arc::new(AtomicBool::new(false));
    let flag = failed.clone();
    let engine = FakeEngine::new(true, move |r| {
        if r.track == Track::Mic && (100_000..200_000).contains(&r.start) {
            flag.store(true, Ordering::SeqCst);
            return Err(TimedFailure::Failed(FailReason::Key));
        }
        if r.track == Track::System {
            for _ in 0..300 {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 400_000),
        engine,
        Opts::new(marked_primary(&SPEECH)),
    );
    assert!(
        failed.load(Ordering::SeqCst),
        "the scenario reached the failure"
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Key
        }
    );
    let log = out.log();
    let mic: Vec<&Req> = log.iter().filter(|r| r.track == Track::Mic).collect();
    assert_eq!(mic.len(), 2, "mic chunks 0 and 1 only: {mic:?}");
    assert!(mic.iter().all(|r| r.start < 200_000), "{mic:?}");
    let system: Vec<&Req> = log.iter().filter(|r| r.track == Track::System).collect();
    assert_eq!(system.len(), 3, "the other track finishes");

    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(
        meta.failure,
        Some(Failure {
            reason: FailReason::Key,
            track: Some(Track::Mic)
        })
    );
    assert_eq!(
        meta.results.mic,
        TrackResult::Failed {
            reason: FailReason::Key
        }
    );
    let want: Vec<SegmentV1> = system
        .iter()
        .map(|r| SegmentV1 {
            start_ms: (r.start + 1_000) as i64,
            end_ms: (r.start + 2_000) as i64,
            track: "system".to_string(),
            speaker: "s1".to_string(),
            lang: None,
            text: label(r),
            source: Some("final".to_string()),
        })
        .collect();
    let TrackResult::Done { segments } = &meta.results.system else {
        panic!("system result is {:?}", meta.results.system);
    };
    let mut got = segments.clone();
    got.sort_by_key(|s| s.start_ms);
    let mut want = want;
    want.sort_by_key(|s| s.start_ms);
    assert_eq!(got, want, "the good track keeps its lines in meta.json");
    assert!(
        !out.names().iter().any(|n| n.starts_with("transcript")),
        "no transcript: {:?}",
        out.names()
    );
    assert_eq!(
        out.notices(),
        vec![CallNotice::PassFailed {
            reason: FailReason::Key
        }]
    );
    let fin = out.finished();
    assert_eq!(fin.len(), 1);
    assert_eq!(
        fin.first().map(|f| (f.0, f.1)),
        Some((
            FinalOutcome::Failed {
                reason: FailReason::Key
            },
            PassMode::Timed
        ))
    );
}

// ---- decode ends (D5) -----------------------------------------------------------------------

#[test]
fn a_damaged_tail_ends_the_track_with_the_prefix_it_returned() {
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000).ending(DecodeEnd::Damaged),
        Src::marked(1, 10_000),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let t = some(out.transcript(), "transcript.json");
    assert_eq!(t.segments.len(), 2);
}

fn decode_failure(end: DecodeEnd) {
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000).ending(end),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Storage
        }
    );
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(
        meta.failure,
        Some(Failure {
            reason: FailReason::Storage,
            track: Some(Track::System)
        })
    );
    assert_eq!(
        meta.results.system,
        TrackResult::Failed {
            reason: FailReason::Storage
        }
    );
    assert!(!out.names().iter().any(|n| n.starts_with("transcript")));
    assert_eq!(
        out.notices(),
        vec![CallNotice::PassFailed {
            reason: FailReason::Storage
        }]
    );
}

#[test]
fn a_codec_error_fails_the_track_with_storage() {
    decode_failure(DecodeEnd::Codec);
}

#[test]
fn an_unreadable_track_fails_with_storage() {
    decode_failure(DecodeEnd::Unreadable);
}

// ---- writes -------------------------------------------------------------------------------------

/// Two short tracks and a good server; `prep` plants the obstacle.
fn short_pair(prep: impl FnOnce(&mut CallMeta, &Path) + 'static) -> Out {
    let speech = [(1_000u64, 5_000u64)];
    run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech)).prep(prep),
    )
}

fn storage_failed(out: &Out, kind: StorageKind) {
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Storage
        }
    );
    assert!(
        out.logs().iter().any(|e| matches!(
            e,
            LogEvent::CallStorageFailed { kind: k, .. } if *k == kind
        )),
        "call_storage_failed {kind:?} in {:?}",
        out.logs()
    );
    assert_eq!(
        out.notices(),
        vec![CallNotice::PassFailed {
            reason: FailReason::Storage
        }]
    );
    let finished = out.finished();
    assert_eq!(finished.len(), 1);
    assert_eq!(
        finished.first().map(|f| f.0),
        Some(FinalOutcome::Failed {
            reason: FailReason::Storage
        })
    );
    // No partial file: nothing that is a file is left under a temp name.
    for name in out.names() {
        if name.ends_with(".tmp") {
            assert!(
                out.dir.join(&name).is_dir(),
                "a partial file {name} was left behind"
            );
        }
    }
}

fn make_dir(name: &'static str) -> impl FnOnce(&mut CallMeta, &Path) {
    move |_, dir| ok(fs::create_dir(dir.join(name)))
}

#[test]
fn a_failed_markdown_write_leaves_failed_storage_and_no_transcript() {
    let out = short_pair(make_dir("transcript.md.tmp"));
    storage_failed(&out, StorageKind::Transcript);
    assert!(!out.names().contains("transcript.md"));
    assert!(!out.names().contains("transcript.json"));
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(
        meta.failure,
        Some(Failure {
            reason: FailReason::Storage,
            track: None
        })
    );
}

#[test]
fn a_failed_json_write_leaves_failed_storage_and_no_transcript_json() {
    let out = short_pair(make_dir("transcript.json.tmp"));
    storage_failed(&out, StorageKind::Transcript);
    assert!(!out.names().contains("transcript.json"));
    if let Ok(md) = fs::read_to_string(out.dir.join("transcript.md")) {
        assert!(md.starts_with("# "), "a whole markdown file or none");
    }
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(meta.failure.map(|f| f.reason), Some(FailReason::Storage));
}

#[test]
fn a_failed_meta_write_is_reported_not_swallowed() {
    // The first request plants a directory where the final `meta.json.tmp` goes: the
    // `transcribing` meta was written before, the final one cannot be.
    let speech = [(1_000u64, 5_000u64)];
    let dir = Arc::new(Mutex::new(None::<PathBuf>));
    let planted = dir.clone();
    let engine = FakeEngine::new(true, answer_ok).on_request(move |_| {
        if let Some(d) = lock(&planted).take() {
            let _ = fs::create_dir(d.join("meta.json.tmp"));
        }
    });
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        engine,
        Opts::new(marked_primary(&speech)).prep({
            let dir = dir.clone();
            move |_, d| *lock(&dir) = Some(d.to_path_buf())
        }),
    );
    storage_failed(&out, StorageKind::Meta);
    assert_eq!(
        out.meta().state,
        CallState::Transcribing,
        "the meta that could not be replaced is untouched"
    );
}

#[test]
fn a_transcript_that_fails_validation_is_logged_and_not_written() {
    // `s1` missing from the speakers: the system line (the second by time) breaks the rule.
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech))
            .offset(5_000)
            .prep(|meta, _| meta.speakers.retain(|s| s.id != "s1")),
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Storage
        }
    );
    assert!(
        out.logs().iter().any(|e| matches!(
            e,
            LogEvent::TranscriptInvalid {
                rule: InvalidRule::UnknownSpeaker,
                segment: 1
            }
        )),
        "transcript_invalid in {:?}",
        out.logs()
    );
    assert!(!out.names().iter().any(|n| n.starts_with("transcript")));
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(meta.failure.map(|f| f.reason), Some(FailReason::Storage));
    assert_eq!(
        out.notices(),
        vec![CallNotice::PassFailed {
            reason: FailReason::Storage
        }]
    );
}

#[test]
fn names_on_disk_that_lack_a_segment_speaker_end_the_pass_failed_storage_with_no_transcript_json() {
    // T-251 I2 (decision #372): the validated merged transcript is written with the speakers
    // of the meta.json on disk (carry_disk_names). A meta.json edited during the pass so that
    // `s1` is gone would give a transcript.json that read_transcript refuses; the pass ends
    // `failed: storage`, logs transcript_invalid and writes no transcript.json. Bite:
    // export_json's result not validated in write_ready_files (the pass ends `ready` with an
    // invalid transcript.json); the error swallowed into a ready call.
    let speech = [(1_000u64, 5_000u64)];
    let dir = Arc::new(Mutex::new(None::<PathBuf>));
    let planted = dir.clone();
    let engine = FakeEngine::new(true, answer_ok).on_request(move |_| {
        if let Some(d) = lock(&planted).take() {
            let path = d.join("meta.json");
            let mut meta: serde_json::Value = ok(serde_json::from_slice(&ok(fs::read(&path))));
            some(meta.as_object_mut(), "meta is an object").insert(
                "speakers".to_string(),
                serde_json::json!([{"id": "me", "name": "Alice"}]),
            );
            ok(fs::write(&path, meta.to_string()));
        }
    });
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        engine,
        Opts::new(marked_primary(&speech)).offset(5_000).prep({
            let dir = dir.clone();
            move |_, d| *lock(&dir) = Some(d.to_path_buf())
        }),
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Storage
        }
    );
    assert!(
        out.logs().iter().any(|e| matches!(
            e,
            LogEvent::TranscriptInvalid {
                rule: InvalidRule::UnknownSpeaker,
                ..
            }
        )),
        "transcript_invalid in {:?}",
        out.logs()
    );
    assert!(
        !out.names().contains("transcript.json"),
        "{:?}",
        out.names()
    );
    let meta = out.meta();
    assert_eq!(meta.state, CallState::Failed);
    assert_eq!(meta.failure.map(|f| f.reason), Some(FailReason::Storage));
}

// ---- the TrackResult shape (storage) ------------------------------------------------------------

#[test]
fn track_results_have_the_meta_json_shape() {
    let seg = SegmentV1 {
        start_ms: 1,
        end_ms: 2,
        track: "mic".to_string(),
        speaker: "me".to_string(),
        lang: None,
        text: "t".to_string(),
        source: Some("final".to_string()),
    };
    let cases = [
        (TrackResult::Pending, serde_json::json!("pending")),
        (
            TrackResult::Failed {
                reason: FailReason::EngineNotSetUp,
            },
            serde_json::json!({"failed": {"reason": "engine_not_set_up"}}),
        ),
        (
            TrackResult::Done {
                segments: vec![seg.clone()],
            },
            serde_json::json!({"done": {"segments": [serde_json::to_value(&seg).unwrap_or_default()]}}),
        ),
    ];
    for (value, json) in cases {
        assert_eq!(ok(serde_json::to_value(&value)), json);
        let back: TrackResult = ok(serde_json::from_value(json));
        assert_eq!(back, value);
    }
}

// ---- failure-branch bite additions (T-138) ------------------------------------------------

/// Waits (bounded) until `flag` is set, then a moment for the answer to be handed in.
fn wait_for(flag: &AtomicBool) {
    for _ in 0..300 {
        if flag.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(150));
}

#[test]
fn a_chunk_answered_with_times_before_chunk_k_said_no_times_is_sent_again_time_less() {
    // Chunk 2 (start >= 200 s) is answered with times first; only then does chunk 1 (k)
    // answer "no times". "Every later chunk" includes the one already answered: it is
    // re-sent as plain pieces and no line of it comes from the timed answer.
    let later_done = Arc::new(AtomicBool::new(false));
    let flag = later_done.clone();
    let engine = FakeEngine::new(true, move |r| {
        if r.shape == ResponseShape::Segments && r.start >= 200_000 {
            flag.store(true, Ordering::SeqCst);
        }
        if r.shape == ResponseShape::Segments && (100_000..200_000).contains(&r.start) {
            wait_for(&flag);
            return Err(TimedFailure::Timeless);
        }
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&SPEECH)),
    );
    assert!(
        later_done.load(Ordering::SeqCst),
        "scenario reached chunk 2"
    );
    assert_eq!(out.out.mode, PassMode::Timeless);
    let log = out.log();
    let plain: Vec<&Req> = log
        .iter()
        .filter(|r| r.shape == ResponseShape::Plain)
        .collect();
    assert_covered_once(&plain, &SPEECH[1..]);
    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    let mut want = vec![line(1_800, 2_800, Track::Mic, "mic@800", None)];
    want.extend(plain.iter().map(|r| {
        line(
            r.start,
            r.start + r.len,
            Track::Mic,
            &format!("p{}", r.start),
            Some("de"),
        )
    }));
    assert_eq!(lines(&t), sorted(want));
}

#[test]
fn chunks_cut_after_the_flip_are_sent_time_less_even_when_the_server_would_answer_times() {
    // A 26-minute mic track: 12 timed chunks of about 100 s. Chunk 1 answers "no times";
    // chunks 0 and 2 (in flight) wait for that answer, so nothing after them is cut before
    // the flip. Every later timed request would be answered fine (a flaky server): a chunk
    // the planner cuts after the flip must still go out as plain pieces, never as timed.
    let speech: Vec<(u64, u64)> = (0..12u64)
        .map(|i| (i * 130_000 + 1_000, i * 130_000 + 100_000))
        .collect();
    let flipped = Arc::new(AtomicBool::new(false));
    let flag = flipped.clone();
    let engine = FakeEngine::new(true, move |r| {
        if r.shape == ResponseShape::Segments && (100_000..200_000).contains(&r.start) {
            flag.store(true, Ordering::SeqCst);
            return Err(TimedFailure::Timeless);
        }
        if r.shape == ResponseShape::Segments && r.start < 300_000 {
            wait_for(&flag);
        }
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 1_560_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&speech)),
    );
    assert!(flipped.load(Ordering::SeqCst), "scenario reached chunk 1");
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timeless
        }
    );
    assert_eq!(out.meta().pass_mode, Some(PassMode::Timeless));

    let log = out.log();
    assert!(
        log.iter()
            .filter(|r| r.shape == ResponseShape::Segments)
            .all(|r| r.start < 300_000),
        "a timed request for a chunk cut after the flip: {log:?}"
    );
    let plain: Vec<&Req> = log
        .iter()
        .filter(|r| r.shape == ResponseShape::Plain)
        .collect();
    assert!(plain.iter().all(|r| r.len <= TIMELESS_MAX_MS), "{plain:?}");
    assert_covered_once(&plain, speech.get(1..).unwrap_or_default());

    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    let mut want = vec![line(1_800, 2_800, Track::Mic, "mic@800", None)];
    want.extend(plain.iter().map(|r| {
        line(
            r.start,
            r.start + r.len,
            Track::Mic,
            &format!("p{}", r.start),
            Some("de"),
        )
    }));
    assert_eq!(lines(&t), sorted(want));
}

#[test]
fn chunks_cut_after_the_flip_on_both_tracks_are_sent_time_less() {
    // Both tracks are 26 minutes long (12 timed chunks each). Mic chunk 1 answers "no times";
    // every timed request of the early chunks (start < 300 s, both tracks) waits for that
    // answer, so the planners of both lanes cut their later chunks after the flip. Every other
    // timed request would be answered fine: a chunk of EITHER track cut after the flip must
    // still go out as plain pieces, never as a timed request.
    let speech: Vec<(u64, u64)> = (0..12u64)
        .map(|i| (i * 130_000 + 1_000, i * 130_000 + 100_000))
        .collect();
    let flipped = Arc::new(AtomicBool::new(false));
    let flag = flipped.clone();
    let engine = FakeEngine::new(true, move |r| {
        if r.shape == ResponseShape::Segments
            && r.track == Track::Mic
            && (100_000..200_000).contains(&r.start)
        {
            flag.store(true, Ordering::SeqCst);
            return Err(TimedFailure::Timeless);
        }
        if r.shape == ResponseShape::Segments && r.start < 300_000 {
            wait_for(&flag);
        }
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 1_560_000),
        Src::marked(1, 1_560_000),
        engine,
        Opts::new(marked_primary(&speech)),
    );
    assert!(flipped.load(Ordering::SeqCst), "scenario reached chunk 1");
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timeless
        }
    );
    assert_eq!(out.meta().pass_mode, Some(PassMode::Timeless));

    let log = out.log();
    assert!(
        log.iter()
            .filter(|r| r.shape == ResponseShape::Segments)
            .all(|r| r.start < 300_000),
        "a timed request for a chunk cut after the flip: {log:?}"
    );
    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    for track in [Track::Mic, Track::System] {
        let plain: Vec<&Req> = log
            .iter()
            .filter(|r| r.shape == ResponseShape::Plain && r.track == track)
            .collect();
        assert!(plain.iter().all(|r| r.len <= TIMELESS_MAX_MS), "{plain:?}");
        // Speech after the early chunks is covered by plain pieces, once.
        assert_covered_once(&plain, speech.get(3..).unwrap_or_default());
        // No timed line (a "<track>@<ms>" label) belongs to a chunk starting after 300 s.
        let timed_late = t.segments.iter().filter(|s| {
            s.track == track.as_str()
                && s.text.starts_with(&format!("{}@", track.as_str()))
                && s.start_ms >= 300_000
        });
        assert_eq!(timed_late.count(), 0, "a timed line after the flip");
    }
}

#[test]
fn a_plain_request_that_is_refused_for_times_fails_the_track_with_provider() {
    // Every request says "no times", plain ones too: the server is at fault, the track fails.
    let engine = FakeEngine::new(true, |_| Err(TimedFailure::Timeless));
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Provider
        }
    );
    assert_eq!(
        out.meta().results.mic,
        TrackResult::Failed {
            reason: FailReason::Provider
        }
    );
    assert!(!out.names().iter().any(|n| n.starts_with("transcript")));
}

#[test]
fn when_both_tracks_fail_the_reason_is_the_first_failure_in_dispatch_order() {
    // Mic's chunk is dispatched first (tie, mic first) but fails last, after the system
    // chunk failed with another reason: the call's reason is mic's, with no single track.
    let system_failed = Arc::new(AtomicBool::new(false));
    let flag = system_failed.clone();
    let engine = FakeEngine::new(true, move |r| {
        if r.track == Track::System {
            flag.store(true, Ordering::SeqCst);
            return Err(TimedFailure::Failed(FailReason::Provider));
        }
        wait_for(&flag);
        Err(TimedFailure::Failed(FailReason::Key))
    });
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        engine,
        Opts::new(marked_primary(&speech)),
    );
    assert!(system_failed.load(Ordering::SeqCst));
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Key
        }
    );
    assert_eq!(
        out.meta().failure,
        Some(Failure {
            reason: FailReason::Key,
            track: None
        })
    );
    assert_eq!(
        out.meta().results.system,
        TrackResult::Failed {
            reason: FailReason::Provider
        }
    );
}

#[test]
fn a_failed_meta_write_after_a_track_failure_is_reported_and_ends_with_storage() {
    // The chunk fails (provider); the `failed` meta then cannot be written: the pass ends
    // with `storage`, logged, never with the provider reason as if the meta were saved.
    let dir = Arc::new(Mutex::new(None::<PathBuf>));
    let planted = dir.clone();
    let engine = FakeEngine::new(true, |_| Err(TimedFailure::Failed(FailReason::Provider)))
        .on_request(move |_| {
            if let Some(d) = lock(&planted).take() {
                let _ = fs::create_dir(d.join("meta.json.tmp"));
            }
        });
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&speech)).prep({
            let dir = dir.clone();
            move |_, d| *lock(&dir) = Some(d.to_path_buf())
        }),
    );
    storage_failed(&out, StorageKind::Meta);
}

#[test]
fn a_pauseless_track_is_read_in_windows_that_leave_room_for_the_carry() {
    // Speech without a pause: every hard cut leaves a carry, so the next window is asked
    // for less than TIMED_MAX_MS; what the planner holds never exceeds one window.
    let speech = [(0u64, 400_000u64)];
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        FakeEngine::new(true, answer_ok),
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let asks = lock(&out.asks[0]).clone();
    let log = out.log();
    assert!(
        log.iter().all(|r| r.len <= 120_000),
        "a chunk is at most 120 s: {log:?}"
    );
    assert_covered_once(&log.iter().collect::<Vec<_>>(), &speech);
    assert!(
        asks.iter().any(|&a| a < 120_000),
        "a window asked while the planner carries audio is shorter than 120 s: {asks:?}"
    );
}

// ---- sweep additions (validation 3: mutants 61, 74) ---------------------------------------

#[test]
fn a_lane_reads_no_more_windows_than_it_needs_for_the_chunks_in_flight() {
    // A 400 s mic track is five `next_window` calls (four windows and the end). The pass
    // holds one window plus carry: before any request is answered, at most the windows that
    // made the three chunks in flight have been read, never the whole track.
    let asks = Arc::new(Mutex::new(Vec::<u32>::new()));
    let seen = Arc::new(Mutex::new(Vec::<usize>::new()));
    let (hook_asks, hook_seen) = (asks.clone(), seen.clone());
    // The hook runs before the request's answer, so the first value it records is read
    // before any answer could make the dispatcher decode further.
    let engine = FakeEngine::new(true, answer_ok).on_request(move |_| {
        let mut seen = lock(&hook_seen);
        seen.push(lock(&hook_asks).len());
    });
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&SPEECH)).mic_asks(asks.clone()),
    );
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let total = lock(&asks).len();
    assert!(total >= 5, "the whole track is read in the end: {total}");
    let seen = lock(&seen).clone();
    let first = *some(seen.first(), "a request");
    assert!(
        first <= 3,
        "{first} of {total} windows were read before the first request was handled"
    );
}

/// The `next_window` calls a lone planner needs before it has cut `n` chunks of `src` with
/// `spans`, asking like the pass (`TIMED_MAX_MS - carry_ms()`): the windows dispatch needs.
fn windows_to_cut(src: Src, spans: &[(u64, u64)], n: usize) -> usize {
    let primary = some(marked_primary(spans), "the primary");
    let mut decoder = GenDecoder {
        src,
        pos: 0,
        asks: Arc::new(Mutex::new(Vec::new())),
    };
    let mut planner = ChunkPlanner::new(PassMode::Timed);
    let (mut at, mut cut, mut read) = (0u64, 0usize, 0usize);
    while cut < n {
        read += 1;
        let ask = TIMED_MAX_MS.saturating_sub(planner.carry_ms()).max(1);
        match ok(decoder.next_window(u32::try_from(ask).unwrap_or(u32::MAX))) {
            Some(audio) if !audio.samples().is_empty() => {
                let spans = ok(primary.speech_spans(&audio));
                let len_ms = (audio.samples().len() / 16) as u64;
                cut += planner.feed(at, &audio, &spans).len();
                at += len_ms;
            }
            _ => {
                cut += planner.finish().len();
                break;
            }
        }
    }
    assert!(cut >= n, "the track has {cut} chunks, fewer than {n}");
    read
}

/// Eight speech spans, one in each 120 s of a 960 s track: eight timed chunks, each decided
/// within its own window, so a lane that reads ahead reads a window more.
const EIGHT: [(u64, u64); 8] = [
    (10_000, 90_000),
    (130_000, 210_000),
    (250_000, 330_000),
    (370_000, 450_000),
    (490_000, 570_000),
    (610_000, 690_000),
    (730_000, 810_000),
    (850_000, 930_000),
];

#[test]
fn a_lane_reads_no_window_ahead_of_the_chunks_it_has_dispatched() {
    lane_reads_no_window_ahead(Track::Mic);
}

#[test]
fn the_system_lane_reads_no_window_ahead_of_the_chunks_it_has_dispatched() {
    lane_reads_no_window_ahead(Track::System);
}

/// Requests 0 and 1 are held, unanswered, until request 2 has counted the windows `track`'s
/// decoder has read (the other track is empty): then all three chunks are dispatched, none is
/// answered and the dispatcher waits for an answer, so the count is stable (no timing). It
/// must equal the windows a lone planner needs to cut three chunks: one window per chunk
/// need, none read ahead.
fn lane_reads_no_window_ahead(track: Track) {
    let flag = i16::from(track == Track::System);
    let need = windows_to_cut(Src::marked(flag, 960_000), &EIGHT, 3);
    let asks = Arc::new(Mutex::new(Vec::<u32>::new()));
    let counted = Arc::new((Mutex::new(None::<usize>), Condvar::new()));
    let (hook_asks, hook_counted) = (asks.clone(), counted.clone());
    // In the answer, not in an `on_request` hook: the fake runs its hooks under one lock.
    let engine = FakeEngine::new(true, move |r| {
        let (slot, cv) = &*hook_counted;
        let mut slot = lock(slot);
        if r.n == 2 {
            *slot = Some(lock(&hook_asks).len());
            cv.notify_all();
        } else {
            // Bounded only so a broken pass cannot hang the suite; the count never waits on it.
            slot = cv
                .wait_timeout_while(slot, Duration::from_secs(30), |s| s.is_none())
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        drop(slot);
        answer_ok(r)
    });
    let (src, empty) = (Src::marked(flag, 960_000), Src::marked(1 - flag, 0));
    let (mic, system, opts) = if track == Track::System {
        let opts = Opts::new(marked_primary(&EIGHT)).system_asks(asks.clone());
        (empty, src, opts)
    } else {
        let opts = Opts::new(marked_primary(&EIGHT)).mic_asks(asks.clone());
        (src, empty, opts)
    };
    let out = run_with(mic, system, engine, opts);
    assert_eq!(out.out.outcome, FinalOutcome::Ready);
    let log = out.log();
    assert_eq!(log.len(), EIGHT.len(), "one request per chunk: {log:?}");
    assert!(
        log.iter().all(|r| r.track == track),
        "every request is of the {track:?} track: {log:?}"
    );
    let read = *some(lock(&counted.0).as_ref(), "the third request was counted");
    assert_eq!(
        read, need,
        "{read} {track:?} windows were read for 3 chunks in flight; cutting them needs {need}"
    );
    assert!(
        lock(&asks).len() > need,
        "the rest of the track is read later"
    );
}

#[test]
fn a_second_timeless_answer_does_not_requeue_a_chunk_already_sent_again() {
    // Chunks 0, 1 and 2 are in flight. Chunk 1 answers "no times" first (chunk 2 goes
    // time-less and its timed request is discarded), then chunk 0 answers "no times" too while
    // chunk 2's discarded request is still in flight: chunk 2 must not be cut again.
    let one_said = Arc::new(AtomicBool::new(false));
    let zero_said = Arc::new(AtomicBool::new(false));
    let (one, zero) = (one_said.clone(), zero_said.clone());
    let engine = FakeEngine::new(true, move |r| {
        if r.shape == ResponseShape::Segments {
            if (100_000..200_000).contains(&r.start) {
                one.store(true, Ordering::SeqCst);
                return Err(TimedFailure::Timeless);
            }
            if r.start < 100_000 {
                wait_for(&one);
                zero.store(true, Ordering::SeqCst);
                return Err(TimedFailure::Timeless);
            }
            wait_for(&zero);
        }
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 400_000),
        Src::marked(1, 0),
        engine,
        Opts::new(marked_primary(&SPEECH)),
    );
    assert!(zero_said.load(Ordering::SeqCst), "scenario reached chunk 0");
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timeless
        }
    );
    let log = out.log();
    let plain: Vec<&Req> = log
        .iter()
        .filter(|r| r.shape == ResponseShape::Plain)
        .collect();
    assert_covered_once(&plain, &SPEECH);
    let starts: BTreeSet<u64> = plain.iter().map(|r| r.start).collect();
    assert_eq!(
        starts.len(),
        plain.len(),
        "a piece was sent twice: {plain:?}"
    );
    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    let want: Vec<Line> = plain
        .iter()
        .map(|r| {
            line(
                r.start,
                r.start + r.len,
                Track::Mic,
                &format!("p{}", r.start),
                Some("de"),
            )
        })
        .collect();
    assert_eq!(
        lines(&t),
        sorted(want),
        "each stretch of speech is lined once"
    );
}

/// Mic speech, then system-only speech: chunk 0 of each track is cut from its own span, mic 0
/// first in call time (seq 0), system 0 second (seq 1).
const MIC_SPEECH: [(u64, u64); 1] = [(1_000, 50_000)];
const SYSTEM_SPEECH: [(u64, u64); 1] = [(60_000, 110_000)];

#[test]
fn a_system_chunk_that_says_no_times_is_recut_on_the_system_track() {
    flip_recut_stays_on_its_track(Track::System);
}

#[test]
fn a_later_system_chunk_in_flight_when_a_mic_chunk_says_no_times_is_recut_on_the_system_track() {
    flip_recut_stays_on_its_track(Track::Mic);
}

/// Both tracks have audio and speech of their own (`MIC_SPEECH`, `SYSTEM_SPEECH`). Chunk 0 of
/// `flip` answers "no times"; chunk 0 of the other track is held, unanswered, until the first
/// plain request arrives, so it is still in flight when the pass handles the flip (the pass
/// sends a plain piece only after it has gone time-less: no timing). With `flip` = mic the
/// held system chunk (seq 1) is later than the flip and goes time-less too; with `flip` =
/// system the held mic chunk (seq 0) is earlier and keeps its times. Either way the system
/// speech is re-cut as plain pieces of the system track, lined on the system track only.
fn flip_recut_stays_on_its_track(flip: Track) {
    let plain_seen = Arc::new((Mutex::new(false), Condvar::new()));
    let hook = plain_seen.clone();
    let engine = FakeEngine::new(true, move |r| {
        let (seen, cv) = &*hook;
        if r.shape == ResponseShape::Plain {
            *lock(seen) = true;
            cv.notify_all();
            return answer_ok(r);
        }
        if r.track == flip {
            return Err(TimedFailure::Timeless);
        }
        // Bounded only so a broken pass cannot hang the suite.
        let _ = cv
            .wait_timeout_while(lock(seen), Duration::from_secs(30), |s| !*s)
            .unwrap_or_else(PoisonError::into_inner);
        answer_ok(r)
    });
    let out = run_with(
        Src::marked(0, 150_000),
        Src::marked(1, 150_000),
        engine,
        Opts::new(Some(Arc::new(MarkedSpans {
            mic: MIC_SPEECH.to_vec(),
            system: SYSTEM_SPEECH.to_vec(),
        }))),
    );
    assert_eq!(
        out.out,
        PassOutcome {
            outcome: FinalOutcome::Ready,
            mode: PassMode::Timeless
        }
    );
    let log = out.log();
    let timed_reqs = log
        .iter()
        .filter(|r| r.shape == ResponseShape::Segments)
        .count();
    assert_eq!(timed_reqs, 2, "one timed request per track: {log:?}");
    let plain = |track: Track| -> Vec<&Req> {
        log.iter()
            .filter(|r| r.shape == ResponseShape::Plain && r.track == track)
            .collect()
    };
    let (mic_plain, system_plain) = (plain(Track::Mic), plain(Track::System));
    assert!(
        system_plain.iter().all(|r| r.len <= TIMELESS_MAX_MS),
        "{system_plain:?}"
    );
    assert_covered_once(&system_plain, &SYSTEM_SPEECH);
    if flip == Track::Mic {
        assert_covered_once(&mic_plain, &MIC_SPEECH);
    } else {
        assert!(mic_plain.is_empty(), "mic chunk 0 keeps its times: {log:?}");
    }
    assert!(
        log.iter().all(|r| r.track == Track::System
            || SYSTEM_SPEECH
                .iter()
                .all(|&(a, b)| r.start + r.len <= a || b <= r.start)),
        "a mic request in the system-only speech: {log:?}"
    );

    let t = some(out.transcript(), "transcript.json");
    ok(t.validate());
    let mut want: Vec<Line> = mic_plain
        .iter()
        .chain(system_plain.iter())
        .map(|r| {
            line(
                r.start,
                r.start + r.len,
                r.track,
                &format!("p{}", r.start),
                Some("de"),
            )
        })
        .collect();
    if flip == Track::System {
        let mic0 = some(
            log.iter()
                .find(|r| r.shape == ResponseShape::Segments && r.track == Track::Mic),
            "the timed mic request",
        );
        let at = mic0.start + 1_000;
        want.push(line(at, at + 1_000, Track::Mic, &label(mic0), None));
    }
    assert_eq!(
        lines(&t),
        sorted(want),
        "each track's lines from its own audio"
    );
    assert!(
        !t.segments.iter().any(|s| s.track == "mic"
            && SYSTEM_SPEECH
                .iter()
                .any(|&(a, b)| (s.start_ms as u64) < b && a < s.end_ms as u64)),
        "a mic line in the system-only speech: {:?}",
        lines(&t)
    );
    let meta = out.meta();
    for (name, res) in [("mic", &meta.results.mic), ("system", &meta.results.system)] {
        let own: Vec<SegmentV1> = t
            .segments
            .iter()
            .filter(|s| s.track == name)
            .cloned()
            .collect();
        assert!(!own.is_empty(), "{name} has lines");
        assert_eq!(res, &TrackResult::Done { segments: own }, "{name} result");
    }
}

// ---- the changed announces (T-291) ----------------------------------------------------------
//
// Seam for the developer (T-291 `analysis.seam`; none of it exists yet, so the `impl
// PassEvents for Rec` above is the red): `PassEvents` gains one required method
// `fn changed(&self, dir: &Path)`, called at three sites only: in `final_pass::pass` right
// after the `transcribing` write succeeds; in `final_pass::conclude` before the notice (every
// exit of `run_api_pass` / `pass`, a cancel included); and in `ApiPassRunner::run`'s
// unreadable-meta exit. `Rec::changed` reads the folder's `meta.json` at the moment of the
// call, so the order of an announce and a write is decided by the disk, never by a log line.

#[test]
fn a_ready_pass_announces_transcribing_then_ready_and_the_end_announce_precedes_the_notice() {
    // Acceptance 1 (T-291): a pass that starts announces once, after its `transcribing` write
    // (the disk reads `transcribing` at the call), and once more at its end, after its last
    // write (`ready`) and before the `TranscriptReady` notice. Bite: no announce at all; the
    // start one placed before the write (reads `ready-to-transcribe`); the end one before the
    // final write (reads `transcribing`) or after the notice; two at either end.
    let out = short_pair(|_, _| {});
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Ready,
        "premise: the pass ended ready"
    );
    assert_eq!(
        announced(&out.rec, &out.dir),
        [CallState::Transcribing, CallState::Ready],
        "one announce after the transcribing write, one after the last write"
    );
    let root = out.dir.parent().map(Path::to_path_buf).unwrap_or_default();
    assert_eq!(
        out.rec.marks(),
        [
            Mark::Changed,
            Mark::Changed,
            Mark::Notice(CallNotice::TranscriptReady {
                call: out.meta().id,
                root,
            }),
        ],
        "the end announce precedes the ready notice"
    );
}

#[test]
fn a_failed_pass_announces_transcribing_then_failed_with_the_reason_in_meta_before_the_notice() {
    // Acceptance 2 (T-291), core half: a pass whose engine fails announces `transcribing`,
    // then `failed` with the reason already in the meta, and the end announce precedes the
    // `PassFailed` notice. Bite: no end announce for a failed pass; the end announce before
    // `write_failed` (the meta still reads `transcribing`); the notice first.
    let speech = [(1_000u64, 5_000u64)];
    let out = run_with(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        FakeEngine::new(true, |_| Err(TimedFailure::Failed(FailReason::Provider))),
        Opts::new(marked_primary(&speech)),
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::Provider
        },
        "premise: the pass ended failed"
    );
    assert_eq!(
        announced(&out.rec, &out.dir),
        [CallState::Transcribing, CallState::Failed]
    );
    let (_, end) = some(out.rec.changed().pop(), "the end announce");
    assert_eq!(
        some(end, "the end announce reads a written meta").failure,
        Some(Failure {
            reason: FailReason::Provider,
            track: None
        }),
        "the reason is on disk when the end announce comes"
    );
    assert_eq!(
        out.rec.marks(),
        [
            Mark::Changed,
            Mark::Changed,
            Mark::Notice(CallNotice::PassFailed {
                reason: FailReason::Provider
            })
        ],
        "the end announce precedes the failed notice"
    );
}

#[test]
fn a_pass_that_ends_before_writing_transcribing_announces_once_failed() {
    // analysis.invariant (T-291): a pass that ends before it writes `transcribing` emits the
    // end announce only. Here no key: `run_pass` over the default settings and an empty key
    // store fails the pass `engine_not_set_up` before any request. Bite: a start announce
    // before the engine is built; no end announce; two at the end.
    let (call, tmp) = ready_call(None, 0, None);
    let dir = call.dir.clone();
    let rec = Rec::default();
    let creds = FakeCredentialStore::new();
    let out = run_pass(
        call,
        Arc::new(defaults(None)),
        &creds,
        PassDeps {
            primary: None,
            events: &rec,
            clock: step_clock(),
        },
    );
    assert_eq!(
        out.outcome,
        FinalOutcome::Failed {
            reason: FailReason::EngineNotSetUp
        },
        "premise: no key, engine not set up"
    );
    assert_eq!(
        announced(&rec, &dir),
        [CallState::Failed],
        "the end announce only"
    );
    let end = some(
        rec.changed().first().map(|c| c.1.clone()),
        "the end announce",
    );
    assert_eq!(
        end.as_ref().and_then(|m| m.failure.clone()),
        Some(Failure {
            reason: FailReason::EngineNotSetUp,
            track: None
        })
    );
    assert_eq!(
        rec.marks(),
        [
            Mark::Changed,
            Mark::Notice(CallNotice::PassFailed {
                reason: FailReason::EngineNotSetUp
            })
        ]
    );
    drop(tmp);
}

#[test]
fn a_pass_cancelled_before_it_began_announces_once_with_the_disk_untouched() {
    // analysis.invariant (T-291): cancelled before it began, nothing is touched: the end
    // announce is the only one and reads the meta as the pass found it
    // (`ready-to-transcribe`); no request, no notice. Bite: a start announce on the cancel
    // path; no end announce; a notice.
    let cancel = CancelToken::new();
    cancel.cancel();
    let out = run_with_token(
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        FakeEngine::new(true, answer_ok),
        Opts::new(None),
        &cancel,
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Cancelled,
        "premise: cancelled"
    );
    assert!(
        out.log().is_empty(),
        "cancelled before it began: no request"
    );
    assert_eq!(
        announced(&out.rec, &out.dir),
        [CallState::ReadyToTranscribe],
        "the end announce only, over an untouched meta"
    );
    assert_eq!(out.rec.marks(), [Mark::Changed]);
}

#[test]
fn a_pass_cancelled_before_its_first_dispatch_announces_transcribing_then_ready_to_transcribe() {
    // analysis.approach (1) (T-291): cancelled after the `transcribing` write and before any
    // request (the sources set the token at their first ask): both announces, the end one
    // after the meta is written back, and no notice. Bite: a start announce missing on this
    // path; the end one before the write-back (reads `transcribing`); a notice.
    let cancel = CancelToken::new();
    let out = run_with_token(
        Src::marked(0, 10_000).cancelling(&cancel),
        Src::marked(1, 10_000).cancelling(&cancel),
        FakeEngine::new(true, answer_ok),
        Opts::new(None),
        &cancel,
    );
    assert_eq!(
        out.out.outcome,
        FinalOutcome::Cancelled,
        "premise: cancelled before the first dispatch"
    );
    assert!(out.log().is_empty(), "no request was dispatched");
    assert_eq!(
        announced(&out.rec, &out.dir),
        [CallState::Transcribing, CallState::ReadyToTranscribe]
    );
    assert_eq!(out.rec.marks(), [Mark::Changed, Mark::Changed]);
}

#[test]
fn a_failed_transcribing_write_announces_no_start_only_the_end_over_an_unchanged_disk() {
    // analysis.invariant (T-291): a `transcribing` write that fails leaves the disk as it was
    // (deviation 3 of call-final-pass.md: the `failed` write fails too here), so there is no
    // start announce; the pass ends `failed: storage` and the end announce reads the meta as
    // it still is. Bite: a start announce placed before the write is known to succeed; no end
    // announce.
    let (call, tmp) = ready_call(None, 0, None);
    let dir = call.dir.clone();
    // Where the atomic replace writes its temp file: the write fails, and so does `write_failed`.
    ok(fs::create_dir(dir.join("meta.json.tmp")));
    let out = run_call(
        call,
        tmp,
        Src::marked(0, 10_000),
        Src::marked(1, 10_000),
        FakeEngine::new(true, answer_ok),
        Opts::new(None),
        &CancelToken::new(),
    );
    assert!(out.log().is_empty(), "the pass never reached the engine");
    storage_failed(&out, StorageKind::Meta);
    assert_eq!(
        out.meta().state,
        CallState::ReadyToTranscribe,
        "nothing of the pass reached the disk"
    );
    assert_eq!(
        announced(&out.rec, &out.dir),
        [CallState::ReadyToTranscribe],
        "no start announce: the disk did not change"
    );
    assert_eq!(
        out.rec.marks(),
        [
            Mark::Changed,
            Mark::Notice(CallNotice::PassFailed {
                reason: FailReason::Storage
            })
        ]
    );
}
