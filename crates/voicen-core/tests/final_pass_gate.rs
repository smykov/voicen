//! T-308 (spec 008 G06, T013 and T014; FR-021, FR-030, FR-031): the send gate of the final
//! pass. Through the production runner (`ApiPassRunner` + `PassQueue`) over real Opus tracks,
//! and where the exact order of the gate's steps matters, over a fake engine through the gated
//! entry.
//!
//! The API these tests pin (the developer builds it in `call/final_pass.rs` and
//! `call/events.rs`; the names are the test-writer's, the shapes follow `analysis.seam`,
//! `analysis.approach` and "The pause" of `docs/tasks/T-308.md`):
//!
//! ```text
//! pub trait PausePort: Send + Sync {
//!     fn subtitles_use(&self, base_url: &str) -> bool;
//! }
//!     "Does Subtitles use this local server now?": asked before each chunk a pass on a local
//!     server sends, and again on every poll while the pass waits, with the address the pass
//!     really uses (the normalized base URL of its engine). A pass on the API engine never asks.
//! pub struct PassGate {
//!     pub settings: Arc<dyn CallSettingsPort>,   // a fresh snapshot and the host writer
//!     pub pause: Arc<dyn PausePort>,
//!     pub local_server: bool,                    // the pass's engine is a local server
//!     pub base_url: String,                      // the address of the pass's engine, as built
//!     pub cancel: CancelToken,                   // what the pause waits on (a shared flag)
//! }
//! pub fn run_pass_with_gate(call: PassCall, engine: &dyn TimedTranscriber, request: &TranscribeRequest,
//!     engine_ref: EngineRef, sources: PassSources, deps: PassDeps<'_>, gate: PassGate) -> PassOutcome
//!     // run_pass_with_cancel, and before every dispatch: the pause (while the port says yes
//!     // nothing new leaves the queue, the loop polls about every 200 ms, a pass with nothing
//!     // in flight does not end, chunks in flight finish and count), then the announce step:
//!     // for a host that neither the pass's snapshot nor a fresh snapshot lists in
//!     // `calls.warned_hosts`, and that is not loopback, `CallNotice::ProviderNotice { host }`
//!     // is raised and the host remembered through the port (a failed save stops nothing),
//!     // once per pass; then the chunk goes. (Seven arguments on purpose: the entry stays
//!     // within the lint's limit of seven; the gate carries the token.)
//! ApiPassRunner::new(settings: Arc<dyn CallSettingsPort>, creds: Arc<dyn CredentialStore>,
//!     primary: Option<Arc<dyn SpeechSpans>>, events: Arc<dyn PassEvents>, clock: Arc<dyn MonotonicClock>,
//!     pause: Arc<dyn PausePort>) -> ApiPassRunner
//!     // the production runner: the engine comes from call_engine_for(snapshot, creds, CallRole::Final),
//!     // one snapshot per pass, then the gated pass
//! CallNotice::ProviderNotice { host: ProviderHost }   // call/events.rs
//! ```
//!
//! Hosts: the mock server is loopback, so a pass over it is never announced (R8: a host on
//! this computer is no provider). The real-runner notice tests use the unresolvable name of
//! `common::os_answer`: nothing leaves (the send fails with `network`, which shows that the
//! pass went on after the notice). The fake-engine tests name a documentation address that
//! nothing connects to. Fake data only: tone audio, `key-a`, `model-a`.

mod call_support;
mod common;
mod diag_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use call_support::{CallRig, FakePort, Held};
use common::deadlines::from_default_settings;
use common::os_answer::OsAnswer;
use voicen_core::audio::AudioBuffer;
use voicen_core::call::codec::{TrackDecoder, TrackEncoder};
use voicen_core::call::final_pass::{
    run_pass_with_gate, ApiPassRunner, CancelToken, PassCall, PassDeps, PassEvents, PassGate,
    PassOutcome, PassQueue, PassRunner, PassSources, PausePort, QueuePosition, TimedTranscriber,
    TIMED_MAX_MS,
};
use voicen_core::call::indicator::WarningKind;
use voicen_core::call::session::Toggled;
use voicen_core::call::storage::{write_meta, CallStore, NewCall, StdFolderDeleter, TrackResult};
use voicen_core::call::{
    CallMeta, CallNotice, CallSource, CallState, DecodeEnd, EndpointId, EngineRef, EngineSegment,
    FailReason, FinalOutcome, StopReason, Track, TranscriptV1,
};
use voicen_core::clock::SystemMonotonic;
use voicen_core::diag::event::LogEvent;
use voicen_core::engine::openai::{ResponseShape, Timed, TimedFailure};
use voicen_core::engine::TranscribeRequest;
use voicen_core::i18n::UiLanguage;
use voicen_core::secrets::{FakeCredentialStore, KeySlot};
use voicen_core::settings::roots::FsCallRoots;
use voicen_core::settings::url::{check_base_url, provider_host_of};
use voicen_core::settings::{defaults, CallEngine, Settings};
use voicen_core::test_support::TempDir;
use voicen_core::vad::{SpeechSpan, SpeechSpans, VadError};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[path = "common/mock_http.rs"]
mod mock_http;

// ---- small helpers ------------------------------------------------------------------------

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a wait for a state of the pass itself grants (asked, entered, paused): reached in
/// milliseconds, or never by a wrong implementation.
const SOON: Duration = Duration::from_secs(10);

/// What a hang guard grants: the end of a pass or of a queue, and a state behind a disk write
/// (`meta.json`). How long these take is no assertion (a wrong implementation waits forever),
/// and on a shared machine a write can stall for seconds.
const SLOW: Duration = Duration::from_secs(60);

/// What the end of a pass over an OS-answer target grants: above the case's whole-request
/// deadline (two answer budgets of `common::os_answer`), so a slow resolver answer, not this
/// bound, ends the pass.
const PASS_BUDGET: Duration = Duration::from_secs(150);

/// Polls `cond` (2 ms apart) until it holds or `budget` passes: a wait for a state, never a
/// fixed sleep.
fn wait_up_to(what: &str, budget: Duration, cond: impl Fn() -> bool) {
    let polls = budget.as_millis() / 2;
    for _ in 0..polls {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out waiting for: {what}");
}

/// [`wait_up_to`] for a state that is reached within [`SOON`] or never.
fn wait_for(what: &str, cond: impl Fn() -> bool) {
    wait_up_to(what, SOON, cond);
}

/// Says whether `cond` held at every one of 250 polls 2 ms apart: a state that must not change
/// in half a second while something is held (long enough for a wrong pass to get through to
/// what it must not do, on a loaded machine too).
fn holds_briefly(cond: impl Fn() -> bool) -> bool {
    (0..250).all(|_| {
        let held = cond();
        thread::sleep(Duration::from_millis(2));
        held
    })
}

/// Lets a held port call (a remember, a pause-port ask) return when dropped, a failing
/// assertion included: a call start left inside the remember keeps the session's lock, and the
/// rig's drop would wait for it; a pass left inside an ask never ends, and the queue's drop
/// would wait for it.
struct Release(Arc<Held>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Ends a pause when dropped, a failing assertion included: the queue's drop joins its worker,
/// and a worker waiting for a pause that never ends would hang the binary instead of failing.
/// Declare it after the queue, so it is dropped first.
struct Unpause(Arc<Pause>);

impl Drop for Unpause {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Runs `f` on a thread and waits (at most `budget`) for its return: a pass or a queue that
/// waits forever fails the test instead of hanging the binary (the thread is left behind).
fn bounded(what: &str, budget: Duration, f: impl FnOnce() + Send + 'static) {
    let worker = thread::spawn(f);
    wait_up_to(what, budget, || worker.is_finished());
    worker.join().expect("the worker thread");
}

/// A documentation address (TEST-NET-3): a provider host by rule, one nothing connects to.
const NEW_URL: &str = "http://203.0.113.5:8000/v1";

const MIC_MARK: i16 = 1_111;
const SYS_MARK: i16 = 2_222;
const CALL_MS: u64 = 3_000;
/// A fake track of two chunk limits: the timed planner cuts a chunk only where the window
/// reaches [`TIMED_MAX_MS`] or the track ends, so this is the shortest track that is two
/// chunks (120 s each) where [`CALL_MS`] is one.
const LONG_MS: u64 = 2 * TIMED_MAX_MS;

#[derive(Default)]
struct Rec {
    logs: Mutex<Vec<LogEvent>>,
    notices: Mutex<Vec<CallNotice>>,
}

impl PassEvents for Rec {
    fn log(&self, event: LogEvent) {
        lock(&self.logs).push(event);
    }

    fn notice(&self, notice: CallNotice) {
        lock(&self.notices).push(notice);
    }

    fn changed(&self, _dir: &Path) {}
}

impl Rec {
    fn logs(&self) -> Vec<LogEvent> {
        lock(&self.logs).clone()
    }

    fn notices(&self) -> Vec<CallNotice> {
        lock(&self.notices).clone()
    }

    /// The hosts of the provider notices raised, in order.
    fn announced(&self) -> Vec<String> {
        self.notices()
            .into_iter()
            .filter_map(|n| match n {
                CallNotice::ProviderNotice { host } => Some(host.as_str().to_string()),
                _ => None,
            })
            .collect()
    }

    /// How the last pass that reported here ended.
    fn finished(&self) -> Option<FinalOutcome> {
        self.logs().into_iter().rev().find_map(|e| match e {
            LogEvent::FinalPassFinished { outcome, .. } => Some(outcome),
            _ => None,
        })
    }

    /// Every log line as text (to look for a host).
    fn text(&self) -> String {
        format!("{:?}", self.logs())
    }
}

/// Loud 20 ms frames are speech.
struct AmpSpans;

impl SpeechSpans for AmpSpans {
    fn name(&self) -> &'static str {
        "amp"
    }

    fn speech_spans(&self, audio: &AudioBuffer) -> Result<Vec<SpeechSpan>, VadError> {
        let mut out: Vec<SpeechSpan> = Vec::new();
        for (i, frame) in audio.samples().chunks(320).enumerate() {
            if frame.iter().all(|s| s.unsigned_abs() < 2_000) {
                continue;
            }
            let (a, b) = (i as u64 * 20, i as u64 * 20 + 20);
            match out.last_mut() {
                Some(last) if last.end_ms == a => last.end_ms = b,
                _ => out.push(SpeechSpan {
                    start_ms: a,
                    end_ms: b,
                }),
            }
        }
        Ok(out)
    }
}

/// Says "speech" for the whole window.
struct EverywhereSpans;

impl SpeechSpans for EverywhereSpans {
    fn name(&self) -> &'static str {
        "everywhere"
    }

    fn speech_spans(&self, audio: &AudioBuffer) -> Result<Vec<SpeechSpan>, VadError> {
        let ms = (audio.samples().len() / 16) as u64;
        Ok(vec![SpeechSpan {
            start_ms: 0,
            end_ms: ms,
        }])
    }
}

struct Mocked {
    rt: tokio::runtime::Runtime,
    server: MockServer,
}

impl Mocked {
    fn start(respond: impl Respond + 'static) -> Mocked {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let server = rt.block_on(async {
            let server = mock_http::start().await;
            Mock::given(any())
                .respond_with(respond)
                .mount(&server)
                .await;
            server
        });
        Mocked { rt, server }
    }

    fn uri(&self) -> String {
        self.server.uri()
    }

    fn requests(&self) -> Vec<Request> {
        self.rt
            .block_on(self.server.received_requests())
            .expect("request recording is on")
    }
}

/// `{"segments":[{"start":0,"end":1,"text":"hello"}], ..}`: a timed reply.
struct TimedReply;

impl Respond for TimedReply {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "task": "transcribe",
            "language": "english",
            "duration": 1.0,
            "text": "hello",
            "segments": [{"id": 0, "start": 0.0, "end": 1.0, "text": "hello"}]
        }))
    }
}

struct Call {
    dir: PathBuf,
    meta: CallMeta,
    tmp: TempDir,
}

/// A call folder with `meta.json` `ready-to-transcribe` and two Opus tracks; `fill` pushes the
/// audio of each track before the encoders finish.
fn make_call(duration_ms: u64, fill: impl FnOnce(&mut dyn FnMut(Track, &[f32]))) -> Call {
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
    let mut files = store
        .create(&defaults(None).calls, &new)
        .expect("create the call");
    let dir = files.dir().to_path_buf();
    let mut meta = files.meta().clone();
    fill(&mut |track, pcm| {
        let enc = if track == Track::Mic {
            &mut files.mic
        } else {
            &mut files.system
        };
        enc.push(pcm).expect("push");
    });
    files.mic.finish().expect("finish mic");
    files.system.finish().expect("finish system");
    meta.state = CallState::ReadyToTranscribe;
    meta.duration_ms = Some(duration_ms);
    write_meta(&dir, &meta).expect("write meta");
    Call { dir, meta, tmp }
}

fn meta_of(dir: &Path) -> CallMeta {
    serde_json::from_slice(&fs::read(dir.join("meta.json")).expect("meta.json"))
        .expect("meta.json parses")
}

fn segments_of(dir: &Path) -> usize {
    let t = TranscriptV1::from_json(
        &fs::read_to_string(dir.join("transcript.json")).expect("transcript.json"),
    )
    .expect("parses");
    t.segments.len()
}

/// One second of a 440 Hz tone when `loud`, else silence.
fn pulse_block(second: usize, loud: bool) -> Vec<f32> {
    (0..16_000)
        .map(|i| {
            if loud {
                let t = (second * 16_000 + i) as f32 / 16_000.0;
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            } else {
                0.0
            }
        })
        .collect()
}

/// A 6 s call: a tone on both tracks.
fn tone_call() -> Call {
    make_call(6_000, |push| {
        for s in 0..6 {
            push(Track::Mic, &pulse_block(s, true));
            push(Track::System, &pulse_block(s, true));
        }
    })
}

/// A 6 s call with no speech at all.
fn quiet_call() -> Call {
    make_call(6_000, |push| {
        for s in 0..6 {
            push(Track::Mic, &pulse_block(s, false));
            push(Track::System, &pulse_block(s, false));
        }
    })
}

/// The settings of a pass on `engine` at `url`; the other engine points at the same address.
fn final_settings(engine: CallEngine, url: &str, model: &str) -> Settings {
    let mut s = defaults(None);
    s.calls.final_engine = engine;
    s.api.base_url = url.to_string();
    s.api.model = model.to_string();
    s.local_server.base_url = url.to_string();
    s.local_server.model = model.to_string();
    s
}

fn secs(d: Duration) -> u32 {
    u32::try_from(d.as_secs()).unwrap_or(u32::MAX)
}

/// The settings of a pass on the API engine at `os.host`, with the case's deadlines.
fn api_settings_at(os: &OsAnswer) -> Settings {
    let mut s = final_settings(
        CallEngine::Api,
        &format!("http://{}/v1", os.host),
        "model-a",
    );
    s.timeouts.connect_s = secs(os.timeouts.connect);
    s.timeouts.api_transcription_s = secs(os.timeouts.api_transcription);
    s
}

fn host_of(url: &str) -> String {
    provider_host_of(url)
        .expect("a provider host")
        .as_str()
        .to_string()
}

fn request() -> TranscribeRequest {
    TranscribeRequest {
        language: None,
        timeouts: from_default_settings(),
    }
}

/// The pause port: one answer for every address, a record of the addresses asked, and either
/// a flip of the answer after some asks, a hook run on the first ask, or the first ask held
/// until released.
struct Pause {
    using: AtomicBool,
    asks: Mutex<Vec<String>>,
    flip: Mutex<Option<(usize, bool)>>,
    on_first_ask: Mutex<Option<Box<dyn Fn() + Send>>>,
    hold: Mutex<Option<Arc<Held>>>,
}

impl Pause {
    fn new(using: bool) -> Arc<Pause> {
        Arc::new(Pause {
            using: AtomicBool::new(using),
            asks: Mutex::new(Vec::new()),
            flip: Mutex::new(None),
            on_first_ask: Mutex::new(None),
            hold: Mutex::new(None),
        })
    }

    /// The next ask returns only once the returned hold is released: the pass sits inside the
    /// port, right before the announce step. Returns the hold.
    fn hold_next_ask(&self) -> Arc<Held> {
        let held = Arc::new(Held::default());
        *lock(&self.hold) = Some(held.clone());
        held
    }

    /// Answers `using` until `n` asks, then its opposite.
    fn flipping_after(using: bool, n: usize) -> Arc<Pause> {
        let pause = Pause::new(using);
        *lock(&pause.flip) = Some((n, !using));
        pause
    }

    fn set(&self, using: bool) {
        self.using.store(using, Ordering::SeqCst);
    }

    /// Runs `hook` on the first ask, before it is recorded.
    fn on_first_ask(&self, hook: impl Fn() + Send + 'static) {
        *lock(&self.on_first_ask) = Some(Box::new(hook));
    }

    fn asks(&self) -> Vec<String> {
        lock(&self.asks).clone()
    }

    fn asked(&self) -> usize {
        self.asks().len()
    }
}

impl PausePort for Pause {
    fn subtitles_use(&self, base_url: &str) -> bool {
        if let Some(held) = lock(&self.hold).take() {
            held.wait();
        }
        if self.asked() == 0 {
            if let Some(hook) = lock(&self.on_first_ask).take() {
                hook();
            }
        }
        let n = {
            let mut asks = lock(&self.asks);
            asks.push(base_url.to_string());
            asks.len()
        };
        if let Some((at, to)) = *lock(&self.flip) {
            if n == at {
                // Fires once: a later `set` is not undone by the next ask.
                self.using.store(to, Ordering::SeqCst);
            }
        }
        self.using.load(Ordering::SeqCst)
    }
}

/// The fake engine: answers `<track>-line` for every chunk and records the sends; the first
/// `hold` requests block until [`Engine::open`]. With a failure rule ([`Engine::failing`]) the
/// first request of one track answers `Err(Failed(reason))` instead: once, and after its hold
/// like any other request.
struct Engine {
    log: Mutex<Vec<Track>>,
    entered: AtomicUsize,
    hold: usize,
    gate: Mutex<bool>,
    cv: Condvar,
    /// The failure rule, until the first request of its track enters.
    failing: Mutex<Option<(Track, FailReason)>>,
    /// The requests that decided their reply: a held one only after [`Engine::open`].
    answered: AtomicUsize,
}

impl Engine {
    fn new(hold: usize) -> Arc<Engine> {
        Engine::built(hold, None)
    }

    /// Like [`Engine::new`], and the first request of `track` fails with `reason`.
    fn failing(hold: usize, track: Track, reason: FailReason) -> Arc<Engine> {
        Engine::built(hold, Some((track, reason)))
    }

    fn built(hold: usize, failing: Option<(Track, FailReason)>) -> Arc<Engine> {
        Arc::new(Engine {
            log: Mutex::new(Vec::new()),
            entered: AtomicUsize::new(0),
            hold,
            gate: Mutex::new(false),
            cv: Condvar::new(),
            failing: Mutex::new(failing),
            answered: AtomicUsize::new(0),
        })
    }

    fn open(&self) {
        *lock(&self.gate) = true;
        self.cv.notify_all();
    }

    fn sent(&self) -> Vec<Track> {
        lock(&self.log).clone()
    }

    fn entered(&self) -> usize {
        self.entered.load(Ordering::SeqCst)
    }

    /// How many requests decided their reply (a held one: after [`Engine::open`]).
    fn answered(&self) -> usize {
        self.answered.load(Ordering::SeqCst)
    }
}

impl TimedTranscriber for Engine {
    fn transcribe_timed(
        &self,
        audio: &AudioBuffer,
        _req: &TranscribeRequest,
        shape: ResponseShape,
    ) -> Result<Timed, TimedFailure> {
        let track = if audio.samples().first() == Some(&SYS_MARK) {
            Track::System
        } else {
            Track::Mic
        };
        lock(&self.log).push(track);
        let n = self.entered.fetch_add(1, Ordering::SeqCst) + 1;
        // Decided as the request enters (so it is the track's first), answered after its hold.
        let failed = lock(&self.failing).take_if(|(t, _)| *t == track);
        if n <= self.hold {
            let mut open = lock(&self.gate);
            while !*open {
                open = self.cv.wait(open).unwrap_or_else(PoisonError::into_inner);
            }
        }
        self.answered.fetch_add(1, Ordering::SeqCst);
        if let Some((_, reason)) = failed {
            return Err(TimedFailure::Failed(reason));
        }
        let text = format!("{}-line", track.as_str());
        Ok(match shape {
            ResponseShape::Segments => Timed {
                text: String::new(),
                language: None,
                segments: Some(vec![EngineSegment {
                    start_s: 0.5,
                    end_s: 1.5,
                    text,
                    lang: None,
                }]),
            },
            ResponseShape::Plain => Timed {
                text,
                language: None,
                segments: None,
            },
        })
    }
}

/// A track of `left_ms` constant samples (the mark says which track).
struct Dec {
    mark: i16,
    left_ms: u64,
}

impl TrackDecoder for Dec {
    fn next_window(&mut self, max_ms: u32) -> Result<Option<AudioBuffer>, DecodeEnd> {
        if self.left_ms == 0 {
            return Ok(None);
        }
        let n = self.left_ms.min(u64::from(max_ms));
        self.left_ms -= n;
        Ok(Some(AudioBuffer::from_16k_mono(vec![
            self.mark;
            n as usize * 16
        ])))
    }
}

/// A fake-engine pass with its gate.
#[derive(Clone)]
struct Gated {
    engine: Arc<Engine>,
    rec: Arc<Rec>,
    port: Arc<FakePort>,
    pause: Arc<Pause>,
    local_server: bool,
    base_url: String,
    /// The length of each fake track: [`CALL_MS`], one chunk, unless [`Gated::tracks`] says.
    track_ms: u64,
}

impl Gated {
    fn new(local_server: bool, pause: Arc<Pause>, engine: Arc<Engine>) -> Gated {
        let port = FakePort::new(final_settings(CallEngine::LocalServer, NEW_URL, "model-a"));
        Gated::on_port(port, local_server, pause, engine)
    }

    fn on_port(
        port: Arc<FakePort>,
        local_server: bool,
        pause: Arc<Pause>,
        engine: Arc<Engine>,
    ) -> Gated {
        Gated {
            engine,
            rec: Arc::new(Rec::default()),
            port,
            pause,
            local_server,
            base_url: check_base_url(NEW_URL).expect("a url").as_str().to_string(),
            track_ms: CALL_MS,
        }
    }

    /// The same pass over fake tracks of `ms` each instead of [`CALL_MS`].
    fn tracks(mut self, ms: u64) -> Gated {
        self.track_ms = ms;
        self
    }

    fn run(&self, call: PassCall) -> PassOutcome {
        let sources = PassSources {
            mic: Box::new(Dec {
                mark: MIC_MARK,
                left_ms: self.track_ms,
            }),
            system: Box::new(Dec {
                mark: SYS_MARK,
                left_ms: self.track_ms,
            }),
        };
        let deps = PassDeps {
            primary: Some(Arc::new(EverywhereSpans)),
            events: &*self.rec,
            clock: Arc::new(SystemMonotonic),
        };
        let gate = PassGate {
            settings: self.port.clone(),
            pause: self.pause.clone(),
            local_server: self.local_server,
            base_url: self.base_url.clone(),
            cancel: CancelToken::new(),
        };
        run_pass_with_gate(
            call,
            &*self.engine,
            &request(),
            EngineRef::new("api", "model-a"),
            sources,
            deps,
            gate,
        )
    }

    /// The pass over `call`, on its own thread and bounded by [`SLOW`]: a pass that waits
    /// forever fails the test instead of hanging the binary.
    fn call(&self, call: &Call) -> PassOutcome {
        let worker = {
            let (gated, pass) = (self.clone(), pass_of(call));
            thread::spawn(move || gated.run(pass))
        };
        wait_up_to("the pass ended", SLOW, || worker.is_finished());
        worker.join().expect("the pass thread")
    }
}

/// How many chunks a pass over the fake tracks sends (one per track).
fn chunk_count() -> usize {
    let call = make_call(1_000, |_| {});
    let gated = Gated::new(false, Pause::new(false), Engine::new(0));
    assert_eq!(gated.call(&call).outcome, FinalOutcome::Ready);
    gated.engine.sent().len()
}

fn pass_of(call: &Call) -> PassCall {
    PassCall {
        dir: call.dir.clone(),
        meta: call.meta.clone(),
    }
}

/// The production runner over `port` and `pause`, reporting to `rec`, with `key-a` for the API.
fn runner(port: &Arc<FakePort>, pause: &Arc<Pause>, rec: &Arc<Rec>) -> Arc<ApiPassRunner> {
    let creds = Arc::new(FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, "key-a"));
    Arc::new(ApiPassRunner::new(
        port.clone(),
        creds,
        Some(Arc::new(AmpSpans)),
        rec.clone(),
        Arc::new(SystemMonotonic),
        pause.clone(),
    ))
}

fn queue_of(call: &Call, runner: Arc<ApiPassRunner>) -> PassQueue {
    let store = Arc::new(CallStore::new(
        Arc::new(FsCallRoots::new(call.tmp.path().join("calls"))),
        Arc::new(SystemMonotonic),
    ));
    PassQueue::new(store, runner)
}

fn failed(reason: FailReason) -> Option<FinalOutcome> {
    Some(FinalOutcome::Failed { reason })
}

/// Waits, bounded by `budget`, for the queue to go idle: a pass that waits forever fails the
/// test instead of hanging the binary. Pair it with an [`Unpause`] declared after the queue,
/// so the way out of a failed test ends the pause before the queue's drop joins its worker.
fn go_idle(queue: &Arc<PassQueue>, budget: Duration) {
    let idle = queue.clone();
    bounded("the queue went idle", budget, move || idle.wait_idle());
}

const NETWORK: FailReason = FailReason::Network;

// ---- the announce step, over the fake engine ----------------------------------------------

#[test]
fn the_first_send_comes_after_the_notice_and_the_remember() {
    // Acceptance 2 and 5 (T013; contract "Engines"; R8): for a host never announced the order
    // is notice raised, host remembered, audio sent. Shown with the remember call held inside
    // the port: by then the notice is raised and no chunk was sent; once it returns, the
    // chunks go. Bite: a chunk sent first, the notice after the remember, the notice without
    // the remember.
    let call = make_call(1_000, |_| {});
    let gated = Gated::new(false, Pause::new(false), Engine::new(0));
    let host = host_of(NEW_URL);
    let held = gated.port.hold_next_remember();
    // A failed assertion before `held.release()` would leave the pass inside the announce
    // step, holding the process-wide hosts lock: every other test's announce step would
    // wait for it and time out (T-308's mutant run). Released on the way out.
    let _release = Release(held.clone());
    let pass = pass_of(&call);
    let worker = {
        let gated = gated.clone();
        thread::spawn(move || gated.run(pass))
    };
    wait_for("the pass is inside its remember call", || {
        held.entered() >= 1
    });
    assert_eq!(
        gated.rec.announced(),
        vec![host.clone()],
        "the notice is raised before the host is remembered"
    );
    assert!(
        gated.engine.sent().is_empty(),
        "no chunk is sent before the host is remembered"
    );
    held.release();
    wait_up_to("the pass ended after the remember", SLOW, || {
        worker.is_finished()
    });
    assert_eq!(
        worker.join().expect("the pass thread").outcome,
        FinalOutcome::Ready
    );
    assert_eq!(
        gated.rec.announced(),
        vec![host.clone()],
        "once per pass, not before every chunk"
    );
    assert_eq!(gated.port.remembered(), vec![host]);
    assert_eq!(gated.engine.sent().len(), chunk_count());
    assert_eq!(
        gated.pause.asked(),
        0,
        "a pass on the API engine never asks the pause port"
    );
}

#[test]
fn a_host_is_announced_once_over_two_passes_and_not_when_a_call_made_it_known_before_the_first_send(
) {
    // Acceptance 2, 5 and 6: once per host over two passes ("Transcribe again" sends without
    // a second notice and a second remember); and silent for a host a call start remembered
    // after the pass took its snapshot: the gate reads a fresh one (here the pause port's
    // first answer, which the gate asks before the announce step, does what the call start
    // would). Bite: the snapshot of the pass start read for `warned_hosts`, the notice or the
    // remember repeated.
    let call = make_call(1_000, |_| {});
    let gated = Gated::new(false, Pause::new(false), Engine::new(0));
    let host = host_of(NEW_URL);
    assert_eq!(gated.call(&call).outcome, FinalOutcome::Ready);
    assert_eq!(gated.rec.announced(), vec![host.clone()]);
    assert_eq!(gated.port.remembered(), vec![host.clone()]);
    write_meta(&call.dir, &call.meta).expect("meta back to ready-to-transcribe");
    let sent = gated.engine.sent().len();
    assert_eq!(gated.call(&call).outcome, FinalOutcome::Ready);
    assert_eq!(
        gated.rec.announced(),
        vec![host.clone()],
        "not announced again by the second pass"
    );
    assert_eq!(
        gated.port.remembered(),
        vec![host.clone()],
        "not remembered again by the second pass"
    );
    assert!(
        gated.engine.sent().len() > sent,
        "the second pass sent its chunks"
    );

    let port = FakePort::new(final_settings(CallEngine::LocalServer, NEW_URL, "model-a"));
    let pause = Pause::new(false);
    let known = port.clone();
    let text = host.clone();
    pause.on_first_ask(move || {
        known.edit(|s| s.calls.warned_hosts.push(text.clone()));
    });
    let late = Gated::on_port(port.clone(), true, pause.clone(), Engine::new(0));
    let other = make_call(1_000, |_| {});
    assert_eq!(late.call(&other).outcome, FinalOutcome::Ready);
    assert!(
        late.rec.announced().is_empty(),
        "a host known by the first send is not announced: {:?}",
        late.rec.announced()
    );
    assert!(port.remembered().is_empty(), "nor remembered by the pass");
    assert_eq!(late.engine.sent().len(), chunk_count(), "the send goes on");
    assert!(pause.asked() >= 1, "asked before the announce step");
}

#[test]
fn a_failed_host_save_does_not_stop_the_send_and_the_next_pass_announces_again() {
    // Acceptance 3 (T013; FR-031), the failure branch: the port fails the save exactly once
    // (F-024). The notice is raised, nothing is remembered, the send goes on and the pass
    // ends ready; one notice in this pass although it sends several chunks; the next pass
    // announces the host again and this time remembers it. Bite: the failed save ending the
    // pass, the notice withheld, the host counted as remembered, the notice per chunk.
    let call = make_call(1_000, |_| {});
    let gated = Gated::new(false, Pause::new(false), Engine::new(0));
    let host = host_of(NEW_URL);
    gated.port.fail_next_remember();
    assert_eq!(
        gated.call(&call).outcome,
        FinalOutcome::Ready,
        "the pass goes on after the failed save"
    );
    assert_eq!(gated.rec.announced(), vec![host.clone()], "one notice");
    assert!(gated.port.remembered().is_empty(), "nothing was remembered");
    assert_eq!(
        gated.engine.sent().len(),
        chunk_count(),
        "every chunk went out"
    );
    write_meta(&call.dir, &call.meta).expect("meta back to ready-to-transcribe");
    assert_eq!(gated.call(&call).outcome, FinalOutcome::Ready);
    assert_eq!(
        gated.rec.announced(),
        vec![host.clone(), host.clone()],
        "announced again by the next pass"
    );
    assert_eq!(gated.port.remembered(), vec![host], "remembered this time");
}

// ---- the pause, over the fake engine --------------------------------------------------------

#[test]
fn a_pass_paused_from_its_first_chunk_sends_nothing_until_the_pause_ends_and_then_every_chunk_once()
{
    // Acceptance 4 and 5 (T013; "The pause"): while the port says yes no chunk leaves the
    // queue, the pass does not end (the empty-in-flight exit is the trap), the port is asked
    // again and again with the address the pass uses; when it says no the announce step runs
    // and every chunk is sent once and is in the result once. Bite: a chunk sent while
    // paused, the pass ending while paused, the port asked once, the wrong address.
    let call = make_call(1_000, |_| {});
    let pause = Pause::new(true);
    let gated = Gated::new(true, pause.clone(), Engine::new(0));
    let pass = pass_of(&call);
    let worker = {
        let gated = gated.clone();
        thread::spawn(move || gated.run(pass))
    };
    wait_for(
        "the pause port is asked again and again while the pass waits",
        || pause.asked() >= 3,
    );
    assert!(
        gated.engine.sent().is_empty(),
        "no chunk leaves while Subtitles use the server"
    );
    assert!(
        gated.rec.finished().is_none(),
        "the pass does not end while paused"
    );
    assert!(
        gated.rec.announced().is_empty(),
        "first the pause, then the announce"
    );
    let url = gated.base_url.clone();
    assert!(
        pause.asks().iter().all(|a| a == &url),
        "asked with the address the pass uses: {:?}",
        pause.asks()
    );
    pause.set(false);
    wait_up_to("the pass ended after the pause", SLOW, || {
        worker.is_finished()
    });
    let out = worker.join().expect("the pass thread");
    assert_eq!(out.outcome, FinalOutcome::Ready);
    assert_eq!(gated.engine.sent().len(), chunk_count(), "every chunk once");
    assert_eq!(
        segments_of(&call.dir),
        chunk_count(),
        "every chunk in the result"
    );
    assert_eq!(
        gated.rec.announced().len(),
        1,
        "announced once, after the pause"
    );
}

#[test]
fn a_pause_that_begins_with_a_request_in_flight_keeps_its_answer_and_sends_nothing_new() {
    // Acceptance 4 ("The pause"): the pause begins while a request is in flight. The port says
    // no once (the first chunk goes out and blocks in the engine), then yes: when the request
    // answers, its answer counts, no new chunk goes out while the port says yes, and the rest
    // goes once it says no. Bite: the in-flight answer dropped, a chunk sent while paused.
    let call = make_call(1_000, |_| {});
    let pause = Pause::flipping_after(false, 2);
    let engine = Engine::new(1);
    let gated = Gated::new(true, pause.clone(), engine.clone());
    let pass = pass_of(&call);
    let worker = {
        let gated = gated.clone();
        thread::spawn(move || gated.run(pass))
    };
    wait_for(
        "the first chunk is in flight and the pass is paused",
        || engine.entered() == 1 && pause.asked() >= 4,
    );
    assert!(gated.rec.finished().is_none(), "the pass waits");
    let asked = pause.asked();
    engine.open();
    wait_for("the loop went round again after the answer", || {
        pause.asked() >= asked + 3
    });
    assert_eq!(engine.sent().len(), 1, "no new chunk went out while paused");
    pause.set(false);
    wait_up_to("the pass ended after the pause", SLOW, || {
        worker.is_finished()
    });
    let out = worker.join().expect("the pass thread");
    assert_eq!(out.outcome, FinalOutcome::Ready);
    assert_eq!(
        engine.sent().len(),
        chunk_count(),
        "the rest went out after the pause"
    );
    assert_eq!(
        segments_of(&call.dir),
        chunk_count(),
        "the answer of the request in flight counts"
    );
}

#[test]
fn a_failed_answer_taken_during_the_pause_does_not_end_the_pass_while_the_other_track_has_chunks() {
    // Review r1 finding 1 (Acceptance 4: "every chunk is in the result"; the invariant "a
    // paused pass loses no chunk and ends only when both tracks are through or it is
    // cancelled"). The pause begins with a request in flight, and the engine answers it with a
    // failure of the track the pass picked before its gate. Taken in the pause, that answer
    // ends the lane and empties its queue; the pass must go on with the other track: after the
    // pause every chunk of it is sent and in its result, nothing more of the failed track goes
    // out, the failed track's result is `Failed { reason }` and the outcome that failure.
    // Bite: the pass ending on the picked lane's empty queue, which leaves the other track's
    // tail unsent and writes it `Done` with the lines it had so far.
    // Each fake track is two chunks ([`LONG_MS`]): the first chunk of each track goes out at
    // the first two asks and is held by the engine; the third ask begins the pause with the
    // mic's second chunk picked (both second chunks start at the same ms, mic first on a tie);
    // the held mic request is the one that fails.
    let reason = FailReason::Provider;
    // The baseline: the same tracks through a pass that is never paused and all answered.
    let reference = make_call(LONG_MS, |_| {});
    let plain = Gated::new(false, Pause::new(false), Engine::new(0)).tracks(LONG_MS);
    assert_eq!(
        plain.call(&reference).outcome,
        FinalOutcome::Ready,
        "premise"
    );
    let sent = plain.engine.sent();
    let per_track = sent.iter().filter(|t| **t == Track::Mic).count();
    assert_eq!(
        sent.iter().filter(|t| **t == Track::System).count(),
        per_track,
        "premise: both tracks are cut alike: {sent:?}"
    );
    assert!(
        per_track >= 2,
        "premise: several chunks per track: {sent:?}"
    );
    let whole = meta_of(&reference.dir).results.system;
    assert!(
        matches!(whole, TrackResult::Done { .. }),
        "premise: {whole:?}"
    );

    let call = make_call(LONG_MS, |_| {});
    let pause = Pause::flipping_after(false, 3);
    let engine = Engine::failing(2, Track::Mic, reason);
    let gated = Gated::new(true, pause.clone(), engine.clone()).tracks(LONG_MS);
    let pass = pass_of(&call);
    let worker = {
        let gated = gated.clone();
        thread::spawn(move || gated.run(pass))
    };
    wait_for(
        "the first chunk of each track is in flight and the pass is paused",
        || engine.entered() >= 2 && pause.asked() >= 4,
    );
    assert!(gated.rec.finished().is_none(), "the pass waits");
    engine.open();
    wait_for("both held requests decided their answer", || {
        engine.answered() == 2
    });
    // The pause loop takes an answer on its next poll, one ask each: some more rounds leave
    // both time to be taken before the pause ends.
    let asked = pause.asked();
    wait_for("the pause went on for several more polls", || {
        pause.asked() >= asked + 6
    });
    assert_eq!(engine.sent().len(), 2, "no new chunk went out while paused");
    assert!(
        gated.rec.finished().is_none(),
        "the pass does not end while paused, although one track failed"
    );
    pause.set(false);
    wait_up_to("the pass ended after the pause", SLOW, || {
        worker.is_finished()
    });
    let sent = engine.sent();
    let rest = per_track - 1;
    assert_eq!(
        sent.len(),
        2 + rest,
        "after the pause every chunk of the system track is sent: {sent:?}"
    );
    // The two held requests entered the engine in either order.
    let mut held = sent[..2].to_vec();
    held.sort_by_key(|t| *t == Track::System);
    assert_eq!(
        held,
        vec![Track::Mic, Track::System],
        "one chunk of each track went out before the pause"
    );
    assert_eq!(
        sent[2..],
        vec![Track::System; rest],
        "then only the system track's chunks: nothing more of the failed track"
    );
    let out = worker.join().expect("the pass thread");
    assert_eq!(
        out.outcome,
        FinalOutcome::Failed { reason },
        "the outcome is the failed track's reason"
    );
    let meta = meta_of(&call.dir);
    assert_eq!(
        meta.results.mic,
        TrackResult::Failed { reason },
        "the failed track's result"
    );
    assert_eq!(
        meta.results.system, whole,
        "every segment of the system track is in the pass's result, as where nothing failed"
    );
}

#[test]
fn a_pass_on_the_api_engine_never_waits_for_the_pause_port() {
    // Acceptance 4 (T013): only a pass on a local server asks; one on the API engine sends
    // everything although the port would say yes. Bite: the port asked by every pass.
    let call = make_call(1_000, |_| {});
    let pause = Pause::new(true);
    let gated = Gated::new(false, pause.clone(), Engine::new(0));
    assert_eq!(gated.call(&call).outcome, FinalOutcome::Ready);
    assert_eq!(pause.asked(), 0, "never asked");
    assert_eq!(gated.engine.sent().len(), chunk_count());
    assert_eq!(segments_of(&call.dir), chunk_count());
}

// ---- the announce step, through the production runner ---------------------------------------

#[test]
fn a_pass_announces_a_new_host_once_before_the_send_and_remembers_it() {
    // Acceptance 2, 5 and 9 (T013, T014): through `ApiPassRunner` and `PassQueue`, a host
    // never announced is announced before the first send and remembered; the send goes on
    // (it fails: the name does not resolve); "Transcribe again" finds the host known; the host
    // is in no log line; a pass on the API engine never asks the pause port. Bite: the notice
    // at pass end, after the send; the notice again on the second pass; a log line with the
    // host.
    let os = OsAnswer::unresolvable();
    let call = tone_call();
    let port = FakePort::new(api_settings_at(&os));
    let pause = Pause::new(true);
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(&call, runner(&port, &pause, &rec)));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&call.dir);
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(
        rec.finished(),
        failed(NETWORK),
        "the send went on after the notice"
    );
    assert_eq!(
        rec.announced(),
        vec![os.host.clone()],
        "announced once, before the send"
    );
    assert_eq!(
        rec.notices(),
        vec![
            CallNotice::ProviderNotice {
                host: provider_host_of(&format!("http://{}/v1", os.host)).expect("a provider host")
            },
            CallNotice::PassFailed { reason: NETWORK },
        ],
        "the notice first, the failure of the send after"
    );
    assert_eq!(port.remembered(), vec![os.host.clone()]);
    assert!(
        !rec.text().contains(&os.host),
        "the host is in no log line: {}",
        rec.text()
    );
    assert_eq!(pause.asked(), 0, "an API pass never asks the pause port");

    assert_eq!(queue.transcribe(&call.dir), Ok(()));
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(rec.announced().len(), 1, "known now: not announced again");
    assert_eq!(port.remembered().len(), 1, "nor remembered again");
    assert_eq!(rec.finished(), failed(NETWORK), "the second pass sent too");
    assert!(!rec.text().contains(&os.host), "the host is in no log line");
}

#[test]
fn transcribe_again_and_a_queued_pass_announce_a_never_announced_host_too() {
    // Acceptance 2 (T013): every path to a pass goes through the gate: a queued pass (the
    // stop path's `enqueue`) and "Transcribe again" after the address changed. A pass on a
    // loopback local server announces nothing. Bite: the gate on the stop path only.
    let os = OsAnswer::unresolvable();
    let pause = Pause::new(false);

    let queued = tone_call();
    let port = FakePort::new(api_settings_at(&os));
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(&queued, runner(&port, &pause, &rec)));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&queued.dir);
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(rec.finished(), failed(NETWORK), "the queued pass sent");
    assert_eq!(
        rec.announced(),
        vec![os.host.clone()],
        "a queued pass announces"
    );
    assert_eq!(port.remembered(), vec![os.host.clone()]);

    let server = Mocked::start(TimedReply);
    let again = tone_call();
    let port = FakePort::new(final_settings(
        CallEngine::LocalServer,
        &server.uri(),
        "model-b",
    ));
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(&again, runner(&port, &pause, &rec)));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&again.dir);
    go_idle(&queue, SLOW);
    assert_eq!(rec.finished(), Some(FinalOutcome::Ready), "premise");
    assert!(
        rec.announced().is_empty(),
        "a loopback host is never announced"
    );
    assert!(port.remembered().is_empty());
    port.edit(|s| {
        s.calls.final_engine = CallEngine::Api;
        s.api.base_url = format!("http://{}/v1", os.host);
        s.api.model = "model-a".to_string();
        s.timeouts = api_settings_at(&os).timeouts;
    });
    assert_eq!(queue.transcribe(&again.dir), Ok(()));
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(rec.finished(), failed(NETWORK), "'Transcribe again' sent");
    assert_eq!(
        rec.announced(),
        vec![os.host.clone()],
        "'Transcribe again' announces the new host"
    );
    assert_eq!(port.remembered(), vec![os.host.clone()]);
    assert_eq!(
        meta_of(&again.dir).engines.transcription,
        Some(EngineRef::new("api", "model-a")),
        "the pass names the engine it used at its own start"
    );
}

#[test]
fn a_failed_host_save_does_not_stop_the_send_and_the_host_is_announced_again_by_the_next_pass() {
    // Acceptance 3 through the production runner: the port fails the save exactly once; the
    // notice is raised, the send goes on, nothing is remembered; the next pass announces the
    // host again and remembers it. Bite: the failed save ending the pass or withholding the
    // notice; the host counted as remembered.
    let os = OsAnswer::unresolvable();
    let call = tone_call();
    let port = FakePort::new(api_settings_at(&os));
    port.fail_next_remember();
    let pause = Pause::new(false);
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(&call, runner(&port, &pause, &rec)));
    let _unpause = Unpause(pause);
    queue.enqueue(&call.dir);
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(
        rec.finished(),
        failed(NETWORK),
        "the send went on after the failed save"
    );
    assert_eq!(
        rec.announced(),
        vec![os.host.clone()],
        "one notice in this pass"
    );
    assert!(port.remembered().is_empty(), "nothing was remembered");
    assert_eq!(queue.transcribe(&call.dir), Ok(()));
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(
        rec.announced(),
        vec![os.host.clone(), os.host.clone()],
        "shown again by the next pass"
    );
    assert_eq!(port.remembered(), vec![os.host.clone()]);
    assert!(!rec.text().contains(&os.host), "the host is in no log line");
}

#[test]
fn nothing_is_announced_for_an_unusable_engine_a_cancelled_pass_or_a_silent_call() {
    // Acceptance 2 and 9 (T013; "Order, and OQ-93"): the notice comes at the first real send.
    // An engine that cannot be built, a pass cancelled before its first chunk and a call with
    // no speech announce nothing and remember nothing. Bite: the notice at pass start.
    let os = OsAnswer::unresolvable();
    let pause = Pause::new(false);

    let call = tone_call();
    let port = FakePort::new(api_settings_at(&os));
    let rec = Arc::new(Rec::default());
    let keyless = Arc::new(FakeCredentialStore::new());
    let keyless_runner = Arc::new(ApiPassRunner::new(
        port.clone(),
        keyless,
        Some(Arc::new(AmpSpans)),
        rec.clone(),
        Arc::new(SystemMonotonic),
        pause.clone(),
    ));
    keyless_runner.run(&call.dir, &CancelToken::new());
    assert_eq!(rec.finished(), failed(FailReason::EngineNotSetUp));
    assert_eq!(
        rec.notices(),
        vec![CallNotice::PassFailed {
            reason: FailReason::EngineNotSetUp
        }]
    );
    assert!(port.remembered().is_empty());

    let cancelled = tone_call();
    let port = FakePort::new(api_settings_at(&os));
    let rec = Arc::new(Rec::default());
    let cancelled_runner = runner(&port, &pause, &rec);
    let flag = CancelToken::new();
    flag.cancel();
    cancelled_runner.run(&cancelled.dir, &flag);
    assert_eq!(rec.finished(), Some(FinalOutcome::Cancelled));
    assert_eq!(rec.notices().len(), 0, "a cancelled pass sends no notice");
    assert!(port.remembered().is_empty());
    assert_eq!(meta_of(&cancelled.dir).state, CallState::ReadyToTranscribe);

    let silent = quiet_call();
    let port = FakePort::new(api_settings_at(&os));
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(&silent, runner(&port, &pause, &rec)));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&silent.dir);
    go_idle(&queue, SLOW);
    assert_eq!(
        rec.finished(),
        Some(FinalOutcome::Ready),
        "a silent call is ready"
    );
    assert!(
        rec.announced().is_empty(),
        "nothing was sent, so nothing announced"
    );
    assert!(port.remembered().is_empty());
}

#[test]
fn a_call_start_and_a_pass_at_the_same_time_announce_the_host_once() {
    // Acceptance 2, 5 (T013; "When settings are read, and announcing once"): the race of a
    // call start against a pass on one host. The pass (a local server at the host) is held
    // inside its first pause-port ask, right before the announce step; the call start is held
    // inside its remember call; the pass is let go and waits (the shared step's lock, held by
    // the start); once the start returns the pass finds the host known: announced once and
    // remembered once in all. (Both holds are released on the way out, so a pass that pushes
    // its notice fails the assertion instead of leaving the rig's drop or the queue's drop
    // waiting.) Bite: the pass announcing from a check made outside the lock; the pass pushing
    // its notice although the start is remembering.
    let os = OsAnswer::unresolvable();
    let call = tone_call();
    let rig = CallRig::with(|s| {
        s.calls.final_engine = CallEngine::LocalServer;
        s.local_server.base_url = format!("http://{}/v1", os.host);
        s.timeouts = api_settings_at(&os).timeouts;
    });
    let rec = Arc::new(Rec::default());
    let pause = Pause::new(false);
    let creds = Arc::new(FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, "key-a"));
    let runner = Arc::new(ApiPassRunner::new(
        rig.port.clone(),
        creds,
        Some(Arc::new(AmpSpans)),
        rec.clone(),
        Arc::new(SystemMonotonic),
        pause.clone(),
    ));
    let queue = Arc::new(queue_of(&call, runner));
    let remembering = rig.port.hold_next_remember();
    let _release = Release(remembering.clone());
    let asking = pause.hold_next_ask();
    let _asking = Release(asking.clone());
    queue.enqueue(&call.dir);
    wait_up_to("the pass is inside its pause-port ask", SLOW, || {
        asking.entered() >= 1
    });
    assert_eq!(
        meta_of(&call.dir).state,
        CallState::Transcribing,
        "the pass runs: it wrote transcribing before its first ask"
    );
    let session = rig.session.clone();
    let start = thread::spawn(move || session.toggle_record(true, CallSource::Tray));
    wait_up_to("the call start is inside its remember call", SLOW, || {
        remembering.entered() >= 1
    });
    asking.release();
    assert!(
        holds_briefly(|| rec.announced().is_empty() && rec.finished().is_none()),
        "the pass waits at its gate while the start remembers: announced {:?}, finished {:?}",
        rec.announced(),
        rec.finished()
    );
    remembering.release();
    assert_eq!(start.join().expect("the session thread"), Toggled::Started);
    go_idle(&queue, PASS_BUDGET);
    assert_eq!(
        rec.finished(),
        failed(NETWORK),
        "the pass sent after the start"
    );
    assert!(
        rec.announced().is_empty(),
        "the pass found the host known: {:?}",
        rec.announced()
    );
    let announced = rig
        .indicator
        .states()
        .iter()
        .filter(|s| {
            s.warnings
                .iter()
                .any(|w| w.kind == WarningKind::ProviderNotice)
        })
        .count();
    assert!(announced >= 1, "the call start announced the host");
    assert_eq!(
        rig.port.remembered(),
        vec![os.host.clone()],
        "remembered once, by the call start"
    );
    rig.session.stop(StopReason::User);
    assert!(!rec.text().contains(&os.host), "the host is in no log line");
    for raw in diag_support::all_lines(&rig.logs) {
        assert!(!raw.contains(&os.host), "a host reached the log: {raw}");
    }
}

// ---- the pause, through the production runner ------------------------------------------------

#[test]
fn while_subtitles_use_the_local_server_a_pass_sends_no_new_chunk_and_resumes_by_itself() {
    // Acceptance 4 (T013): a pass on a local server while the port says yes sends nothing
    // and does not end; asked with the server's address; when the port says no it resumes by
    // itself and every chunk is sent once and is in the result once (the reference: the same
    // audio, unpaused). Bite: a request while paused, the pass ending with chunks missing,
    // the port asked with the settings' raw text or once only.
    let server = Mocked::start(TimedReply);
    let reference = tone_call();
    let still = Pause::new(false);
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(
        &reference,
        runner(
            &FakePort::new(final_settings(
                CallEngine::LocalServer,
                &server.uri(),
                "model-b",
            )),
            &still,
            &rec,
        ),
    ));
    let _unpause = Unpause(still);
    queue.enqueue(&reference.dir);
    go_idle(&queue, SLOW);
    assert_eq!(rec.finished(), Some(FinalOutcome::Ready), "premise");
    let chunks = server.requests().len();
    assert!(chunks >= 2, "premise: several chunks: {chunks}");

    let call = tone_call();
    let pause = Pause::new(true);
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(
        &call,
        runner(
            &FakePort::new(final_settings(
                CallEngine::LocalServer,
                &server.uri(),
                "model-b",
            )),
            &pause,
            &rec,
        ),
    ));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&call.dir);
    wait_for(
        "the pause port is asked again and again while the pass waits",
        || pause.asked() >= 3,
    );
    assert_eq!(
        server.requests().len(),
        chunks,
        "no request while Subtitles use the server"
    );
    assert!(
        rec.finished().is_none(),
        "the pass does not end while paused"
    );
    let url = check_base_url(&server.uri())
        .expect("a url")
        .as_str()
        .to_string();
    assert!(
        pause.asks().iter().all(|a| a == &url),
        "asked with the address the pass uses: {:?}",
        pause.asks()
    );
    pause.set(false);
    go_idle(&queue, SLOW);
    assert_eq!(rec.finished(), Some(FinalOutcome::Ready));
    assert_eq!(
        server.requests().len() - chunks,
        chunks,
        "every chunk went out once the pause ended"
    );
    assert_eq!(
        segments_of(&call.dir),
        segments_of(&reference.dir),
        "every chunk is in the result"
    );
    assert!(
        rec.announced().is_empty(),
        "a loopback host is never announced"
    );
}

#[test]
fn a_pass_on_the_api_engine_does_not_wait_while_the_pause_port_says_yes() {
    // Acceptance 4 (T013): a pass on another engine (the API engine, here at the loopback
    // mock) does not wait although the port would say yes, and never asks.
    let server = Mocked::start(TimedReply);
    let call = tone_call();
    let pause = Pause::new(true);
    let rec = Arc::new(Rec::default());
    let queue = Arc::new(queue_of(
        &call,
        runner(
            &FakePort::new(final_settings(CallEngine::Api, &server.uri(), "model-a")),
            &pause,
            &rec,
        ),
    ));
    let _unpause = Unpause(pause.clone());
    queue.enqueue(&call.dir);
    go_idle(&queue, SLOW);
    assert_eq!(rec.finished(), Some(FinalOutcome::Ready));
    assert!(!server.requests().is_empty());
    assert_eq!(pause.asked(), 0, "never asked");
    assert_eq!(
        meta_of(&call.dir).engines.transcription,
        Some(EngineRef::new("api", "model-a"))
    );
}

#[test]
fn cancel_delete_and_drop_each_return_during_a_pause_and_a_cancelled_call_can_be_transcribed_again()
{
    // Acceptance 4, the failure branch (T013; "The pause"; FR-037): during a pause, cancel,
    // delete and dropping the queue each return once the pass saw the token (one poll, nothing
    // in flight), each as a cancelled pass of today; the cancelled call can be transcribed
    // again once the pause is over. Bite: a cancel that waits for the pause to end, a delete
    // that leaves the pass running, a drop that returns before the pass ended. Each call runs
    // on its own thread behind a bounded wait, so a pass that never sees the token fails the
    // test instead of hanging the binary.
    let server = Mocked::start(TimedReply);
    let pause = Pause::new(true);
    let settings = final_settings(CallEngine::LocalServer, &server.uri(), "model-b");
    // A queue over `call` whose pass is paused.
    let paused_queue = |call: &Call, rec: &Arc<Rec>| {
        let queue = Arc::new(queue_of(
            call,
            runner(&FakePort::new(settings.clone()), &pause, rec),
        ));
        let before = pause.asked();
        queue.enqueue(&call.dir);
        wait_for("the pass is paused", || pause.asked() >= before + 2);
        queue
    };
    let finishes = |rec: &Rec| {
        rec.logs()
            .iter()
            .filter(|e| matches!(e, LogEvent::FinalPassFinished { .. }))
            .count()
    };

    // Cancel.
    let call = tone_call();
    let rec = Arc::new(Rec::default());
    let queue = paused_queue(&call, &rec);
    let canceller = {
        let (queue, dir) = (queue.clone(), call.dir.clone());
        thread::spawn(move || queue.cancel(&dir))
    };
    wait_up_to("the cancelled pass ended", SLOW, || finishes(&rec) == 1);
    wait_up_to("cancel returned", SLOW, || canceller.is_finished());
    canceller.join().expect("the cancel thread");
    assert_eq!(rec.finished(), Some(FinalOutcome::Cancelled));
    assert_eq!(rec.notices().len(), 0, "a cancelled pass sends no notice");
    let meta = meta_of(&call.dir);
    assert_eq!(meta.state, CallState::ReadyToTranscribe);
    assert_eq!(meta.results.mic, TrackResult::Pending);
    assert_eq!(server.requests().len(), 0, "nothing was sent");
    assert_eq!(queue.position(&call.dir), QueuePosition::Absent);
    pause.set(false);
    assert_eq!(queue.transcribe(&call.dir), Ok(()));
    go_idle(&queue, SLOW);
    assert_eq!(
        meta_of(&call.dir).state,
        CallState::Ready,
        "transcribed again"
    );
    let sent = server.requests().len();
    assert!(sent >= 2, "the redo sent its chunks: {sent}");

    // Delete.
    let doomed = tone_call();
    pause.set(true);
    let rec = Arc::new(Rec::default());
    let queue = paused_queue(&doomed, &rec);
    let deleter = {
        let root = wire_root_of(doomed.dir.parent().expect("the calls root"));
        let id = doomed.meta.id.as_str().to_string();
        let queue = queue.clone();
        thread::spawn(move || queue.delete(&defaults(None).calls, &root, &id, &StdFolderDeleter))
    };
    wait_up_to("the deleted call's pass ended", SLOW, || {
        finishes(&rec) == 1
    });
    wait_up_to("delete returned", SLOW, || deleter.is_finished());
    assert_eq!(
        deleter.join().expect("the delete thread"),
        Ok(()),
        "delete returns once the pass ended"
    );
    assert!(!doomed.dir.exists(), "the folder is gone");
    assert_eq!(rec.finished(), Some(FinalOutcome::Cancelled));
    assert_eq!(
        server.requests().len(),
        sent,
        "the deleted call's pass sent nothing"
    );

    // Drop.
    let dropped = tone_call();
    let rec = Arc::new(Rec::default());
    let queue = paused_queue(&dropped, &rec);
    let dropper = thread::spawn(move || drop(queue));
    wait_up_to("the dropped queue's pass ended", SLOW, || {
        finishes(&rec) == 1
    });
    wait_up_to("drop returned", SLOW, || dropper.is_finished());
    dropper.join().expect("the drop thread");
    assert_eq!(
        rec.finished(),
        Some(FinalOutcome::Cancelled),
        "the drop returned after the pass ended"
    );
    assert_eq!(
        meta_of(&dropped.dir).state,
        CallState::ReadyToTranscribe,
        "back as a cancelled pass leaves it"
    );
    assert_eq!(server.requests().len(), sent, "nothing was sent");
}

/// The wire form of a calls root (the storage module's own).
fn wire_root_of(root: &Path) -> String {
    voicen_core::call::storage::wire_root(root)
}
