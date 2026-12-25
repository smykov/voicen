//! T-051: the platform-free dictation session (`voicen_core::dictation`) over fakes
//! (T-051 Acceptance 1-3; Investigation red-test table, rows 1-19).
//!
//! Every session is built from the real `SettingsService` (fake file, fake
//! credential store holding the key), `FakeAudioSource`, a fake engine factory
//! (`SessionDeps::engine_factory`: no network, F-004/F-005), `FakeClipboard` /
//! `FakePaster` (a non-elevated start window), `FakeIndicator`,
//! `FakeShellRequests` and one `RecordingObserver`.
//!
//! Instants come from `common::timing` (T-080 I2): deterministic tests stamp the
//! caller's events in the past (`past()`), so they stay ordered against the
//! worker's real job-end instants. A message raised at such an instant has already
//! expired, so those tests match messages without their `until`, or raise the
//! message at `now()` and allow the timer's expiry only once its 3 s have passed
//! (`settled`). The real-time tests (message expiry, timer re-arm,
//! `RealtimeSource`) check recorded instants only from below (an expiry never
//! before its `until`) and by order; a late or missing expiry shows as the wrong
//! overlay sequence or no `Hidden` within `BUDGET`, never as a wall-clock ceiling.
//! A verdict that needs the test thread to act before a timer fires checks that
//! premise with `passed` and re-runs or skips the scenario (`with_premise`, T-110),
//! so a host stall gives no verdict rather than a red.
//! Everything that waits on the session's threads is bounded by `BUDGET`, so a
//! broken session fails instead of hanging.
//! Fake data only: example.com, `sk-test-SECRET`.

mod call_support;
mod common;
mod diag_support;

use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::timing::{ago, at_least, between, now, passed, skip, try_ago, with_premise};

use voicen_core::audio::{wav, AudioBuffer};
use voicen_core::autostart::FakeAutostart;
use voicen_core::clock::FakeClock;
use voicen_core::delivery::{DeliveryResult, MODIFIER_WAIT};
use voicen_core::diag::{LogConfig, LogObserver};
use voicen_core::dictation::{DictationSession, SessionDeps};
use voicen_core::engine::{Engine, TranscribeRequest};
use voicen_core::events::{
    DeviceKind, DictationEvent, OutcomeCode, PipelineObserver, RecordingObserver, WarningCode,
};
use voicen_core::failure::{FailureReason, TimeoutOrigin};
use voicen_core::hotkey_registrar::FakeHotkeyRegistrar;
use voicen_core::i18n;
use voicen_core::models::FakeDownloadedModels;
use voicen_core::pipeline::{EngineFactory, PipelineDeps};
use voicen_core::platform::{
    AudioSource, Clipboard, ClipboardError, FakeAudioSource, FakeCancelKey, FakeClipboard,
    FakeIndicator, FakeNotifier, FakePaster, FakeShellRequests, FakeTempAudioStore, FrameChunk,
    FrameSink, Indicator, IndicatorCall, Notifier, PasteError, Paster, PasterCall, PendingId,
    ShellRequestCall, ShellRequests, StartWindow, StoreCall, TempAudioStore, ToastAction,
    WindowRef,
};
use voicen_core::platform::{DeviceId, InputDevice};
use voicen_core::post_process::PassThrough;
use voicen_core::recording::{
    CaptureError, MicCause, OverlayState, RecordingEnd, TrayState, MAX_LENGTH, MESSAGE_DURATION,
};
use voicen_core::secrets::{CredentialStore, FakeCredentialStore, KeyEdits, KeySlot};
use voicen_core::settings::file::FakeSettingsFile;
use voicen_core::settings::gate::{Blocked, SettingsTab};
use voicen_core::settings::service::{SaveOutcome, SaveRequest, SettingsDeps, SettingsService};
use voicen_core::settings::{defaults, EngineKind, FieldId, LoadOutcome, Mode, Settings};
use voicen_core::test_support::realtime::{read_wav, RealtimeSource};
use voicen_core::test_support::{fixtures, TempDir};
use voicen_core::vad::{EnergyDetector, SpeechDetector, SpeechGate};

const KEY: &str = "sk-test-SECRET";
const OS: Option<&str> = Some("en-US");
const TEXT: &str = "hello from the fake engine";
const W1: WindowRef = WindowRef(0x0001_0051);
const W2: WindowRef = WindowRef(0x0001_0052);
/// Upper bound on anything that waits for the session's threads.
const BUDGET: Duration = Duration::from_secs(10);

/// A local-server URL the fake engine factory records but nothing ever contacts
/// (TEST-NET-2, RFC 5737; not an OS-answer target: no connect is made, T-080).
const NEVER_CONTACTED_URL: &str = "http://198.51.100.9:9/v1";
/// Where the fake capture stamps the first frame, after the press.
const FIRST_FRAME: Duration = Duration::from_millis(40);

// ---- harness ------------------------------------------------------------------

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A caller instant one minute ago: later test instants (up to ~30 s on) stay
/// before the worker's real job-end instants.
fn past() -> Instant {
    ago(Duration::from_secs(60))
}

fn window(handle: WindowRef) -> StartWindow {
    StartWindow {
        handle,
        process_id: 4242,
        elevated: false,
    }
}

fn api_settings() -> Settings {
    let mut s = defaults(OS);
    s.engine = EngineKind::Api;
    s.api.base_url = "https://api.example.com/v1".to_string();
    s.speech_language = None;
    s.auto_paste = true;
    s
}

fn energy_gate() -> SpeechGate {
    SpeechGate::new(
        Ok(Box::new(EnergyDetector::new()) as Box<dyn SpeechDetector>),
        EnergyDetector::new(),
    )
}

/// Polls `cond` every 5 ms until it holds or `BUDGET` has passed.
fn eventually(cond: impl FnMut() -> bool) -> bool {
    common::timing::eventually(BUDGET, cond)
}

/// `calls` without a trailing timer expiry (`hidden`) once the message raised at
/// `raised` may have expired, so an immediate check does not race the timer on a
/// slow machine. Before its 3 s have passed an expiry cannot be there.
fn settled<T: PartialEq>(mut calls: Vec<T>, hidden: T, raised: Instant) -> Vec<T> {
    if passed(raised, MESSAGE_DURATION) && calls.last() == Some(&hidden) {
        calls.pop();
    }
    calls
}

/// The "microphone unavailable" overlay with the catalog id of its reason
/// (contracts/messages.md), spelled here, not derived from the code under test.
fn mic_message(reason: &str, until: Instant) -> OverlayState {
    OverlayState::Message {
        id: i18n::FAILURE_MICROPHONE_UNAVAILABLE,
        params: vec![("reason", reason.to_string())],
        until,
    }
}

/// The same message at any `until` (raised at a past instant, it may be expired).
fn is_mic_message(o: &OverlayState, reason: &str) -> bool {
    matches!(o, OverlayState::Message { id, params, .. }
        if *id == i18n::FAILURE_MICROPHONE_UNAVAILABLE
            && *params == vec![("reason", reason.to_string())])
}

fn job_count(events: &[DictationEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, DictationEvent::JobFinished { .. }))
        .count()
}

/// `(duration_ms, end)` of every `RecordingEnded`.
fn recording_ends(events: &[DictationEvent]) -> Vec<(u64, RecordingEnd)> {
    events
        .iter()
        .filter_map(|e| match e {
            DictationEvent::RecordingEnded {
                duration_ms, end, ..
            } => Some((*duration_ms, *end)),
            _ => None,
        })
        .collect()
}

fn capture_failures(events: &[DictationEvent]) -> Vec<MicCause> {
    events
        .iter()
        .filter_map(|e| match e {
            DictationEvent::CaptureFailed { cause, .. } => Some(*cause),
            _ => None,
        })
        .collect()
}

fn delivery_events(events: &[DictationEvent]) -> Vec<DeliveryResult> {
    events
        .iter()
        .filter_map(|e| match e {
            DictationEvent::Delivered { result, .. } => Some(*result),
            _ => None,
        })
        .collect()
}

fn pasted_into(w: WindowRef) -> Vec<PasterCall> {
    vec![
        PasterCall::CaptureStartWindow,
        PasterCall::WaitModifiersReleased(MODIFIER_WAIT),
        PasterCall::IsInFront(w),
        PasterCall::SendCtrlV,
    ]
}

// ---- fake engine ----------------------------------------------------------------

type Reply = Box<dyn Fn(&AudioBuffer) -> Result<String, FailureReason> + Send + Sync>;

/// What the fake factory and its engines saw.
#[derive(Default)]
struct EngineLog {
    factory_calls: AtomicUsize,
    settings: Mutex<Vec<Settings>>,
    /// The sample count of each audio `transcribe` got, in call order.
    transcribed: Mutex<Vec<usize>>,
    /// The request of each `transcribe` (T-007: the durations a retry used).
    requests: Mutex<Vec<TranscribeRequest>>,
}

impl EngineLog {
    fn factory_calls(&self) -> usize {
        self.factory_calls.load(Ordering::SeqCst)
    }
    fn settings(&self) -> Vec<Settings> {
        lock(&self.settings).clone()
    }
    fn transcribed(&self) -> Vec<usize> {
        lock(&self.transcribed).clone()
    }
    fn requests(&self) -> Vec<TranscribeRequest> {
        lock(&self.requests).clone()
    }
}

struct FnEngine {
    reply: Arc<Reply>,
    log: Arc<EngineLog>,
}

impl Engine for FnEngine {
    fn kind(&self) -> &'static str {
        "fake"
    }
    fn transcribe(
        &self,
        audio: &AudioBuffer,
        req: &TranscribeRequest,
    ) -> Result<String, FailureReason> {
        lock(&self.log.requests).push(req.clone());
        lock(&self.log.transcribed).push(audio.samples().len());
        (self.reply)(audio)
    }
}

fn engine_factory(log: &Arc<EngineLog>, reply: Reply) -> Box<EngineFactory> {
    let log = Arc::clone(log);
    let reply = Arc::new(reply);
    Box::new(move |settings: &Settings, _creds: &dyn CredentialStore| {
        log.factory_calls.fetch_add(1, Ordering::SeqCst);
        lock(&log.settings).push(settings.clone());
        Ok(Box::new(FnEngine {
            reply: Arc::clone(&reply),
            log: Arc::clone(&log),
        }) as Box<dyn Engine>)
    })
}

fn always(text: &str) -> Reply {
    let text = text.to_string();
    Box::new(move |_| Ok(text.clone()))
}

/// One reply per `transcribe` call, in order (the last one repeats).
fn in_order(replies: Vec<Result<String, FailureReason>>) -> Reply {
    let queue = Mutex::new(VecDeque::from(replies));
    Box::new(move |_| {
        let mut q = lock(&queue);
        if q.len() > 1 {
            q.pop_front().expect("non-empty")
        } else {
            q.front().cloned().expect("at least one reply")
        }
    })
}

/// Replies by audio length (`texts`); the job whose audio has `slow_len` samples
/// signals `entered` and then blocks until `go` (bounded by `BUDGET`).
struct Gated {
    reply: Reply,
    entered: mpsc::Receiver<()>,
    go: mpsc::Sender<()>,
}

fn gated(slow_len: usize, texts: &[(usize, &str)]) -> Gated {
    let (entered_tx, entered) = mpsc::channel::<()>();
    let (go, go_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    let texts: Vec<(usize, String)> = texts.iter().map(|(n, t)| (*n, t.to_string())).collect();
    let reply: Reply = Box::new(move |audio: &AudioBuffer| {
        let n = audio.samples().len();
        if n == slow_len {
            let _ = lock(&entered_tx).send(());
            let _ = lock(&go_rx).recv_timeout(BUDGET);
        }
        Ok(texts
            .iter()
            .find(|(len, _)| *len == n)
            .map(|(_, t)| t.clone())
            .unwrap_or_else(|| format!("unexpected audio of {n} samples")))
    });
    Gated { reply, entered, go }
}

/// Three speech recordings of distinct lengths (3 s, 2 s, 1.5 s), so the engine can
/// tell them apart; each premise checked (P-005).
fn three_recordings() -> [AudioBuffer; 3] {
    let all = [
        fixtures::speech_3s(),
        fixtures::speech(11, 2.0, 0.0, -12.0),
        fixtures::speech(12, 1.5, 0.0, -12.0),
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(
            EnergyDetector::new().detect(a),
            "premise: recording {i} is speech"
        );
    }
    assert_eq!(
        all.iter().map(|a| a.samples().len()).collect::<Vec<_>>(),
        vec![48_000, 32_000, 24_000],
        "premise: distinct lengths"
    );
    all
}

// ---- instrumented ports -----------------------------------------------------------

/// Clipboard and paster that count deliveries in flight (from the clipboard write
/// to Ctrl+V) and the threads they ran on. `wait_modifiers_released` sleeps 30 ms,
/// so two deliveries that run at once overlap inside it.
#[derive(Default)]
struct Instrumented {
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    texts: Mutex<Vec<String>>,
    threads: Mutex<Vec<ThreadId>>,
    pastes: AtomicUsize,
}

impl Instrumented {
    fn texts(&self) -> Vec<String> {
        lock(&self.texts).clone()
    }
    fn threads(&self) -> Vec<ThreadId> {
        lock(&self.threads).clone()
    }
}

impl Clipboard for Instrumented {
    fn set_text_excluded_from_history(&self, text: &str) -> Result<(), ClipboardError> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(now, Ordering::SeqCst);
        lock(&self.texts).push(text.to_string());
        lock(&self.threads).push(thread::current().id());
        Ok(())
    }
}

impl Paster for Instrumented {
    fn capture_start_window(&self) -> Option<StartWindow> {
        Some(window(W1))
    }
    fn wait_modifiers_released(&self, _max_wait: Duration) -> bool {
        thread::sleep(ms(30));
        true
    }
    fn is_in_front(&self, _w: &StartWindow) -> bool {
        true
    }
    fn send_ctrl_v(&self) -> Result<(), PasteError> {
        self.pastes.fetch_add(1, Ordering::SeqCst);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

/// The indicator and the shell requests in one log, for the order of the blocked
/// actions. T-055: an open request carries the field to focus (`None` for a
/// blocked press).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Tray(TrayState, bool),
    Overlay(OverlayState),
    OpenSettings(SettingsTab, Option<FieldId>),
}

#[derive(Default)]
struct Sequence {
    steps: Mutex<Vec<Step>>,
    /// T-055: when set, `open_settings` calls back into this session
    /// (`tray_menu_opened`) on the calling thread before it records the step, so
    /// a request made while the session lock is held never returns.
    reenter: OnceLock<Weak<DictationSession>>,
}

impl Indicator for Sequence {
    fn set_tray(&self, state: TrayState, retry_available: bool) {
        lock(&self.steps).push(Step::Tray(state, retry_available));
    }
    fn set_overlay(&self, state: &OverlayState) {
        lock(&self.steps).push(Step::Overlay(state.clone()));
    }
}

impl ShellRequests for Sequence {
    fn open_settings(&self, tab: SettingsTab, field: Option<FieldId>) {
        if let Some(session) = self.reenter.get().and_then(Weak::upgrade) {
            session.tray_menu_opened(now());
        }
        lock(&self.steps).push(Step::OpenSettings(tab, field));
    }
}

/// A pending-audio store whose `put_pending` signals `entered` and then blocks until
/// `go` (bounded by `BUDGET`): the pipeline holds its pending-slot lock meanwhile
/// (`Pipeline::keep_pending`).
struct BlockingStore {
    inner: FakeTempAudioStore,
    entered: Mutex<mpsc::Sender<()>>,
    go: Mutex<mpsc::Receiver<()>>,
}

impl BlockingStore {
    fn new() -> (Arc<BlockingStore>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered) = mpsc::channel();
        let (go, go_rx) = mpsc::channel();
        let store = Arc::new(BlockingStore {
            inner: FakeTempAudioStore::new(),
            entered: Mutex::new(entered_tx),
            go: Mutex::new(go_rx),
        });
        (store, entered, go)
    }
}

impl TempAudioStore for BlockingStore {
    fn put_pending(&self, id: PendingId, audio: &AudioBuffer) -> std::io::Result<()> {
        let _ = lock(&self.entered).send(());
        let _ = lock(&self.go).recv_timeout(BUDGET);
        self.inner.put_pending(id, audio)
    }
    fn get_pending(&self, id: PendingId) -> std::io::Result<AudioBuffer> {
        self.inner.get_pending(id)
    }
    fn delete_pending(&self, id: PendingId) -> std::io::Result<()> {
        self.inner.delete_pending(id)
    }
    fn delete_all(&self) -> std::io::Result<()> {
        self.inner.delete_all()
    }
}

/// A microphone whose captures deliver the scripted chunks at once and whose
/// `stop`, for a capture started while `block_stop` is on, signals `entered` and
/// then waits for `go` (bounded by `BUDGET`): it holds a release between the
/// controller's release and its finish.
struct BlockingStopSource {
    chunks: Mutex<Vec<FrameChunk>>,
    block_stop: AtomicBool,
    entered: Mutex<mpsc::Sender<()>>,
    go: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl BlockingStopSource {
    fn new() -> (
        Arc<BlockingStopSource>,
        mpsc::Receiver<()>,
        mpsc::Sender<()>,
    ) {
        let (entered_tx, entered) = mpsc::channel();
        let (go, go_rx) = mpsc::channel();
        let source = Arc::new(BlockingStopSource {
            chunks: Mutex::new(Vec::new()),
            block_stop: AtomicBool::new(false),
            entered: Mutex::new(entered_tx),
            go: Arc::new(Mutex::new(go_rx)),
        });
        (source, entered, go)
    }
}

/// Where a held `stop` reports that it began, and what it waits for.
type StopGate = (mpsc::Sender<()>, Arc<Mutex<mpsc::Receiver<()>>>);

struct BlockingStopCapture {
    gate: Option<StopGate>,
}

impl voicen_core::platform::CaptureHandle for BlockingStopCapture {
    fn stop(self: Box<Self>) -> Result<(), CaptureError> {
        if let Some((entered, go)) = &self.gate {
            let _ = entered.send(());
            let _ = lock(go).recv_timeout(BUDGET);
        }
        Ok(())
    }
}

impl AudioSource for BlockingStopSource {
    fn devices(&self) -> Result<Vec<InputDevice>, CaptureError> {
        Ok(vec![FakeAudioSource::default_device()])
    }

    fn start(
        &self,
        _device: &DeviceId,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Box<dyn voicen_core::platform::CaptureHandle>, CaptureError> {
        for c in lock(&self.chunks).iter() {
            sink.frames(&c.samples, c.rate, c.channels, c.at);
        }
        let gate = self
            .block_stop
            .load(Ordering::SeqCst)
            .then(|| (lock(&self.entered).clone(), Arc::clone(&self.go)));
        Ok(Box::new(BlockingStopCapture { gate }))
    }
}

/// A microphone whose captures deliver the scripted chunks at once and whose
/// `stop`, for a capture started while `panic_stop` is on, panics: an adapter bug
/// on the release path, between the controller's release and its finish.
#[derive(Default)]
struct PanicOnStopSource {
    chunks: Mutex<Vec<FrameChunk>>,
    panic_stop: AtomicBool,
}

struct PanicOnStopCapture {
    panic_stop: bool,
}

impl voicen_core::platform::CaptureHandle for PanicOnStopCapture {
    fn stop(self: Box<Self>) -> Result<(), CaptureError> {
        if self.panic_stop {
            panic!("planted panic in the fake capture's stop");
        }
        Ok(())
    }
}

impl AudioSource for PanicOnStopSource {
    fn devices(&self) -> Result<Vec<InputDevice>, CaptureError> {
        Ok(vec![FakeAudioSource::default_device()])
    }

    fn start(
        &self,
        _device: &DeviceId,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Box<dyn voicen_core::platform::CaptureHandle>, CaptureError> {
        for c in lock(&self.chunks).iter() {
            sink.frames(&c.samples, c.rate, c.channels, c.at);
        }
        Ok(Box::new(PanicOnStopCapture {
            panic_stop: self.panic_stop.load(Ordering::SeqCst),
        }))
    }
}

// ---- the rig ---------------------------------------------------------------------

/// Ports a test replaces in the default rig.
#[derive(Default)]
struct Custom {
    /// Clipboard and paster.
    output: Option<Arc<Instrumented>>,
    /// Indicator and shell requests.
    ui: Option<Arc<Sequence>>,
    /// The pending-audio store.
    store: Option<Arc<BlockingStore>>,
    /// T-210: the real file store over a test folder (wins over `store`).
    fs_store: Option<Arc<voicen_core::pending::FsTempAudioStore>>,
    /// The microphone (default: the rig's `FakeAudioSource`).
    audio: Option<Arc<dyn AudioSource>>,
    /// A second observer fed every event next to the rig's `RecordingObserver`
    /// (T-006 Refresh 5: a `diag::LogObserver` over a real `Log`).
    also_observe: Option<Arc<dyn PipelineObserver>>,
    /// T-054: the indicator port alone (the shell requests stay the rig's); wins
    /// over `ui`'s indicator half.
    indicator: Option<Arc<dyn Indicator>>,
    /// T-007: the toast port (default: the rig's `FakeNotifier`).
    notifier: Option<Arc<dyn Notifier>>,
    /// T-007: the speech gate (default: `energy_gate()`).
    gate: Option<SpeechGate>,
    /// T-007: the paster (default: a `FakePaster` whose start window is `W1`).
    paster: Option<Arc<FakePaster>>,
}

/// Feeds every event to both observers, in order (the session takes one).
struct Tee(Arc<RecordingObserver>, Arc<dyn PipelineObserver>);

impl PipelineObserver for Tee {
    fn event(&self, e: &DictationEvent) {
        self.0.event(e);
        self.1.event(e);
    }
}

struct Rig {
    session: Arc<DictationSession>,
    audio: Arc<FakeAudioSource>,
    indicator: Arc<FakeIndicator>,
    /// T-007: every message the session offered to the toast port.
    notifier: Arc<FakeNotifier>,
    requests: Arc<FakeShellRequests>,
    clipboard: Arc<FakeClipboard>,
    paster: Arc<FakePaster>,
    store: Arc<FakeTempAudioStore>,
    observer: Arc<RecordingObserver>,
    settings: Arc<SettingsService>,
    engine: Arc<EngineLog>,
    /// The Esc claim port (T-009): every `set(claimed)` the session made.
    cancel: Arc<FakeCancelKey>,
}

impl Rig {
    fn new(settings: Settings, reply: Reply) -> Rig {
        Rig::with(settings, reply, Custom::default())
    }

    fn with(settings: Settings, reply: Reply, custom: Custom) -> Rig {
        let creds = Arc::new(FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY));
        let bytes = serde_json::to_vec(&settings).expect("serialize settings");
        let (service, outcome) = SettingsService::load_or_init(
            SettingsDeps {
                file: Arc::new(FakeSettingsFile::with_bytes(&bytes)),
                credentials: creds.clone(),
                autostart: Arc::new(FakeAutostart::new()),
                hotkeys: Arc::new(FakeHotkeyRegistrar::new()),
                local_models: Arc::new(FakeDownloadedModels::new(&["base"])),
                clock: Arc::new(FakeClock::at(
                    UNIX_EPOCH + Duration::from_secs(1_709_251_199),
                )),
                call_roots: Arc::new(voicen_core::settings::roots::FakeCallRoots::new()),
            },
            OS,
        );
        assert!(
            matches!(&outcome, LoadOutcome::Loaded(s) if *s == settings),
            "premise: the settings load as given: {outcome:?}"
        );
        Rig::over(service, creds, reply, custom)
    }

    /// A rig over a service the test built (e.g. a first run), with `creds` the
    /// service's own credential store.
    fn over(
        service: SettingsService,
        creds: Arc<FakeCredentialStore>,
        reply: Reply,
        custom: Custom,
    ) -> Rig {
        let settings = Arc::new(service);
        let audio = Arc::new(FakeAudioSource::new());
        let indicator = Arc::new(FakeIndicator::new());
        let requests = Arc::new(FakeShellRequests::new());
        let clipboard = Arc::new(FakeClipboard::new());
        let notifier = Arc::new(FakeNotifier::new());
        let paster = custom
            .paster
            .clone()
            .unwrap_or_else(|| Arc::new(FakePaster::new().with_start_window(Some(window(W1)))));
        let store = Arc::new(FakeTempAudioStore::new());
        let observer = Arc::new(RecordingObserver::new());
        let engine = Arc::new(EngineLog::default());
        let cancel = Arc::new(FakeCancelKey::new());
        let (clipboard_port, paster_port): (Arc<dyn Clipboard>, Arc<dyn Paster>) =
            match &custom.output {
                Some(o) => (o.clone(), o.clone()),
                None => (clipboard.clone(), paster.clone()),
            };
        let (indicator_port, requests_port): (Arc<dyn Indicator>, Arc<dyn ShellRequests>) =
            match &custom.ui {
                Some(u) => (u.clone(), u.clone()),
                None => (indicator.clone(), requests.clone()),
            };
        let indicator_port = custom.indicator.clone().unwrap_or(indicator_port);
        let store_port: Arc<dyn TempAudioStore> = match (&custom.fs_store, &custom.store) {
            (Some(f), _) => f.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => store.clone(),
        };
        let audio_port: Arc<dyn AudioSource> = match &custom.audio {
            Some(a) => a.clone(),
            None => audio.clone(),
        };
        let notifier_port: Arc<dyn Notifier> = match &custom.notifier {
            Some(n) => n.clone(),
            None => notifier.clone(),
        };
        let session = DictationSession::start(SessionDeps {
            pipeline: PipelineDeps {
                gate: custom.gate.unwrap_or_else(energy_gate),
                credentials: creds,
                clipboard: clipboard_port,
                paster: paster_port,
                temp_audio: store_port,
                observer: match &custom.also_observe {
                    Some(other) => Arc::new(Tee(observer.clone(), other.clone())),
                    None => observer.clone(),
                },
                post_processor: Arc::new(PassThrough),
                transcript_sink: Arc::new(voicen_core::pipeline::DiscardTranscripts),
            },
            engine_factory: Some(engine_factory(&engine, reply)),
            builtin: None,
            audio: audio_port,
            indicator: indicator_port,
            requests: requests_port,
            notifier: notifier_port,
            settings: settings.clone(),
            cancel_key: cancel.clone(),
        })
        .expect("the session starts");
        Rig {
            session: Arc::new(session),
            audio,
            indicator,
            notifier,
            requests,
            clipboard,
            paster,
            store,
            observer,
            settings,
            engine,
            cancel,
        }
    }

    /// `edit` applied to the current settings, saved through the real service
    /// (keys untouched: the key is stored).
    fn save(&self, edit: impl FnOnce(&mut Settings)) {
        let mut s = (*self.settings.snapshot()).clone();
        edit(&mut s);
        let outcome = self.settings.save(SaveRequest {
            settings: s,
            keys: KeyEdits::default(),
            click_through: None,
        });
        assert!(
            matches!(outcome, SaveOutcome::Saved { .. }),
            "save refused: {outcome:?}"
        );
    }

    /// The frames of the next capture: `audio`, first frame stamped `first_at`.
    fn frames(&self, audio: &AudioBuffer, first_at: Instant) {
        self.audio
            .set_chunks(vec![FrameChunk::from_buffer(audio, first_at)]);
    }

    /// One hold: `audio`'s frames (first frame `FIRST_FRAME` after the press),
    /// press at `t`, release at `t + held`.
    fn hold(&self, audio: &AudioBuffer, t: Instant, held: Duration) {
        self.frames(audio, t + FIRST_FRAME);
        self.session.hotkey_pressed(t);
        self.session.hotkey_released(t + held);
    }

    fn events(&self) -> Vec<DictationEvent> {
        self.observer.events()
    }

    /// Waits until `n` jobs have ended and the overlay has left Processing.
    fn wait_jobs(&self, n: usize) {
        let done = eventually(|| {
            job_count(&self.events()) >= n
                && matches!(
                    self.indicator.overlays().last(),
                    Some(OverlayState::Hidden | OverlayState::Message { .. })
                )
        });
        assert!(
            done,
            "{n} job(s) not ended within {BUDGET:?}: events {:?}, indicator {:?}",
            self.events(),
            self.indicator.calls()
        );
    }
}

// ---- Acceptance 1: one hold, one delivery; jobs in order ------------------------------

#[test]
fn hold_gives_one_paste_and_overlay_recording_processing_hidden() {
    // Row 1, Acceptance 1. One hold through the session: the text reaches the
    // clipboard once, one Ctrl+V after the front check of the start window, the
    // overlay goes Recording -> Processing -> Hidden and the tray Recording ->
    // Idle, each state published once, and the recording and job events arrive on
    // the one observer for the one recording. Bite: no worker (no job), no
    // publish, a publish without dedupe (a state twice), Hidden flashed between
    // the release and the finish, a second observer (no RecordingStarted /
    // RecordingEnded here), the events of another recording.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);

    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(rig.paster.calls(), pasted_into(W1));
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden
        ]
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::Recording, false), (TrayState::Idle, false)]
    );
    assert_eq!(rig.engine.factory_calls(), 1);
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(rig.audio.open_handles(), 0);
    let events = rig.events();
    match events.as_slice() {
        [DictationEvent::RecordingStarted {
            recording: started,
            hotkey_to_first_frame_ms: 40,
            device: DeviceKind::Selected,
        }, DictationEvent::RecordingEnded {
            recording: ended,
            duration_ms: 3000,
            end: RecordingEnd::Released,
        }, DictationEvent::SpeechGate {
            recording: gated,
            detector: "energy",
            speech: true,
        }, DictationEvent::JobFinished {
            engine: Some("fake"),
            outcome: OutcomeCode::Text,
            failure: None,
            ..
        }, DictationEvent::Delivered {
            result: DeliveryResult::Pasted,
            ..
        }] => {
            assert_eq!(started, ended, "one recording");
            assert_eq!(ended, gated, "the job is that recording's");
        }
        other => panic!("events {other:?}"),
    }
}

#[test]
fn start_window_and_settings_are_taken_once_at_press() {
    // Row 2 (Clarification 4, P-013): the foreground window changes W1 -> W2 and
    // auto-paste is saved off between press and release; the job still pastes into
    // W1 with the press snapshot, and the start window is asked for once. Bite:
    // the start window captured at release or at delivery (IsInFront(W2)), the
    // snapshot re-read at release (copied only, no paster call), a second
    // CaptureStartWindow.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.paster.set_start_window(Some(window(W2)));
    rig.save(|s| s.auto_paste = false);
    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);

    assert_eq!(rig.paster.calls(), pasted_into(W1));
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(delivery_events(&rig.events()), vec![DeliveryResult::Pasted]);
    let seen: Vec<bool> = rig.engine.settings().iter().map(|s| s.auto_paste).collect();
    assert_eq!(seen, vec![true], "the job ran with the press snapshot");
}

#[test]
fn stereo_48k_capture_reaches_the_job_as_16k_mono() {
    // FR-06 through the session (analysis "Ports": the sink mixes down to mono as
    // frames arrive; `AudioBuffer::from_frames` resamples at the stop): 3 s
    // captured at 48 kHz stereo (L = R) reach the engine as about 3 s of 16 kHz
    // mono and are delivered. Bite: interleaved stereo taken as mono (twice the
    // length), no resampling (three times), the capture rate dropped (16 kHz
    // assumed).
    let speech = fixtures::speech_3s();
    // Each 16 kHz sample held for 3 frames at 48 kHz, both channels equal.
    let stereo_48k: Vec<f32> = speech
        .samples()
        .iter()
        .flat_map(|&s| [f32::from(s) / 32768.0; 6])
        .collect();
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.audio.set_chunks(vec![FrameChunk {
        samples: stereo_48k,
        rate: 48_000,
        channels: 2,
        at: t0 + FIRST_FRAME,
    }]);
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);
    let lengths = rig.engine.transcribed();
    assert_eq!(lengths.len(), 1, "one engine call: {lengths:?}");
    // spec T009: length within 1 sample per 10 ms of audio.
    assert!(
        lengths[0].abs_diff(48_000) <= 300,
        "the engine got {} samples, expected 48000 ± 300 (16 kHz mono)",
        lengths[0]
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
}

#[test]
fn jobs_never_overlap_in_delivery_and_finish_in_recording_order() {
    // Row 3, Acceptance 1 (FR-029, decision #48). A's engine blocks until B and C
    // are recorded and queued, B and C answer at once. Deliveries never overlap
    // (max 1 in flight), the clipboard gets A, B, C in recording order, the jobs
    // run on one thread that is not the input thread, and the overlay stays
    // Processing until the last job ends. Bite: a thread per job (B and C before
    // A, or an overlap), LIFO (C before B), run_job on the input thread (release
    // blocks; deliveries on the test thread), the overlay hidden while jobs are
    // queued.
    let [a, b, c] = three_recordings();
    let g = gated(48_000, &[(48_000, "A"), (32_000, "B"), (24_000, "C")]);
    let out = Arc::new(Instrumented::default());
    let rig = Rig::with(
        api_settings(),
        g.reply,
        Custom {
            output: Some(out.clone()),
            ..Custom::default()
        },
    );
    let t0 = past();
    rig.hold(&a, t0, ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    rig.hold(&b, t0 + ms(4000), ms(2000));
    rig.hold(&c, t0 + ms(7000), ms(1500));
    assert_eq!(out.texts(), Vec::<String>::new(), "A is still in its job");
    g.go.send(()).expect("A's engine is waiting");
    assert!(
        eventually(|| out.pastes.load(Ordering::SeqCst) == 3
            && rig.indicator.overlays().last() == Some(&OverlayState::Hidden)),
        "three deliveries not done: texts {:?}, indicator {:?}",
        out.texts(),
        rig.indicator.calls()
    );

    assert_eq!(out.texts(), vec!["A", "B", "C"]);
    assert_eq!(
        out.max_in_flight.load(Ordering::SeqCst),
        1,
        "deliveries overlapped"
    );
    let threads = out.threads();
    assert!(
        threads.windows(2).all(|w| w[0] == w[1]),
        "deliveries ran on several threads: {threads:?}"
    );
    assert!(
        !threads.contains(&thread::current().id()),
        "a delivery ran on the input thread"
    );
    let gates: Vec<_> = rig
        .events()
        .iter()
        .filter_map(|e| match e {
            DictationEvent::SpeechGate { recording, .. } => Some(*recording),
            _ => None,
        })
        .collect();
    assert_eq!(gates.len(), 3, "{gates:?}");
    assert!(
        gates.windows(2).all(|w| w[0] < w[1]),
        "jobs not in recording order: {gates:?}"
    );
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden,
        ]
    );
}

#[test]
fn press_during_a_slow_job_starts_recording_at_once() {
    // Row 4 (FR-029): while A's job is blocked in the engine, B's press returns
    // and publishes Recording before A's job ends; both are delivered in order
    // afterwards. B's press runs on a helper thread, so a session that blocks it
    // fails here instead of hanging. Bite: run_job under the controller lock (the
    // press waits for A), run_job on the input thread (A's release blocks until
    // the engine's budget runs out and A is delivered first).
    let [a, b, _] = three_recordings();
    let g = gated(48_000, &[(48_000, "A"), (32_000, "B")]);
    let out = Arc::new(Instrumented::default());
    let rig = Rig::with(
        api_settings(),
        g.reply,
        Custom {
            output: Some(out.clone()),
            ..Custom::default()
        },
    );
    let t0 = past();
    rig.hold(&a, t0, ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    let tb = t0 + ms(4000);
    rig.frames(&b, tb + FIRST_FRAME);
    let before = rig.indicator.calls().len();
    let (pressed_tx, pressed_rx) = mpsc::channel();
    let session = &rig.session;
    let (returned, a_running, after_press) = thread::scope(|s| {
        s.spawn(move || {
            session.hotkey_pressed(tb);
            let _ = pressed_tx.send(());
        });
        let returned = pressed_rx.recv_timeout(BUDGET).is_ok();
        let a_running = out.texts().is_empty() && job_count(&rig.events()) == 0;
        let after_press = rig.indicator.calls();
        let _ = g.go.send(());
        (returned, a_running, after_press)
    });
    assert!(
        returned,
        "B's press did not return within {BUDGET:?} while A was in its job"
    );
    assert!(a_running, "A's job ended before B's press returned");
    // Before B's press: tray Idle, overlay Processing (A queued). The press
    // changes both, once each (the order of the two ports is not specified).
    let mut new_calls = after_press.get(before..).unwrap_or(&[]).to_vec();
    new_calls.sort_by_key(|c| matches!(c, IndicatorCall::Overlay(_)));
    assert_eq!(
        new_calls,
        vec![
            IndicatorCall::Tray(TrayState::Recording, false),
            IndicatorCall::Overlay(OverlayState::Recording),
        ],
        "what B's press published while A was in its job"
    );

    rig.session.hotkey_released(tb + ms(2000));
    assert!(
        eventually(|| out.pastes.load(Ordering::SeqCst) == 2),
        "deliveries: {:?}",
        out.texts()
    );
    assert_eq!(out.texts(), vec!["A", "B"]);
}

#[test]
fn a_job_ending_while_the_next_stop_is_in_flight_does_not_flash_hidden() {
    // Added by the developer (T-051 Notes (1): no Hidden between Recording and
    // Processing; invariant (3)). A's job ends while B's release is between the
    // controller's release and its finish (B's capture is stopping): the
    // controller then shows neither B nor B's job, so a publish of that interim
    // state would hide the overlay and create it again. The overlay goes A:
    // Recording, Processing; B: Recording, Processing; Hidden. Bite: the worker
    // (or the timer) publishing while a stop is in flight ([.., Recording,
    // Hidden, Processing, Hidden]).
    let [a, b, _] = three_recordings();
    let g = gated(48_000, &[(48_000, "A"), (32_000, "B")]);
    let (source, stop_entered, stop_go) = BlockingStopSource::new();
    let rig = Rig::with(
        api_settings(),
        g.reply,
        Custom {
            audio: Some(source.clone()),
            ..Custom::default()
        },
    );
    let t0 = past();
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&a, t0 + FIRST_FRAME)];
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );

    let tb = t0 + ms(4000);
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&b, tb + FIRST_FRAME)];
    source.block_stop.store(true, Ordering::SeqCst);
    rig.session.hotkey_pressed(tb);
    let session = &rig.session;
    thread::scope(|s| {
        let releasing = s.spawn(move || session.hotkey_released(tb + ms(2000)));
        assert!(
            stop_entered.recv_timeout(BUDGET).is_ok(),
            "B's capture was never stopped"
        );
        g.go.send(()).expect("A's engine is waiting");
        assert!(
            eventually(|| rig.clipboard.texts() == vec!["A".to_string()]),
            "A was not delivered: {:?}",
            rig.clipboard.texts()
        );
        // Room for the worker to end A's job (job_finished) while B still stops.
        thread::sleep(ms(200));
        stop_go.send(()).expect("B's stop is waiting");
        releasing.join().expect("B's release must not panic");
    });
    rig.wait_jobs(2);

    assert_eq!(rig.clipboard.texts(), vec!["A", "B"]);
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden,
        ]
    );
}

#[test]
fn a_panic_in_the_release_path_does_not_freeze_publication() {
    // Added by the developer (T-051 review 1 #4b; invariant (3)). An adapter's
    // `stop` panics between the controller's release and its finish, while that
    // stop holds publication back. The panic reaches the caller (caught here, on
    // the input thread). The session then publishes what the controller shows (no
    // recording, no job: overlay Hidden, tray Idle); the next press publishes
    // Recording and the next hold is delivered. Bite: the stop's hold on
    // publication left in place by the panic (nothing published until a later
    // stop's finish: [Recording] after the panic, no Recording at the next press).
    let source = Arc::new(PanicOnStopSource::default());
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            audio: Some(source.clone()),
            ..Custom::default()
        },
    );
    let speech = fixtures::speech_3s();
    let t0 = past();
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&speech, t0 + FIRST_FRAME)];
    source.panic_stop.store(true, Ordering::SeqCst);
    rig.session.hotkey_pressed(t0);
    let released = panic::catch_unwind(AssertUnwindSafe(|| {
        rig.session.hotkey_released(t0 + ms(3000))
    }));
    assert!(
        released.is_err(),
        "premise: the planted panic in stop reaches the caller"
    );
    assert_eq!(
        rig.indicator.overlays(),
        vec![OverlayState::Recording, OverlayState::Hidden],
        "after the panicked stop"
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::Recording, false), (TrayState::Idle, false)],
        "after the panicked stop"
    );

    source.panic_stop.store(false, Ordering::SeqCst);
    let t1 = t0 + ms(5000);
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&speech, t1 + FIRST_FRAME)];
    rig.session.hotkey_pressed(t1);
    assert_eq!(
        rig.indicator.overlays().last(),
        Some(&OverlayState::Recording),
        "the press after the panic published nothing: {:?}",
        rig.indicator.calls()
    );
    rig.session.hotkey_released(t1 + ms(3000));
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            OverlayState::Recording,
            OverlayState::Hidden,
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden,
        ]
    );
}

// ---- Acceptance 2: failure branches ----------------------------------------------------

#[test]
fn access_denied_publishes_no_recording_state_and_queues_no_job() {
    // Row 5, Acceptance 2 (FR-009; data-model "Idle --press [device fails]-->
    // Idle + failure (no recording state)"). The capture cannot open: the
    // indicator never shows Recording; the tray shows Error and the overlay
    // "microphone unavailable: access denied" for 3 s from the press; one
    // CaptureFailed{AccessDenied}, no RecordingStarted; no device left open; the
    // stray release changes nothing; and no job: a later good hold is the first
    // and only job. Bite: a publish between the press and the capture result
    // (Recording flashes), no capture_failed (tray stays Recording), a job queued
    // for the failed press (two factory calls), the event missing.
    let rig = Rig::new(api_settings(), always(TEXT));
    rig.audio.set_start_error(Some(CaptureError::AccessDenied));
    let tp = now();
    rig.session.hotkey_pressed(tp);

    let calls = rig.indicator.calls();
    assert!(
        !calls.iter().any(|c| matches!(
            c,
            IndicatorCall::Tray(TrayState::Recording, _)
                | IndicatorCall::Overlay(OverlayState::Recording)
        )),
        "a Recording state was published: {calls:?}"
    );
    let expected = vec![
        IndicatorCall::Tray(TrayState::Error, false),
        IndicatorCall::Overlay(mic_message(
            "mic_reason.access_denied",
            tp + MESSAGE_DURATION,
        )),
    ];
    let hidden = IndicatorCall::Overlay(OverlayState::Hidden);
    let mut got = settled(calls, hidden.clone(), tp);
    got.sort_by_key(|c| matches!(c, IndicatorCall::Overlay(_)));
    assert_eq!(got, expected, "after the failed press");
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(rig.audio.open_handles(), 0);
    let events = rig.events();
    assert!(
        matches!(
            events.as_slice(),
            [DictationEvent::CaptureFailed {
                cause: MicCause::AccessDenied,
                ..
            }]
        ),
        "{events:?}"
    );

    rig.session.hotkey_released(now());
    let mut after = settled(rig.indicator.calls(), hidden, tp);
    after.sort_by_key(|c| matches!(c, IndicatorCall::Overlay(_)));
    assert_eq!(after, expected, "the stray release changed the indicator");
    assert_eq!(rig.events().len(), 1, "the stray release emitted an event");

    // Barrier: the FIFO runs jobs in order, so a job queued by the failed press
    // would run before this one.
    rig.audio.set_start_error(None);
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    rig.wait_jobs(1);
    assert_eq!(
        rig.engine.factory_calls(),
        1,
        "a job ran for the failed press"
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(job_count(&rig.events()), 1);
    assert_eq!(
        capture_failures(&rig.events()),
        vec![MicCause::AccessDenied]
    );
}

#[test]
fn engine_none_opens_no_capture_and_asks_for_the_engine_tab() {
    // Row 6, Acceptance 2 (FR-007; blocked_actions: notice, then open settings on
    // Engine). No capture is started; the overlay shows notice.choose_engine for
    // 3 s from the press before the shell is asked to open settings on the Engine
    // tab; the tray is not touched; one `PressBlocked` event; the release does nothing. Bite: a
    // capture opened before the gate, the wrong tab, the request before the
    // notice, the notice shown outside the controller (no overlay message), a
    // tray change.
    let mut s = api_settings();
    s.engine = EngineKind::None;
    let ui = Arc::new(Sequence::default());
    let rig = Rig::with(
        s,
        always(TEXT),
        Custom {
            ui: Some(ui.clone()),
            ..Custom::default()
        },
    );
    let tp = now();
    rig.session.hotkey_pressed(tp);
    let expected = vec![
        Step::Overlay(OverlayState::Message {
            id: i18n::NOTICE_CHOOSE_ENGINE,
            params: vec![],
            until: tp + MESSAGE_DURATION,
        }),
        Step::OpenSettings(SettingsTab::Engine, None),
    ];
    let hidden = Step::Overlay(OverlayState::Hidden);
    assert_eq!(
        settled(lock(&ui.steps).clone(), hidden.clone(), tp),
        expected
    );
    assert_eq!(rig.audio.start_calls(), 0, "a capture was started");

    rig.session.hotkey_released(now());
    assert_eq!(
        settled(lock(&ui.steps).clone(), hidden, tp),
        expected,
        "the release did something"
    );
    assert_eq!(rig.audio.start_calls(), 0);
    // T-006 Refresh 5 (changed contract; was "no event for a blocked press"): the
    // press emits exactly one blocked event with its reason, the release none, so
    // a blocked press leaves a trace in the log (the LogObserver writes it).
    assert_eq!(
        rig.events(),
        vec![DictationEvent::PressBlocked {
            reason: Blocked::NoEngine,
        }],
        "exactly one blocked event for a blocked press, none for its release"
    );
    assert_eq!(rig.engine.factory_calls(), 0);
}

#[test]
fn press_while_recording_runs_no_gate_and_opens_no_second_stream() {
    // Row 7 (invariant (1)): auto-repeat presses while recording, after engine
    // none was saved, neither run the gate (no request, no notice) nor start a
    // second capture; the one recording is delivered with the first press's
    // snapshot and measured from the first press. Bite: the gate checked before
    // the live check (open settings, notice), `start` called on Ignored, the hold
    // measured from a repeat.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.save(|s| s.engine = EngineKind::None);
    rig.session.hotkey_pressed(t0 + ms(100));
    rig.session.hotkey_pressed(t0 + ms(200));
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(rig.audio.open_handles(), 1);
    assert_eq!(rig.requests.calls(), vec![]);
    assert!(
        !rig.indicator
            .overlays()
            .iter()
            .any(|o| matches!(o, OverlayState::Message { .. })),
        "{:?}",
        rig.indicator.overlays()
    );

    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(3000, RecordingEnd::Released)]
    );
    let engines: Vec<EngineKind> = rig.engine.settings().iter().map(|s| s.engine).collect();
    assert_eq!(engines, vec![EngineKind::Api]);
}

#[test]
fn press_under_300ms_is_discarded_with_the_stream_closed() {
    // Row 8, Acceptance 2 (FR-02): a 299 ms hold ends TooShort with its duration,
    // closes the device, shows Recording then Hidden with no message, and queues
    // no job (a later good hold is the only job). Bite: a job for a short hold,
    // the stream left open, a message for the silent discard, the duration
    // measured elsewhere.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.hold(&fixtures::speech_3s(), t0, ms(299));
    assert_eq!(rig.audio.open_handles(), 0, "stream left open");
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(299, RecordingEnd::TooShort)]
    );
    assert_eq!(
        rig.indicator.overlays(),
        vec![OverlayState::Recording, OverlayState::Hidden]
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::Recording, false), (TrayState::Idle, false)]
    );

    rig.hold(&fixtures::speech_3s(), t0 + ms(5000), ms(3000));
    rig.wait_jobs(1);
    assert_eq!(
        rig.engine.factory_calls(),
        1,
        "a job ran for the short hold"
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    let gates = rig
        .events()
        .iter()
        .filter(|e| matches!(e, DictationEvent::SpeechGate { .. }))
        .count();
    assert_eq!(gates, 1);
}

#[test]
fn microphone_is_open_only_between_press_and_release() {
    // Row 9 (NFR-02): no device before the press; one while held; none once the
    // release returned, for a stop, a discard, a stop that fails, and a press whose
    // capture fails. Bite: the handle kept after release (stopped later, on the
    // worker, or leaked), a second stream.
    let rig = Rig::new(api_settings(), always(TEXT));
    let speech = fixtures::speech_3s();
    let t0 = past();
    assert_eq!(rig.audio.open_handles(), 0, "before any press");

    rig.frames(&speech, t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    assert_eq!(rig.audio.open_handles(), 1, "held (stop)");
    rig.session.hotkey_released(t0 + ms(3000));
    assert_eq!(rig.audio.open_handles(), 0, "after a stop");

    let t1 = t0 + ms(5000);
    rig.frames(&speech, t1 + FIRST_FRAME);
    rig.session.hotkey_pressed(t1);
    assert_eq!(rig.audio.open_handles(), 1, "held (discard)");
    rig.session.hotkey_released(t1 + ms(100));
    assert_eq!(rig.audio.open_handles(), 0, "after a discard");

    let t2 = t0 + ms(6000);
    rig.audio.set_stop_error(Some(CaptureError::DeviceBusy));
    rig.frames(&speech, t2 + FIRST_FRAME);
    rig.session.hotkey_pressed(t2);
    assert_eq!(rig.audio.open_handles(), 1, "held (failing stop)");
    rig.session.hotkey_released(t2 + ms(3000));
    assert_eq!(rig.audio.open_handles(), 0, "after a failing stop");

    rig.audio.set_stop_error(None);
    rig.audio.set_start_error(Some(CaptureError::NoDevice));
    rig.session.hotkey_pressed(t0 + ms(10_000));
    assert_eq!(rig.audio.open_handles(), 0, "after a failed start");
    rig.session.hotkey_released(t0 + ms(13_000));
    assert_eq!(rig.audio.open_handles(), 0);
    assert_eq!(rig.audio.start_calls(), 4, "one capture per press");
}

#[test]
fn first_frame_instant_gives_hotkey_to_first_frame_ms() {
    // Row 10 (T-008 touch point): RecordingStarted carries the adapter's first
    // frame instant minus the press instant (40 ms; later chunks do not move it)
    // and comes before that recording's RecordingEnded; a capture with no frame
    // emits no RecordingStarted but still RecordingEnded. Bite: measured from the
    // release or from `start` returning, core stamping its own instant (a minute
    // off here), the last chunk's instant, RecordingStarted without a frame.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    let all = FrameChunk::from_buffer(&fixtures::speech_3s(), t0 + ms(40));
    let (first, rest) = all.samples.split_at(all.samples.len() / 2);
    rig.audio.set_chunks(vec![
        FrameChunk {
            samples: first.to_vec(),
            at: t0 + ms(40),
            ..all.clone()
        },
        FrameChunk {
            samples: rest.to_vec(),
            at: t0 + ms(60),
            ..all.clone()
        },
    ]);
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);

    rig.audio.set_chunks(vec![]);
    let t1 = t0 + ms(10_000);
    rig.session.hotkey_pressed(t1);
    rig.session.hotkey_released(t1 + ms(1000));
    rig.wait_jobs(2);

    let events = rig.events();
    let started: Vec<(usize, u64, DeviceKind)> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e {
            DictationEvent::RecordingStarted {
                hotkey_to_first_frame_ms,
                device,
                ..
            } => Some((i, *hotkey_to_first_frame_ms, *device)),
            _ => None,
        })
        .collect();
    let ended: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, DictationEvent::RecordingEnded { .. }))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        started
            .iter()
            .map(|(_, ms, d)| (*ms, *d))
            .collect::<Vec<_>>(),
        vec![(40, DeviceKind::Selected)],
        "{events:?}"
    );
    assert_eq!(
        recording_ends(&events),
        vec![
            (3000, RecordingEnd::Released),
            (1000, RecordingEnd::Released)
        ]
    );
    assert!(
        matches!((started.first(), ended.first()), (Some((s, _, _)), Some(e)) if s < e),
        "RecordingStarted after RecordingEnded: {events:?}"
    );
}

#[test]
fn capture_error_at_stop_is_microphone_unavailable_and_no_job() {
    // Row 11 (FR-009, P-009, NFR-07): a stop that fails (DeviceBusy), frames that
    // cannot be converted (rate 0), an OS error with text and a format change
    // within one capture each give tray Error, the "microphone unavailable"
    // message with the closed reason, one CaptureFailed with that cause, and no
    // job; the OS text reaches no event and no indicator state; the session keeps
    // working (no panic): a later good hold is the only job. Bite: an empty job
    // built from the Err, `unwrap` on `from_frames` (panics on rate 0), the OS
    // text copied into a message or event, the wrong cause, frames of two rates
    // concatenated into one job.
    let rig = Rig::new(api_settings(), always(TEXT));
    let speech = fixtures::speech_3s();
    let t0 = past();

    rig.audio.set_stop_error(Some(CaptureError::DeviceBusy));
    rig.hold(&speech, t0, ms(3000));
    assert_eq!(capture_failures(&rig.events()), vec![MicCause::Busy]);
    assert!(
        rig.indicator
            .overlays()
            .iter()
            .any(|o| is_mic_message(o, "mic_reason.busy")),
        "{:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false))
    );

    rig.audio.set_stop_error(None);
    let t1 = t0 + ms(5000);
    rig.audio.set_chunks(vec![FrameChunk {
        samples: vec![0.1; 1600],
        rate: 0,
        channels: 1,
        at: t1 + FIRST_FRAME,
    }]);
    rig.session.hotkey_pressed(t1);
    rig.session.hotkey_released(t1 + ms(3000));
    assert_eq!(
        capture_failures(&rig.events()),
        vec![MicCause::Busy, MicCause::Other]
    );
    assert!(
        rig.indicator
            .overlays()
            .iter()
            .any(|o| is_mic_message(o, "mic_reason.other")),
        "{:?}",
        rig.indicator.overlays()
    );

    let canary = "0x88890004 example-os-text-canary";
    rig.audio
        .set_stop_error(Some(CaptureError::Other(canary.to_string())));
    rig.hold(&speech, t0 + ms(10_000), ms(3000));
    assert_eq!(
        capture_failures(&rig.events()),
        vec![MicCause::Busy, MicCause::Other, MicCause::Other]
    );
    let seen = format!("{:?} {:?}", rig.events(), rig.indicator.calls());
    assert!(!seen.contains("canary"), "OS text leaked: {seen}");

    // A format change within one capture (16 kHz, then 48 kHz) is an error, not
    // audio mixed at two rates (analysis "Ports": FrameSink).
    rig.audio.set_stop_error(None);
    let t3 = t0 + ms(15_000);
    let first = FrameChunk::from_buffer(&speech, t3 + FIRST_FRAME);
    rig.audio.set_chunks(vec![
        first.clone(),
        FrameChunk {
            rate: 48_000,
            at: t3 + ms(80),
            ..first
        },
    ]);
    rig.session.hotkey_pressed(t3);
    rig.session.hotkey_released(t3 + ms(3000));
    assert_eq!(
        capture_failures(&rig.events()),
        vec![
            MicCause::Busy,
            MicCause::Other,
            MicCause::Other,
            MicCause::Other
        ]
    );

    rig.hold(&speech, t0 + ms(20_000), ms(3000));
    rig.wait_jobs(1);
    assert_eq!(
        rig.engine.factory_calls(),
        1,
        "a job ran for a failed capture"
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
}

#[test]
fn tray_menu_opened_clears_tray_error_and_keeps_the_message() {
    // Session input `tray_menu_opened` (data-model: Error is cleared by opening
    // the tray menu): after a capture failure the tray goes Error -> Idle and the
    // message stays. Bite: the input not wired to the controller, no publish, the
    // message dropped with the tray Error.
    let rig = Rig::new(api_settings(), always(TEXT));
    rig.audio.set_start_error(Some(CaptureError::AccessDenied));
    let tp = now();
    rig.session.hotkey_pressed(tp);
    rig.session.tray_menu_opened(now());
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::Error, false), (TrayState::Idle, false)]
    );
    assert_eq!(
        settled(rig.indicator.overlays(), OverlayState::Hidden, tp),
        vec![mic_message(
            "mic_reason.access_denied",
            tp + MESSAGE_DURATION
        )]
    );
}

// ---- the message timer (real time) --------------------------------------------------

#[test]
fn message_expires_without_input() {
    // Row 12 (real time): after a capture failure the overlay goes Hidden at the
    // message's `until` (press + 3 s) with no further input, not before; tray
    // Error stays. Bite: no timer thread, tick never armed (no Hidden within
    // BUDGET), the timer firing early. How late after `until` is not asserted
    // (T-080 I2: no wall-clock ceiling without a spec tolerance).
    let rig = Rig::new(api_settings(), always(TEXT));
    rig.audio.set_start_error(Some(CaptureError::AccessDenied));
    let tp = now();
    rig.session.hotkey_pressed(tp);
    assert!(
        eventually(|| rig.indicator.overlays().contains(&OverlayState::Hidden)),
        "the message never expired: {:?}",
        rig.indicator.calls()
    );
    let hidden_at = rig
        .indicator
        .timed_calls()
        .iter()
        .find(|(_, c)| *c == IndicatorCall::Overlay(OverlayState::Hidden))
        .map(|(at, _)| *at)
        .expect("Hidden was published");
    let until = tp + MESSAGE_DURATION;
    assert!(
        hidden_at >= until,
        "expired {:?} before its until",
        until - hidden_at
    );
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            mic_message("mic_reason.access_denied", until),
            OverlayState::Hidden
        ]
    );
    assert_eq!(rig.indicator.trays(), vec![(TrayState::Error, false)]);
}

#[test]
fn timer_follows_the_latest_deadline() {
    // Row 13 (real time): failure A, then failure B 1 s later (B's press drops
    // A's message); the overlay is hidden at B's `until`, not at A's. Bite: the
    // timer not re-armed on a mutation (it wakes at A's deadline, the tick changes
    // nothing, and it never wakes again: no Hidden), a timer that waits only for
    // the first deadline it saw. Premise (T-110): B's press returns before A's
    // `until`; checked with `passed`, not timed by the 1 s sleep, so a host stall
    // past A's deadline re-runs the scenario (`with_premise`) instead of turning a
    // correct timer red.
    with_premise("B's press before A's until", BUDGET, || {
        let rig = Rig::new(api_settings(), always(TEXT));
        rig.audio.set_start_error(Some(CaptureError::AccessDenied));
        let ta = now();
        rig.session.hotkey_pressed(ta);
        rig.session.hotkey_released(now());
        thread::sleep(Duration::from_secs(1));
        let tb = now();
        rig.session.hotkey_pressed(tb);
        if passed(ta, MESSAGE_DURATION) {
            return false;
        }
        rig.session.hotkey_released(now());
        assert!(
            eventually(|| rig.indicator.overlays().contains(&OverlayState::Hidden)),
            "the message never expired: {:?}",
            rig.indicator.calls()
        );
        let hidden_at = rig
            .indicator
            .timed_calls()
            .iter()
            .find(|(_, c)| *c == IndicatorCall::Overlay(OverlayState::Hidden))
            .map(|(at, _)| *at)
            .expect("Hidden was published");
        let until_b = tb + MESSAGE_DURATION;
        assert!(
            hidden_at >= until_b,
            "hidden {:?} before B's until (at A's deadline?)",
            until_b - hidden_at
        );
        assert_eq!(
            rig.indicator.overlays(),
            vec![
                mic_message("mic_reason.access_denied", ta + MESSAGE_DURATION),
                mic_message("mic_reason.access_denied", until_b),
                OverlayState::Hidden,
            ]
        );
        assert_eq!(rig.indicator.trays(), vec![(TrayState::Error, false)]);
        true
    });
}

#[test]
fn a_job_failure_during_a_recording_shows_after_its_release_for_the_rest_of_its_3s() {
    // T-053 regression pin (green from the start: the rule is core's, analysis
    // red-test row 8; data-model "OverlayState"; recording/mod.rs module docs).
    // Real time. A's job fails (503) on the worker while B records: the overlay
    // stays Recording. B is released 1 s later: the overlay shows A's message with
    // `until` = A's failure instant + 3 s, not B's release + 3 s, and at that
    // `until` (Windows budget) it goes Processing, B's job still in the engine.
    // This is the only expiry the overlay gets: the page has no timer (T-053
    // invariant (5)). Bite: the message shown over Recording, dropped by B's
    // release (no Message), `until` restarted at the release, the timer not woken
    // for the new deadline (no change at `until`), the message hidden behind
    // Processing.
    // Premise (T-110): B's release, and the read of the overlay after it, come
    // before A's `until`; checked with `passed` from the go to A's engine (the
    // earliest instant `until` can be counted from), not timed by the 1 s sleep,
    // so a host stall past A's deadline re-runs the scenario (`with_premise`)
    // instead of turning a correct expiry red.
    with_premise("B's release before A's until", BUDGET, || {
        let [a, b, _] = three_recordings();
        let (a_entered_tx, a_entered) = mpsc::channel::<()>();
        let (go_a, go_a_rx) = mpsc::channel::<()>();
        let (go_b, go_b_rx) = mpsc::channel::<()>();
        let a_entered_tx = Mutex::new(a_entered_tx);
        let go_a_rx = Mutex::new(go_a_rx);
        let go_b_rx = Mutex::new(go_b_rx);
        let reply: Reply = Box::new(move |audio: &AudioBuffer| match audio.samples().len() {
            48_000 => {
                let _ = lock(&a_entered_tx).send(());
                let _ = lock(&go_a_rx).recv_timeout(BUDGET);
                Err(FailureReason::ServerError { status: 503 })
            }
            32_000 => {
                let _ = lock(&go_b_rx).recv_timeout(BUDGET);
                Ok("B".to_string())
            }
            n => Ok(format!("unexpected audio of {n} samples")),
        });
        let rig = Rig::new(api_settings(), reply);
        let a_message = |until: Instant| OverlayState::Message {
            id: i18n::FAILURE_SERVER_ERROR,
            params: vec![("status", "503".to_string())],
            until,
        };

        rig.hold(&a, past(), ms(3000));
        assert!(
            a_entered.recv_timeout(BUDGET).is_ok(),
            "A's job never reached the engine"
        );
        let tb = now();
        rig.frames(&b, tb + FIRST_FRAME);
        rig.session.hotkey_pressed(tb);
        let failing_from = now();
        go_a.send(()).expect("A's engine is waiting");
        // The 503 keeps A's audio pending, so the tray (Recording while B is on) gains
        // Retry, published in the critical section of A's job_finished: its instant is
        // at or after the failure instant.
        let retry_tray = IndicatorCall::Tray(TrayState::Recording, true);
        assert!(
            eventually(|| rig.indicator.calls().contains(&retry_tray)),
            "A's job did not end while B records: {:?}",
            rig.indicator.calls()
        );
        let failed_by = rig
            .indicator
            .timed_calls()
            .iter()
            .find(|(_, c)| *c == retry_tray)
            .map(|(at, _)| *at)
            .expect("the Retry tray was published");
        assert_eq!(
            rig.indicator.overlays(),
            vec![
                OverlayState::Recording,
                OverlayState::Processing,
                OverlayState::Recording,
            ],
            "A's failure must not show while B records"
        );

        // B released 1 s after A's failure: about 2 s of the message are left
        // unless the host stalled (the premise check below).
        thread::sleep(ms(1000));
        let released = now();
        rig.session.hotkey_released(released);
        let shown = rig.indicator.overlays();
        if passed(failing_from, MESSAGE_DURATION) {
            let _ = go_b.send(());
            return false;
        }
        let until = match shown.last() {
            Some(OverlayState::Message { until, .. }) => *until,
            other => panic!("no message after B's release: {other:?} (all: {shown:?})"),
        };
        assert_eq!(
            shown.last(),
            Some(&a_message(until)),
            "A's message after B's release"
        );
        assert!(
            until >= failing_from + MESSAGE_DURATION && until <= failed_by + MESSAGE_DURATION,
            "until is not A's failure instant + 3 s: {:?} after the go, {:?} after the Retry tray",
            until.saturating_duration_since(failing_from),
            until.saturating_duration_since(failed_by)
        );
        assert!(
            until < released + MESSAGE_DURATION,
            "until restarted at B's release"
        );

        // At `until` the message expires; B's job is still in the engine: Processing.
        assert!(
            eventually(|| rig.indicator.overlays().len() > shown.len()),
            "the message never expired: {:?}",
            rig.indicator.calls()
        );
        let (expired_at, next) = rig
            .indicator
            .timed_calls()
            .into_iter()
            .filter_map(|(at, c)| match c {
                IndicatorCall::Overlay(o) => Some((at, o)),
                IndicatorCall::Tray(..) => None,
            })
            .nth(shown.len())
            .expect("an overlay change after the message");
        assert_eq!(next, OverlayState::Processing, "B's job is still running");
        assert!(
            expired_at >= until,
            "expired {:?} before its until",
            until - expired_at
        );

        go_b.send(()).expect("B's engine is waiting");
        rig.wait_jobs(2);
        assert_eq!(rig.clipboard.texts(), vec!["B"]);
        assert_eq!(
            rig.indicator.overlays(),
            vec![
                OverlayState::Recording,
                OverlayState::Processing,
                OverlayState::Recording,
                a_message(until),
                OverlayState::Processing,
                OverlayState::Hidden,
            ]
        );
        true
    });
}

// ---- retry, toggle, settings, hotkey registration -------------------------------------

#[test]
fn retry_available_follows_the_pending_slot() {
    // Row 14 (analysis hypothesis 4; data-model "PendingRecording": Text and
    // NoSpeech do not touch the slot). 503 keeps the audio pending: tray (Error,
    // retry). A later delivered text leaves the slot: (Idle, retry) - the tray
    // Retry must stay. A retryable failure whose audio cannot be stored empties
    // the slot: (Error, no retry). Bite: retry taken from the last
    // JobReport.pending (the delivered job hides Retry), retry never published
    // (always false), retry not updated after a failed store.
    let rig = Rig::new(
        api_settings(),
        in_order(vec![
            Err(FailureReason::ServerError { status: 503 }),
            Ok(TEXT.to_string()),
            Err(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
        ]),
    );
    let speech = fixtures::speech_3s();
    let t0 = past();
    let last_tray =
        |want: (TrayState, bool)| eventually(|| rig.indicator.trays().last() == Some(&want));

    rig.hold(&speech, t0, ms(3000));
    assert!(
        last_tray((TrayState::Error, true)),
        "after the 503: {:?}",
        rig.indicator.trays()
    );
    rig.hold(&speech, t0 + ms(10_000), ms(3000));
    assert!(
        last_tray((TrayState::Idle, true)),
        "after the delivered text: {:?}",
        rig.indicator.trays()
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    rig.store.set_fail_put(true);
    rig.hold(&speech, t0 + ms(20_000), ms(3000));
    assert!(
        last_tray((TrayState::Error, false)),
        "after the failure that could not be stored: {:?}",
        rig.indicator.trays()
    );
}

#[test]
fn input_threads_never_wait_for_the_pending_slot() {
    // Invariant (4) (analysis hypothesis 2(b), T-007 note): retry_available is
    // read from the pending slot on the worker, never through Pipeline::pending()
    // on an input thread, because `keep_pending` holds the slot lock across
    // `put_pending`. While a 503's audio is being stored (the store blocks), the
    // tray menu, a registration result and a press each return at once; once the
    // store returns, the tray shows Error with Retry. The inputs run on a helper
    // thread, so a session that blocks them fails here instead of hanging. Bite:
    // `Pipeline::pending()` called from the publish of an input, or from an input.
    let (store, entered, go) = BlockingStore::new();
    let rig = Rig::with(
        api_settings(),
        in_order(vec![Err(FailureReason::ServerError { status: 503 })]),
        Custom {
            store: Some(store),
            ..Custom::default()
        },
    );
    let t0 = past();
    rig.hold(&fixtures::speech_3s(), t0, ms(3000));
    assert!(
        entered.recv_timeout(BUDGET).is_ok(),
        "the 503's audio was never stored"
    );
    rig.audio.set_chunks(vec![]);
    let (done_tx, done_rx) = mpsc::channel();
    let session = &rig.session;
    let returned = thread::scope(|s| {
        s.spawn(move || {
            session.tray_menu_opened(t0 + ms(4000));
            session.hotkey_registration(true, t0 + ms(4100));
            session.hotkey_pressed(t0 + ms(5000));
            let _ = done_tx.send(());
        });
        let returned = done_rx.recv_timeout(BUDGET).is_ok();
        let _ = go.send(());
        returned
    });
    assert!(
        returned,
        "an input waited for the pending slot while its audio was being stored"
    );
    rig.session.hotkey_released(t0 + ms(5100));
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Error, true))),
        "tray after the stored 503: {:?}",
        rig.indicator.trays()
    );
}

// ---- T-009: toggle mode, the 10-minute maximum, Esc cancel ----------------------------
//
// Pinned API (docs/tasks/T-009.md ## Tests): `DictationSession::{esc_pressed(at),
// cancel_key_result(bare, modified, at), tick(at)}`, `SessionDeps::cancel_key:
// Arc<dyn CancelKey>` (`platform::CancelKey::set(claimed)`, fake `FakeCancelKey` with
// `calls() -> Vec<bool>`), `recording::MAX_LENGTH`, `RecordingEnd::{Toggled,
// MaxLength, Cancelled}`, `i18n::NOTICE_MAX_LENGTH`. Replaces row 15
// (`toggle_mode_behaves_as_hold`, decision #63, superseded by T-009).

fn toggle_settings() -> Settings {
    let mut s = api_settings();
    s.mode = Mode::Toggle;
    s
}

fn warnings(events: &[DictationEvent]) -> Vec<WarningCode> {
    events
        .iter()
        .filter_map(|e| match e {
            DictationEvent::Warning { code } => Some(*code),
            _ => None,
        })
        .collect()
}

#[test]
fn toggle_press_press_delivers_once() {
    // T-009 Acceptance "toggle press-press" (FR-03; replaces row 15): with mode =
    // Toggle the release after the first press does nothing (capture still open,
    // overlay Recording); the second press 10 s later stops the recording without
    // running the gate (engine none saved in between: no notice, no settings
    // request), and the one job pastes once into the start window; RecordingEnded is
    // (10000, Toggled); the release of the stopping press does nothing; Esc was
    // claimed for the recording only. Bite: the release stopping a toggle recording
    // (decision #63 kept: (80, ...) or a TooShort discard), the second press ignored
    // as auto-repeat (no job), the gate run before the stop (notice/request), the
    // start window captured again, end Released, no Esc claim.
    let rig = Rig::new(toggle_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(80));
    assert_eq!(
        rig.audio.open_handles(),
        1,
        "the release stopped the capture"
    );
    assert_eq!(recording_ends(&rig.events()), vec![]);
    assert_eq!(rig.indicator.overlays(), vec![OverlayState::Recording]);

    rig.save(|s| s.engine = EngineKind::None);
    rig.session.hotkey_pressed(t0 + ms(10_000));
    assert_eq!(
        rig.audio.open_handles(),
        0,
        "the second press closes the mic"
    );
    rig.wait_jobs(1);
    let before = rig.events().len();
    rig.session.hotkey_released(t0 + ms(10_080));

    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(rig.paster.calls(), pasted_into(W1));
    assert_eq!(
        rig.requests.calls(),
        vec![],
        "the stopping press ran the gate"
    );
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(10_000, RecordingEnd::Toggled)]
    );
    assert_eq!(job_count(&rig.events()), 1);
    assert_eq!(
        rig.events().len(),
        before,
        "the last release emitted an event"
    );
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(
        rig.indicator.overlays(),
        vec![
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden
        ]
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::Recording, false), (TrayState::Idle, false)]
    );
    assert_eq!(rig.cancel.calls(), vec![true, false]);
}

#[test]
fn the_mode_of_the_starting_press_governs_the_session_recording() {
    // P-013: the mode is read at the press that starts a recording. A hold
    // recording, with Toggle saved during it, still ends at its release (Released);
    // a toggle recording, with Hold saved during it, ignores its release and ends at
    // the next press (Toggled). Bite: the mode re-read at release or at the second
    // press (the first recording never ends, the second ends at its release).
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.save(|s| s.mode = Mode::Toggle);
    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);

    let t1 = t0 + ms(5000);
    rig.frames(&fixtures::speech_3s(), t1 + FIRST_FRAME);
    rig.session.hotkey_pressed(t1);
    rig.save(|s| s.mode = Mode::Hold);
    rig.session.hotkey_released(t1 + ms(80));
    assert_eq!(
        rig.audio.open_handles(),
        1,
        "the toggle recording ended at release"
    );
    rig.session.hotkey_pressed(t1 + ms(3000));
    rig.wait_jobs(2);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![
            (3000, RecordingEnd::Released),
            (3000, RecordingEnd::Toggled)
        ]
    );
    assert_eq!(rig.audio.start_calls(), 2);
    assert_eq!(rig.audio.open_handles(), 0);
}

#[test]
fn max_length_stop_queues_the_job_and_closes_the_mic() {
    // T-009 Acceptance failure branch (FR-03, decision #1): in both modes a recording
    // that reaches 10 min is stopped by the session's timer input: a tick 1 ms before
    // changes nothing; the tick at exactly 10 min closes the mic, emits
    // RecordingEnded (600000, MaxLength), queues the job (the text is pasted once) and
    // shows notice.max_length for 3 s from the stop (no tray error); Esc is released;
    // the user's later release does nothing. In toggle mode the press meant as "stop"
    // after it starts a new recording (OQ-21 (2)). Bite: no 10-min stop, the stop at
    // `>` 10 min, the audio dropped (no job), the mic left open, the notice missing,
    // the Esc claim kept, the release after the stop starting/ending something.
    for settings in [api_settings(), toggle_settings()] {
        let mode = settings.mode;
        let rig = Rig::new(settings, always(TEXT));
        let t0 = past();
        rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
        rig.session.hotkey_pressed(t0);
        if mode == Mode::Toggle {
            rig.session.hotkey_released(t0 + ms(80));
        }
        rig.session.tick(t0 + MAX_LENGTH - ms(1));
        assert_eq!(rig.audio.open_handles(), 1, "{mode:?}: stopped 1 ms early");
        assert_eq!(recording_ends(&rig.events()), vec![], "{mode:?}");

        let at = t0 + MAX_LENGTH;
        rig.session.tick(at);
        assert_eq!(rig.audio.open_handles(), 0, "{mode:?}: the mic stays open");
        rig.wait_jobs(1);
        assert_eq!(
            recording_ends(&rig.events()),
            vec![(600_000, RecordingEnd::MaxLength)],
            "{mode:?}"
        );
        assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()], "{mode:?}");
        assert_eq!(rig.paster.calls(), pasted_into(W1), "{mode:?}");
        // The notice runs until `at + 3 s`, minutes after the worker's real job end,
        // so it wins over Processing for the whole job.
        assert_eq!(
            rig.indicator.overlays(),
            vec![
                OverlayState::Recording,
                OverlayState::Message {
                    id: i18n::NOTICE_MAX_LENGTH,
                    params: vec![],
                    until: at + MESSAGE_DURATION,
                },
            ],
            "{mode:?}"
        );
        assert_eq!(
            rig.indicator.trays(),
            vec![(TrayState::Recording, false), (TrayState::Idle, false)],
            "{mode:?}"
        );
        assert_eq!(rig.cancel.calls(), vec![true, false], "{mode:?}");

        let before = rig.events().len();
        rig.session.hotkey_released(at + ms(500));
        assert_eq!(
            rig.events().len(),
            before,
            "{mode:?}: the release did something"
        );
        assert_eq!(rig.audio.start_calls(), 1, "{mode:?}");

        if mode == Mode::Toggle {
            let t1 = at + ms(5000);
            rig.frames(&fixtures::speech_3s(), t1 + FIRST_FRAME);
            rig.session.hotkey_pressed(t1);
            assert_eq!(rig.audio.start_calls(), 2, "OQ-21 (2): a new recording");
            assert_eq!(rig.audio.open_handles(), 1);
            rig.session.hotkey_pressed(t1 + ms(3000));
            rig.wait_jobs(2);
            assert_eq!(
                recording_ends(&rig.events()),
                vec![
                    (600_000, RecordingEnd::MaxLength),
                    (3000, RecordingEnd::Toggled)
                ]
            );
        }
    }
}

#[test]
fn the_session_timer_stops_a_recording_at_its_max_length() {
    // The real timer thread (not the test) ends a recording at 10 min: the press is
    // stamped 10 min - 500 ms ago, so its deadline is 500 ms from now; within the
    // budget the recording ends MaxLength, measured at least 10 min, the mic closes
    // and the job is delivered. Bite: run_timer not woken for the recording's
    // deadline (it sleeps on the message deadline only), the timer ticking without
    // the stop path (the recording stays on).
    let Some(t0) = try_ago(MAX_LENGTH - ms(500)) else {
        skip("the monotonic clock is younger than 10 minutes on this host");
        return;
    };
    let rig = Rig::new(api_settings(), always(TEXT));
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    assert!(
        eventually(|| !recording_ends(&rig.events()).is_empty()),
        "the timer never stopped the recording: {:?}",
        rig.events()
    );
    let ends = recording_ends(&rig.events());
    assert_eq!(ends.len(), 1);
    let (duration, end) = ends[0];
    assert_eq!(end, RecordingEnd::MaxLength);
    // No upper bound on the measured length (T-080 I2: no spec tolerance; a timer
    // that never fires fails `eventually` above).
    assert!(duration >= 600_000, "stopped after {duration} ms");
    rig.wait_jobs(1);
    assert_eq!(rig.audio.open_handles(), 0);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
}

#[test]
fn esc_discards_nothing_sent_indicator_off_mic_closed() {
    // T-009 Acceptance "Esc cancel" (FR-22), in both modes: Esc during a recording
    // closes the mic, turns the indicator off (overlay Hidden, tray Idle; no message,
    // no Processing), emits RecordingEnded (2000, Cancelled), releases the Esc claim
    // and sends nothing (no engine call, no clipboard, no paste); the
    // hold's later release does nothing. The next recording is the only job. Bite:
    // Esc ignored (the release delivers it), the audio queued as a job, the capture
    // left open, a message shown, the claim kept, the release after Esc starting a
    // stop.
    for settings in [api_settings(), toggle_settings()] {
        let mode = settings.mode;
        let rig = Rig::new(settings, always(TEXT));
        let t0 = past();
        rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
        rig.session.hotkey_pressed(t0);
        if mode == Mode::Toggle {
            rig.session.hotkey_released(t0 + ms(80));
        }
        rig.session.esc_pressed(t0 + ms(2000));
        assert_eq!(rig.audio.open_handles(), 0, "{mode:?}: the mic stays open");
        assert_eq!(
            rig.indicator.overlays(),
            vec![OverlayState::Recording, OverlayState::Hidden],
            "{mode:?}"
        );
        assert_eq!(
            rig.indicator.trays(),
            vec![(TrayState::Recording, false), (TrayState::Idle, false)],
            "{mode:?}"
        );
        assert_eq!(
            recording_ends(&rig.events()),
            vec![(2000, RecordingEnd::Cancelled)],
            "{mode:?}"
        );
        assert_eq!(rig.cancel.calls(), vec![true, false], "{mode:?}");
        let before = rig.events().len();
        rig.session.hotkey_released(t0 + ms(2500));
        assert_eq!(
            rig.events().len(),
            before,
            "{mode:?}: the release after Esc"
        );

        // Barrier: the FIFO runs jobs in order, so a job queued by the cancelled
        // recording would run before this one.
        let t1 = t0 + ms(5000);
        rig.frames(&fixtures::speech_3s(), t1 + FIRST_FRAME);
        rig.session.hotkey_pressed(t1);
        match mode {
            Mode::Hold => rig.session.hotkey_released(t1 + ms(3000)),
            Mode::Toggle => rig.session.hotkey_pressed(t1 + ms(3000)),
        }
        rig.wait_jobs(1);
        assert_eq!(
            rig.engine.factory_calls(),
            1,
            "{mode:?}: the cancelled audio was sent"
        );
        assert_eq!(job_count(&rig.events()), 1, "{mode:?}");
        assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()], "{mode:?}");
        // The start window of each press, then one paste (the second recording's).
        let mut want = vec![PasterCall::CaptureStartWindow];
        want.extend(pasted_into(W1));
        assert_eq!(rig.paster.calls(), want, "{mode:?}");
    }
}

#[test]
fn dictation_and_esc_never_change_a_running_call() {
    // T-126 Acceptance "Esc and dictation never change the call" (I6): a call is
    // recording; a dictation hold that Esc cancels and a second hold that is delivered
    // run through the dictation session. The call keeps recording: no capture opened or
    // closed, no folder, no indicator call, no shell request, no log line. The other way
    // too: stopping the call does not move the dictation overlay or tray. Bite: the call
    // session reading the Esc claim, a shared indicator or tray state, a dictation press
    // that toggles the call.
    use call_support::CallRig;
    use voicen_core::call::session::Toggled;
    use voicen_core::call::{CallSource, StopReason};

    let call = CallRig::new();
    assert_eq!(
        call.session.toggle_record(true, CallSource::Hotkey),
        Toggled::Started
    );
    let snapshot = |c: &CallRig| {
        (
            c.indicator.calls(),
            c.source.opens(),
            c.source.open_handles(),
            c.source.stops(),
            c.folders(),
            c.shell.calls(),
            c.call_lines().len(),
        )
    };
    let before = snapshot(&call);

    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.esc_pressed(t0 + ms(2000));
    rig.session.hotkey_released(t0 + ms(2500));
    let t1 = t0 + ms(5000);
    rig.frames(&fixtures::speech_3s(), t1 + FIRST_FRAME);
    rig.session.hotkey_pressed(t1);
    rig.session.hotkey_released(t1 + ms(3000));
    rig.wait_jobs(1);

    assert!(
        call.session.is_recording(),
        "dictation and Esc left the call on"
    );
    assert_eq!(
        snapshot(&call),
        before,
        "the call saw nothing of the dictation"
    );

    let overlays = rig.indicator.overlays();
    let trays = rig.indicator.trays();
    assert!(call.session.stop(StopReason::User));
    assert_eq!(
        rig.indicator.overlays(),
        overlays,
        "the call stop moved the overlay"
    );
    assert_eq!(
        rig.indicator.trays(),
        trays,
        "the call stop moved the dictation tray"
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
}

#[test]
fn esc_while_idle_or_processing_changes_nothing() {
    // FR-22 is a recording-only action: Esc while idle emits nothing and touches no
    // port; Esc right after a hold (its job queued or running) leaves that job to
    // deliver. Bite: esc_pressed cancelling the queued job, publishing while idle,
    // claiming or releasing Esc while idle.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.session.esc_pressed(t0);
    assert!(rig.events().is_empty(), "{:?}", rig.events());
    assert!(
        rig.indicator.calls().is_empty(),
        "{:?}",
        rig.indicator.calls()
    );
    assert_eq!(rig.cancel.calls(), Vec::<bool>::new());

    rig.hold(&fixtures::speech_3s(), t0 + ms(1000), ms(3000));
    rig.session.esc_pressed(t0 + ms(4001));
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(3000, RecordingEnd::Released)]
    );
    assert_eq!(rig.cancel.calls(), vec![true, false]);
}

#[test]
fn cancel_key_claimed_only_while_recording() {
    // FR-22 "Esc is claimed only while recording; elsewhere it reaches the focused
    // app": the session claims at the start of every recording and releases when it
    // ends (release, too-short discard, Esc), once each: auto-repeat presses do not
    // re-claim, a press whose capture fails claims nothing. Bite: Esc claimed at
    // session start or never released, a claim per press, a claim for a failed
    // capture, the discard path not releasing.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    assert_eq!(rig.cancel.calls(), Vec::<bool>::new(), "claimed at start");

    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    assert_eq!(rig.cancel.calls(), vec![true]);
    rig.session.hotkey_pressed(t0 + ms(100));
    rig.session.hotkey_pressed(t0 + ms(200));
    assert_eq!(rig.cancel.calls(), vec![true], "auto-repeat re-claimed");
    rig.session.hotkey_released(t0 + ms(3000));
    assert_eq!(rig.cancel.calls(), vec![true, false]);
    rig.wait_jobs(1);

    rig.session.hotkey_pressed(t0 + ms(5000));
    rig.session.hotkey_released(t0 + ms(5299));
    assert_eq!(
        rig.cancel.calls(),
        vec![true, false, true, false],
        "too short"
    );

    rig.audio.set_start_error(Some(CaptureError::AccessDenied));
    rig.session.hotkey_pressed(t0 + ms(6000));
    rig.session.hotkey_released(t0 + ms(7000));
    rig.audio.set_start_error(None);
    assert_eq!(
        rig.cancel.calls(),
        vec![true, false, true, false],
        "claimed for a failed capture"
    );

    rig.session.hotkey_pressed(t0 + ms(12_000));
    rig.session.esc_pressed(t0 + ms(13_000));
    assert_eq!(
        rig.cancel.calls(),
        vec![true, false, true, false, true, false]
    );
}

#[test]
fn cancel_key_is_released_at_the_stop_not_at_the_finish() {
    // The claim follows the controller's recording state, not the capture: once the
    // release has ended the recording, Esc is released before the (slow) capture stop
    // returns, and an Esc that arrives during that stop changes nothing (the job is
    // still delivered). Bite: the claim synced only in publish, which returns early
    // while a stop is in flight (Esc held through the whole stop), Esc during the
    // stop cancelling the finished recording.
    let (source, stop_entered, stop_go) = BlockingStopSource::new();
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            audio: Some(source.clone()),
            ..Custom::default()
        },
    );
    let t0 = past();
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(
        &fixtures::speech_3s(),
        t0 + FIRST_FRAME,
    )];
    source.block_stop.store(true, Ordering::SeqCst);
    rig.session.hotkey_pressed(t0);
    let session = &rig.session;
    thread::scope(|s| {
        let releasing = s.spawn(move || session.hotkey_released(t0 + ms(3000)));
        assert!(
            stop_entered.recv_timeout(BUDGET).is_ok(),
            "the capture was never stopped"
        );
        assert_eq!(
            rig.cancel.calls(),
            vec![true, false],
            "Esc held during the stop"
        );
        session.esc_pressed(t0 + ms(3001));
        stop_go.send(()).expect("the stop is waiting");
        releasing.join().expect("the release returns");
    });
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(3000, RecordingEnd::Released)]
    );
    assert_eq!(rig.cancel.calls(), vec![true, false]);
}

#[test]
fn refused_cancel_key_keeps_recording_and_emits_esc_unavailable() {
    // T-009 Acceptance "Esc unavailable" (FR-22, events.md `esc_unavailable`): when
    // the shell reports the Esc claim refused during a recording, the session emits
    // one Warning{EscUnavailable} and the recording goes on to a normal delivery; a
    // successful claim, or a stale refusal after the recording ended, emits nothing.
    // Bite: the warning missing, the recording stopped or discarded on the refusal, a
    // warning for a stale result or for a granted claim.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.cancel_key_result(true, true, t0 + ms(5));
    assert_eq!(warnings(&rig.events()), vec![], "a granted claim warned");
    // T-212: a hold recording is cancelled by the claim under the hotkey's modifiers,
    // so that claim refused (bare granted) is the refusal that warns.
    rig.session.cancel_key_result(true, false, t0 + ms(10));
    assert_eq!(warnings(&rig.events()), vec![WarningCode::EscUnavailable]);
    assert_eq!(
        rig.audio.open_handles(),
        1,
        "the refusal stopped the recording"
    );
    assert_eq!(rig.indicator.overlays(), vec![OverlayState::Recording]);

    rig.session.hotkey_released(t0 + ms(3000));
    rig.wait_jobs(1);
    rig.session.cancel_key_result(false, false, t0 + ms(3010));
    assert_eq!(
        warnings(&rig.events()),
        vec![WarningCode::EscUnavailable],
        "a stale refusal warned"
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(3000, RecordingEnd::Released)]
    );
}

// ---- T-212: the meaning of a refused Esc claim depends on the live recording's mode ----
//
// Pinned API: `DictationSession::cancel_key_result(bare: bool, modified: bool, at)`,
// both claims' outcomes (true = granted). Only one claim can cancel a given recording:
// Hold -> the claim under the hotkey's modifiers (`modified`), Toggle -> bare Esc
// (`bare`). Red today: the old signature takes one bool, so these do not compile
// (the contract change is the expected red); the shell tests of src-tauri/tests/hotkey.rs
// cover the same on Windows CI.

/// Starts a recording in `mode`, reports the claims' outcomes, returns the warnings.
fn warnings_after_claims(mode: Mode, bare: bool, modified: bool) -> Vec<WarningCode> {
    let mut s = api_settings();
    s.mode = mode;
    let rig = Rig::new(s, always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.cancel_key_result(bare, modified, t0 + ms(5));
    let got = warnings(&rig.events());
    assert_eq!(
        rig.audio.open_handles(),
        1,
        "{mode:?}: the result stopped the recording"
    );
    got
}

#[test]
fn hold_recording_does_not_warn_when_only_the_bare_claim_is_refused() {
    // The owner's case: Esc under the held modifiers cancels the hold. Bite: warn on
    // `!(bare && modified)` (today's behaviour), or on a bare refusal in hold mode.
    assert_eq!(
        warnings_after_claims(Mode::Hold, false, true),
        vec![],
        "hold: a refused bare claim warned although the modified one cancels"
    );
}

#[test]
fn hold_recording_warns_once_when_the_modified_claim_is_refused() {
    // Bite: no warning for the modified refusal (the only real hold-mode failure),
    // or the mode ignored (judging bare).
    assert_eq!(
        warnings_after_claims(Mode::Hold, true, false),
        vec![WarningCode::EscUnavailable]
    );
}

#[test]
fn toggle_recording_does_not_warn_when_only_the_modified_claim_is_refused() {
    // Bite: the modified claim judged in toggle mode, or today's `bare && modified`.
    assert_eq!(
        warnings_after_claims(Mode::Toggle, true, false),
        vec![],
        "toggle: a refused modified claim warned although bare Esc cancels"
    );
}

#[test]
fn toggle_recording_warns_once_when_the_bare_claim_is_refused() {
    // Bite: no warning for the bare refusal in toggle mode, or the mode inverted.
    assert_eq!(
        warnings_after_claims(Mode::Toggle, false, true),
        vec![WarningCode::EscUnavailable]
    );
}

#[test]
fn granted_claims_never_warn_in_either_mode() {
    // Bite: a warning on a granted pair (inverted test).
    for mode in [Mode::Hold, Mode::Toggle] {
        assert_eq!(warnings_after_claims(mode, true, true), vec![], "{mode:?}");
    }
}

#[test]
fn both_claims_refused_warn_once_in_either_mode() {
    // Esc cannot cancel at all. Bite: a warning per claim (two), or none.
    for mode in [Mode::Hold, Mode::Toggle] {
        assert_eq!(
            warnings_after_claims(mode, false, false),
            vec![WarningCode::EscUnavailable],
            "{mode:?}"
        );
    }
}

#[test]
fn a_refusal_reported_after_the_recording_ended_never_warns_in_either_mode() {
    // A stale result (the recording is over): no live mode to judge by, no warning.
    // Bite: a default mode judged when nothing is live.
    for mode in [Mode::Hold, Mode::Toggle] {
        let mut s = api_settings();
        s.mode = mode;
        let rig = Rig::new(s, always(TEXT));
        let t0 = past();
        rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
        rig.session.hotkey_pressed(t0);
        match mode {
            Mode::Hold => rig.session.hotkey_released(t0 + ms(3000)),
            Mode::Toggle => rig.session.hotkey_pressed(t0 + ms(3000)),
        }
        rig.wait_jobs(1);
        rig.session.cancel_key_result(false, true, t0 + ms(3010));
        rig.session.cancel_key_result(true, false, t0 + ms(3011));
        rig.session.cancel_key_result(false, false, t0 + ms(3012));
        assert_eq!(
            warnings(&rig.events()),
            vec![],
            "{mode:?}: a stale result warned"
        );
    }
}

#[test]
fn saved_settings_reach_the_next_press() {
    // Row 16 (P-013): engine none blocks the first press; after engine = Api is
    // saved through the real SettingsService, the next hold records and delivers
    // with the saved engine. Bite: the snapshot cached when the session started
    // (still blocked), the settings read from somewhere else.
    let mut s = api_settings();
    s.engine = EngineKind::None;
    let rig = Rig::new(s, always(TEXT));
    let t0 = past();
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(1000));
    assert_eq!(
        rig.requests.calls(),
        vec![ShellRequestCall::OpenSettings(SettingsTab::Engine, None)]
    );
    assert_eq!(rig.audio.start_calls(), 0);

    rig.save(|s| s.engine = EngineKind::Api);
    rig.hold(&fixtures::speech_3s(), t0 + ms(5000), ms(3000));
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(rig.requests.calls().len(), 1, "blocked again");
    let engines: Vec<EngineKind> = rig.engine.settings().iter().map(|s| s.engine).collect();
    assert_eq!(engines, vec![EngineKind::Api]);
}

/// The exact line a blocked press writes (T-006 Refresh 5): WARN like the other
/// dictations that did not happen, no `rec=` (a blocked press is not a
/// recording), the reason through a closed table. The log clock is fixed at
/// `NOON_UTC`, offset 0.
const BLOCKED_LINE: &str =
    "2026-10-04T12:00:00.000+00:00 WARN dictation outcome=blocked reason=no_engine";

#[test]
fn a_blocked_press_writes_one_log_line_and_takes_no_recording_number() {
    // T-006 Refresh 5, red test 1 (invariant: every press that reaches the app
    // leaves exactly one log line that says what happened to it). Engine none:
    // each press writes exactly one `dictation outcome=blocked reason=no_engine`
    // line through the release LogObserver (the only writer of dictation lines),
    // at the press; its release writes nothing; no transcript, URL or key reaches
    // the file. A blocked press takes no RecordingId: the first recording after
    // it is still rec=0. Bite: no event for a blocked press (today: no line), one
    // event per blocked action (notice + open settings: two lines), a line at the
    // release too, a blocked event the observer maps to no line, a recording id
    // taken for the blocked press (rec=2 below).
    let tmp = TempDir::new();
    let dir = tmp.path().join("logs");
    let (log, _clock, _seen) = diag_support::open_log(
        &dir,
        diag_support::at(diag_support::NOON_UTC, 0),
        0,
        LogConfig::default(),
    );
    let log_observer: Arc<dyn PipelineObserver> = Arc::new(LogObserver::new(Arc::clone(&log)));
    let mut s = api_settings();
    s.engine = EngineKind::None;
    let rig = Rig::with(
        s,
        always(TEXT),
        Custom {
            also_observe: Some(log_observer),
            ..Custom::default()
        },
    );
    let lines = || {
        if dir.join(diag_support::ACTIVE).exists() {
            diag_support::active_lines(&dir)
        } else {
            Vec::new()
        }
    };

    let t0 = past();
    rig.session.hotkey_pressed(t0);
    assert_eq!(
        lines(),
        vec![BLOCKED_LINE.to_string()],
        "after one blocked press"
    );
    rig.session.hotkey_released(t0 + ms(3000));
    assert_eq!(
        lines(),
        vec![BLOCKED_LINE.to_string()],
        "the release of a blocked press changed the log"
    );
    rig.session.hotkey_pressed(t0 + ms(4000));
    rig.session.hotkey_released(t0 + ms(7000));
    assert_eq!(
        lines(),
        vec![BLOCKED_LINE.to_string(); 2],
        "exactly one line per blocked press"
    );
    assert_eq!(
        rig.audio.start_calls(),
        0,
        "a blocked press opened the microphone"
    );

    rig.save(|s| s.engine = EngineKind::Api);
    rig.hold(&fixtures::speech_3s(), t0 + ms(10_000), ms(3000));
    rig.wait_jobs(1);
    assert!(
        eventually(|| lines().len() == 3),
        "the hold after the save wrote no third line: {:#?}",
        lines()
    );
    let all = lines();
    for raw in &all {
        // Grammar and closed value sets (diag_support), blocked lines included.
        diag_support::closed(raw);
        for secret in [KEY, TEXT, "example.com", "SECRET"] {
            assert!(!raw.contains(secret), "{secret:?} reached the log: {raw}");
        }
    }
    let hold = diag_support::closed(&all[2]);
    assert_eq!(hold.head, "dictation", "{}", hold.raw);
    assert_eq!(hold.get("outcome"), Some("delivered"), "{}", hold.raw);
    assert_eq!(
        hold.get("rec"),
        Some("0"),
        "a blocked press took a recording number: {}",
        hold.raw
    );
}

#[test]
fn a_first_run_session_records_on_the_first_press_after_a_save() {
    // T-006 Refresh 5, pin 2 (expected green; refutes H8 in core): a session over
    // a FirstRun SettingsService (no file: engine none) is not different from a
    // loaded one on the press path. `save(engine = local_server)` while the
    // session runs, then the next hold opens the microphone exactly once, asks
    // for no settings window and runs the job with the saved engine and URL.
    // Bite: a snapshot cached at session start (or at the load outcome), a
    // first-run flag on the press path, a restart needed for the save to apply.
    let creds = Arc::new(FakeCredentialStore::new());
    let (service, outcome) = SettingsService::load_or_init(
        SettingsDeps {
            file: Arc::new(FakeSettingsFile::new()),
            credentials: creds.clone(),
            autostart: Arc::new(FakeAutostart::new()),
            hotkeys: Arc::new(FakeHotkeyRegistrar::new()),
            local_models: Arc::new(FakeDownloadedModels::new(&["base"])),
            clock: Arc::new(FakeClock::at(
                UNIX_EPOCH + Duration::from_secs(1_709_251_199),
            )),
            call_roots: Arc::new(voicen_core::settings::roots::FakeCallRoots::new()),
        },
        OS,
    );
    assert_eq!(
        outcome,
        LoadOutcome::FirstRun(defaults(OS)),
        "premise: a first run with the defaults"
    );
    assert_eq!(
        defaults(OS).engine,
        EngineKind::None,
        "premise: engine none"
    );
    let rig = Rig::over(service, creds, always(TEXT), Custom::default());

    rig.save(|s| {
        s.engine = EngineKind::LocalServer;
        s.local_server.base_url = NEVER_CONTACTED_URL.to_string();
    });
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    assert_eq!(rig.audio.start_calls(), 1, "the first press after the save");
    rig.wait_jobs(1);
    assert_eq!(
        rig.requests.calls(),
        vec![],
        "a settings window was asked for"
    );
    let used: Vec<(EngineKind, String)> = rig
        .engine
        .settings()
        .iter()
        .map(|s| (s.engine, s.local_server.base_url.clone()))
        .collect();
    assert_eq!(
        used,
        vec![(EngineKind::LocalServer, NEVER_CONTACTED_URL.to_string())]
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
}

#[test]
fn hotkey_registration_sets_and_clears_the_tray_hotkey_error() {
    // Row 17 (FR-011, FR-028): a failed registration shows HotkeyError; it stays
    // through a recording, a delivered job and the tray menu (none of them
    // publishes another tray state); a successful registration brings back Idle.
    // T-055 (changed contract; was "the overlay shows only the recording"): the
    // failure also shows the hotkey notice first and asks once for settings on the
    // hotkey field; the success asks for nothing. Bite: the input not wired,
    // HotkeyError cleared by the delivery or the menu, Recording shown over
    // HotkeyError.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.session.hotkey_registration(false, t0);
    assert_eq!(rig.indicator.trays(), vec![(TrayState::HotkeyError, false)]);
    rig.hold(&fixtures::speech_3s(), t0 + ms(1000), ms(3000));
    rig.wait_jobs(1);
    rig.session.tray_menu_opened(t0 + ms(10_000));
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::HotkeyError, false)],
        "kept through a recording, a delivery and the tray menu"
    );
    // The notice was raised at a past instant: the timer may have expired it
    // (Hidden) before the press replaced it.
    let mut overlays = rig.indicator.overlays();
    assert!(
        !overlays.is_empty() && is_hotkey_notice(&overlays[0]),
        "the failed registration showed no hotkey notice first: {overlays:?}"
    );
    overlays.remove(0);
    if overlays.first() == Some(&OverlayState::Hidden) {
        overlays.remove(0);
    }
    assert_eq!(
        overlays,
        vec![
            OverlayState::Recording,
            OverlayState::Processing,
            OverlayState::Hidden
        ]
    );
    rig.session.hotkey_registration(true, t0 + ms(11_000));
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::HotkeyError, false), (TrayState::Idle, false)]
    );
    assert_eq!(
        format!("{:?}", rig.requests.calls()),
        HOTKEY_FIELD_REQUEST,
        "one request for the hotkey field, none for the success"
    );
}

// ---- T-055: the startup failure branch of a hotkey registration --------------------

/// The notice a failed registration shows (T-055; spelled here, not taken from the
/// code under test).
const HOTKEY_NOTICE: &str = "notice.hotkey_unavailable";

/// `FakeShellRequests::calls()` after exactly one request for settings on the
/// Recording tab with the hotkey field focused, through its `Debug` form, so this
/// binary compiles before T-055 gives `ShellRequestCall::OpenSettings` its field
/// (red on the assertion, not on the build).
const HOTKEY_FIELD_REQUEST: &str = "[OpenSettings(Recording, Some(RecordingHotkey))]";

/// The catalog id of a `MessageId` (its serialized form, contracts/ipc.md).
fn catalog_id(id: i18n::MessageId) -> String {
    serde_json::to_value(id)
        .expect("a MessageId serializes")
        .as_str()
        .expect("a JSON string")
        .to_string()
}

/// The hotkey notice at any `until`, with no params.
fn is_hotkey_notice(o: &OverlayState) -> bool {
    matches!(o, OverlayState::Message { id, params, .. }
        if catalog_id(*id) == HOTKEY_NOTICE && params.is_empty())
}

#[test]
fn a_failed_registration_shows_the_notice_then_asks_for_the_hotkey_field() {
    // T-055 Acceptance "taken at start → tray error and settings opened on Recording
    // with the hotkey field focused" (spec 004 R-4; invariant: every failed
    // registration goes through hotkey_registration(false)): tray HotkeyError, then
    // the hotkey notice for 3 s from the failure, then one request for settings on
    // Recording / recording.hotkey, in that order; nothing else. Bite: no request
    // (today), the Engine tab or no field, the request before the publish, no notice
    // or another id, the notice raised as a failure (tray Error instead of
    // HotkeyError).
    let ui = Arc::new(Sequence::default());
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            ui: Some(ui.clone()),
            ..Custom::default()
        },
    );
    let tf = now();
    rig.session.hotkey_registration(false, tf);

    let hidden = Step::Overlay(OverlayState::Hidden);
    let steps = settled(lock(&ui.steps).clone(), hidden, tf);
    assert_eq!(steps.len(), 3, "{steps:?}");
    assert_eq!(steps[0], Step::Tray(TrayState::HotkeyError, false));
    match &steps[1] {
        Step::Overlay(OverlayState::Message { id, params, until }) => {
            assert_eq!(catalog_id(*id), HOTKEY_NOTICE);
            assert!(params.is_empty(), "{params:?}");
            assert_eq!(*until, tf + MESSAGE_DURATION, "the notice lasts 3 s");
        }
        other => panic!("expected the hotkey notice, got {other:?}"),
    }
    assert_eq!(
        steps[2],
        Step::OpenSettings(SettingsTab::Recording, Some(FieldId::RecordingHotkey))
    );
    assert_eq!(rig.audio.start_calls(), 0);
    assert!(rig.events().is_empty(), "{:?}", rig.events());
}

#[test]
fn a_successful_registration_shows_and_asks_nothing() {
    // T-055: only a failure notifies. A failure then a success: exactly one request
    // (the failure's), one notice, and the success publishes Idle only. Bite: the
    // notice / request raised on every registration result, or on the success too.
    let rig = Rig::new(api_settings(), always(TEXT));
    let tf = now();
    rig.session.hotkey_registration(false, tf);
    rig.session.hotkey_registration(true, tf + ms(100));
    assert_eq!(format!("{:?}", rig.requests.calls()), HOTKEY_FIELD_REQUEST);
    let notices = rig
        .indicator
        .overlays()
        .iter()
        .filter(|o| matches!(o, OverlayState::Message { .. }))
        .count();
    assert_eq!(notices, 1, "{:?}", rig.indicator.overlays());
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::HotkeyError, false), (TrayState::Idle, false)]
    );
}

#[test]
fn hotkey_registered_follows_the_last_registration_result() {
    // T-055 Q1 (developer-added): the startup executor asks the session whether the
    // hotkey works; the answer is the controller's, never a copy. Bite: a flag set
    // only by the failure (never cleared by a later success), or the opposite sense.
    let rig = Rig::new(api_settings(), always(TEXT));
    assert!(rig.session.hotkey_registered(), "before any report");
    rig.session.hotkey_registration(false, now());
    assert!(!rig.session.hotkey_registered(), "after a failure");
    rig.session.hotkey_registration(true, now());
    assert!(rig.session.hotkey_registered(), "after a success");
}

#[test]
fn the_settings_request_of_a_failed_registration_is_made_outside_the_session_lock() {
    // T-055 seam ("open_settings ... after the lock", like the blocked press): the
    // shell's opener may call back into the session; here the request calls
    // `tray_menu_opened` on the same thread. Made under the session lock, that call
    // never returns. The registration runs on a helper thread bounded by BUDGET.
    // Bite: `requests.open_settings` called inside the locked section of
    // `hotkey_registration`; no request at all (today).
    let ui = Arc::new(Sequence::default());
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            ui: Some(ui.clone()),
            ..Custom::default()
        },
    );
    ui.reenter
        .set(Arc::downgrade(&rig.session))
        .unwrap_or_else(|_| panic!("reenter set twice"));
    let session = Arc::clone(&rig.session);
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        session.hotkey_registration(false, now());
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(BUDGET).is_err() {
        // The helper holds the session lock forever: dropping the rig would wait
        // for it too.
        std::mem::forget(rig);
        panic!("hotkey_registration(false) did not return within {BUDGET:?}: the settings request was made under the session lock");
    }
    let opens: Vec<Step> = lock(&ui.steps)
        .iter()
        .filter(|s| matches!(s, Step::OpenSettings(..)))
        .cloned()
        .collect();
    assert_eq!(
        opens,
        vec![Step::OpenSettings(
            SettingsTab::Recording,
            Some(FieldId::RecordingHotkey)
        )]
    );
}

// ---- T-010: notify once per transition registered -> failed (decision #131) ---------

/// How many times the hotkey notice was published (each raise has its own `until`, so a
/// second raise is a second publish even inside the first one's 3 s).
fn hotkey_notices(rig: &Rig) -> usize {
    rig.indicator
        .overlays()
        .iter()
        .filter(|o| is_hotkey_notice(o))
        .count()
}

#[test]
fn a_failed_registration_while_already_failing_neither_notifies_nor_asks_again() {
    // T-010 invariant (2), decision #131 (OQ-28 (a)): the notice and the settings
    // request come only on the transition registered -> failed. A second failure while
    // HotkeyError is on (the resume/unlock retry of a still-taken hotkey) keeps the tray
    // HotkeyError and the hotkey not registered, and raises no second notice and no
    // second OpenSettings, also once the first notice's 3 s are over. Bite: the notice
    // and request made on every `false` (today), the error read after the controller
    // update (then no failure ever notifies; the T-055 tests go red too), the retry
    // clearing HotkeyError.
    let rig = Rig::new(api_settings(), always(TEXT));
    let tf = now();
    rig.session.hotkey_registration(false, tf);
    rig.session.hotkey_registration(false, tf + ms(5000));

    assert_eq!(
        format!("{:?}", rig.requests.calls()),
        HOTKEY_FIELD_REQUEST,
        "exactly one settings request for two failures in a row"
    );
    assert_eq!(
        hotkey_notices(&rig),
        1,
        "the notice was raised again while already failing: {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![(TrayState::HotkeyError, false)],
        "the tray left HotkeyError on the second failure"
    );
    assert!(!rig.session.hotkey_registered());
    assert!(rig.events().is_empty(), "{:?}", rig.events());
}

#[test]
fn failure_success_failure_notifies_twice() {
    // T-010 invariant (2), decision #131: a success clears the error, so the next
    // failure is a new transition registered -> failed and notifies again: false,
    // true, false give two notices and two OpenSettings(Recording, RecordingHotkey),
    // and the tray HotkeyError, Idle, HotkeyError. Bite: a "notified once" flag that a
    // success does not reset (one request), the transition taken from the first
    // result ever instead of the controller's current error.
    let rig = Rig::new(api_settings(), always(TEXT));
    let tf = now();
    rig.session.hotkey_registration(false, tf);
    rig.session.hotkey_registration(true, tf + ms(4000));
    rig.session.hotkey_registration(false, tf + ms(8000));

    assert_eq!(
        format!("{:?}", rig.requests.calls()),
        "[OpenSettings(Recording, Some(RecordingHotkey)), OpenSettings(Recording, Some(RecordingHotkey))]",
        "one settings request per transition to failed"
    );
    assert_eq!(
        hotkey_notices(&rig),
        2,
        "one notice per transition to failed: {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        rig.indicator.trays(),
        vec![
            (TrayState::HotkeyError, false),
            (TrayState::Idle, false),
            (TrayState::HotkeyError, false)
        ]
    );
    assert!(!rig.session.hotkey_registered());
}

// ---- T-010: suspend ends a live recording (spec 001 edge case "sleep while recording") --

#[test]
fn a_suspend_during_a_hold_ends_it_suspended_and_its_audio_goes_on_to_one_job() {
    // T-010 Acceptance "Suspend during a recording ends it as Suspended and the audio so
    // far goes on to one job, with no 0.3 s discard; the later release does nothing"
    // (invariant 3): a hold suspended 100 ms after its press (under MIN_HOLD) goes
    // through the stop path: the device is closed once `suspended` returns (NFR-02),
    // RecordingEnded (100, Suspended), one job whose text is pasted once, Esc claimed
    // for the recording and given back. The user's release after resume then finds no
    // recording: no event, no second job, no second capture. Bite: suspended as a
    // cancel (no job), routed through `release` (TooShort discard), end
    // Released/DeviceLost, the device closed later or never, the controller left live
    // (the release then stops it as Released 3000).
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    assert_eq!(rig.audio.open_handles(), 1, "premise: recording");
    rig.session.suspended(t0 + ms(100));
    assert_eq!(
        rig.audio.open_handles(),
        0,
        "the device is still open after suspended returned"
    );
    rig.wait_jobs(1);
    let before = rig.events().len();
    rig.session.hotkey_released(t0 + ms(3000));

    assert_eq!(
        recording_ends(&rig.events()),
        vec![(100, RecordingEnd::Suspended)]
    );
    assert_eq!(
        rig.events().len(),
        before,
        "the release after the suspend emitted: {:?}",
        rig.events()
    );
    assert_eq!(job_count(&rig.events()), 1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(rig.engine.transcribed().len(), 1, "one job transcribed");
    assert_eq!(rig.audio.start_calls(), 1);
    assert_eq!(rig.audio.open_handles(), 0);
    assert_eq!(rig.cancel.calls(), vec![true, false]);
}

#[test]
fn a_suspend_during_a_toggle_recording_delivers_it_and_the_next_press_starts_anew() {
    // T-010 invariant (3), toggle mode: no release can end it, so the suspend at press
    // + 5 s is the stop: RecordingEnded (5000, Suspended), one job pasted, the device
    // closed; the next press starts a new recording (it is not taken as the toggle's
    // stopping press). Bite: suspend handled only for hold recordings (the toggle stays
    // on until its 10 min), the controller left live (the next press stops instead of
    // starting).
    let rig = Rig::new(toggle_settings(), always(TEXT));
    let t0 = past();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(80));
    assert_eq!(
        rig.audio.open_handles(),
        1,
        "premise: the toggle recording is on"
    );
    rig.session.suspended(t0 + ms(5000));
    assert_eq!(rig.audio.open_handles(), 0, "the device is still open");
    rig.wait_jobs(1);
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(5000, RecordingEnd::Suspended)]
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);

    rig.frames(&fixtures::speech_3s(), t0 + ms(8000) + FIRST_FRAME);
    rig.session.hotkey_pressed(t0 + ms(8000));
    assert_eq!(rig.audio.start_calls(), 2, "the next press did not start");
    assert_eq!(rig.audio.open_handles(), 1);
}

#[test]
fn a_suspend_while_idle_changes_nothing() {
    // T-010 seam: a suspend with no recording on (the machine sleeps while idle, or
    // after a recording ended) emits nothing, opens or closes no device and publishes
    // nothing new; the next hold works as usual. Bite: a RecordingEnded or a job for no
    // recording, an indicator publish (Hidden flash), a suspend that blocks the next
    // press.
    let rig = Rig::new(api_settings(), always(TEXT));
    let t0 = past();
    rig.session.suspended(t0);
    assert!(rig.events().is_empty(), "{:?}", rig.events());
    assert_eq!(rig.audio.start_calls(), 0);
    assert!(
        rig.indicator.calls().is_empty(),
        "{:?}",
        rig.indicator.calls()
    );

    rig.hold(&fixtures::speech_3s(), t0 + ms(1000), ms(3000));
    rig.wait_jobs(1);
    rig.session.suspended(t0 + ms(9000));
    assert_eq!(
        recording_ends(&rig.events()),
        vec![(3000, RecordingEnd::Released)]
    );
    assert_eq!(job_count(&rig.events()), 1);
}

// ---- T-054: the one-time "logs cannot be written" notice ----------------------------

/// The notice of an unwritable log (T-054; contracts: specs/006 contracts/ipc.md),
/// spelled here, not taken from the code under test.
const LOGS_NOTICE: &str = "notice.logs_unwritable";

/// The declared `MessageId` with catalog id `id`; panics (red on the assertion,
/// not on the build) while it is not declared with `messages!`.
#[track_caller]
fn declared(id: &str) -> i18n::MessageId {
    *i18n::MESSAGE_IDS
        .iter()
        .find(|m| catalog_id(**m) == id)
        .unwrap_or_else(|| panic!("{id} is not declared with messages! (i18n::MESSAGE_IDS)"))
}

/// The logs notice with `{reason}` = the nested id `reason`, at any `until`.
fn is_logs_notice(o: &OverlayState, reason: &str) -> bool {
    matches!(o, OverlayState::Message { id, params, .. }
        if catalog_id(*id) == LOGS_NOTICE && *params == vec![("reason", reason.to_string())])
}

/// How many logs notices (any reason) were shown.
fn logs_notices(overlays: &[OverlayState]) -> usize {
    overlays
        .iter()
        .filter(|o| matches!(o, OverlayState::Message { id, .. } if catalog_id(*id) == LOGS_NOTICE))
        .count()
}

/// How long a test keeps watching for a second (wrong) notice.
const NOTICE_SETTLE: Duration = Duration::from_millis(300);

#[test]
fn notice_with_shows_the_message_for_3s_leaves_the_tray_and_a_press_drops_it() {
    // T-054 seam (3): the public `DictationSession::notice_with(id, params, at)` is
    // the controller's `notice_with` under the session lock plus one publish (the
    // `hotkey_registration` notice path, made public): the overlay shows
    // Message{id, params} until `at + 3 s`; no tray change, no event, no settings
    // request; the next press drops it (Recording replaces it). Bite: no publish
    // (nothing shown until the next change), the notice raised as a failure (tray
    // Error), params dropped, a duration other than MESSAGE_DURATION, a message
    // that survives the press.
    let rig = Rig::new(api_settings(), always(TEXT));
    let id = declared(LOGS_NOTICE);
    let params = vec![("reason", "logs_reason.disk_full".to_string())];
    let t = now();
    rig.session.notice_with(id, params.clone(), t);

    let overlays = settled(rig.indicator.overlays(), OverlayState::Hidden, t);
    assert_eq!(
        overlays,
        vec![OverlayState::Message {
            id,
            params,
            until: t + MESSAGE_DURATION,
        }]
    );
    assert_eq!(rig.indicator.trays(), vec![], "the tray is left as it was");
    assert!(rig.events().is_empty(), "{:?}", rig.events());
    assert!(
        rig.requests.calls().is_empty(),
        "{:?}",
        rig.requests.calls()
    );

    let tp = now();
    rig.session.hotkey_pressed(tp);
    let mut after = rig.indicator.overlays();
    after.remove(0);
    if passed(t, MESSAGE_DURATION) && after.first() == Some(&OverlayState::Hidden) {
        after.remove(0);
    }
    assert_eq!(
        after.first(),
        Some(&OverlayState::Recording),
        "the press did not replace the notice: {:?}",
        rig.indicator.overlays()
    );
    rig.session.hotkey_released(tp + ms(10));
}

#[test]
fn a_log_unwritable_before_the_session_shows_one_notice_when_the_session_attaches() {
    // T-054 Acceptance failure branch "the log fails before the dictation session
    // exists (at start)", the order of `run()`: the log opens over a file at the
    // logs path (NotADirectory) with the latch's callback, the session starts, the
    // latch attaches the session. The attach shows exactly one
    // Message{notice.logs_unwritable, reason = logs_reason.not_a_directory} before
    // it returns, through the session's controller (FakeIndicator); later failed
    // reopens (61 s apart, fake clock) and a whole dictation, whose line goes to the
    // degraded log, show no second notice; the dictation is delivered; the file at
    // the logs path is untouched. Bite: today's no-op callback (no notice), the
    // reason lost while latched, a notice per failed reopen, the session's
    // `logs_unwritable` not wired to `notice_with` (or wired to the tray), a
    // dictation blocked by the degraded log.
    let tmp = TempDir::new();
    let logs = tmp.path().join("logs");
    std::fs::write(&logs, b"not a directory\n").expect("plant a file at the logs path");
    let notice = Arc::new(voicen_core::diag::LogsNotice::new());
    let clock = Arc::new(FakeClock::at(diag_support::at(diag_support::NOON_UTC, 0)));
    let log = Arc::new(voicen_core::diag::Log::open(
        logs.clone(),
        clock.clone(),
        Arc::new(diag_support::Offset(0)),
        LogConfig::default(),
        notice.callback(),
    ));
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            also_observe: Some(Arc::new(LogObserver::new(Arc::clone(&log)))),
            ..Custom::default()
        },
    );
    assert!(
        rig.indicator.calls().is_empty(),
        "premise: nothing shown before the attach: {:?}",
        rig.indicator.calls()
    );

    notice.attach(Arc::clone(&rig.session) as Arc<dyn voicen_core::diag::LogsNoticeSink>);
    let shown = rig.indicator.overlays();
    assert!(
        shown.len() == 1 && is_logs_notice(&shown[0], "logs_reason.not_a_directory"),
        "the attach did not show the latched notice before it returned: {shown:?}"
    );
    assert_eq!(rig.indicator.trays(), vec![], "the tray is left as it was");

    for i in 1..=5u64 {
        clock.set(diag_support::at(diag_support::NOON_UTC + 61 * i, 0));
        log.write(voicen_core::diag::LogEvent::Warning {
            kind: voicen_core::diag::WarningKind::TrayFailed,
            os_code: None,
        });
    }
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    rig.wait_jobs(1);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(
        logs_notices(&rig.indicator.overlays()),
        1,
        "{:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        std::fs::read(&logs).expect("still a file"),
        b"not a directory\n"
    );
}

/// An indicator that writes a log line from `set_tray`, as the shell's tray does
/// (`tray.rs` render writes `tray_failed`, inline on the main thread), and records
/// every call in `shown`. `set_tray` is called under the session lock.
struct LogOnTray {
    shown: Arc<FakeIndicator>,
    log: Arc<voicen_core::diag::Log>,
}

impl Indicator for LogOnTray {
    fn set_tray(&self, state: TrayState, retry_available: bool) {
        self.log.write(voicen_core::diag::LogEvent::Warning {
            kind: voicen_core::diag::WarningKind::TrayFailed,
            os_code: None,
        });
        self.shown.set_tray(state, retry_available);
    }
    fn set_overlay(&self, state: &OverlayState) {
        self.shown.set_overlay(state);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_log_failing_under_the_session_lock_shows_one_notice_without_deadlock() {
    // T-054 Acceptance failure branch "from a thread that holds the session lock"
    // (analysis root cause (2), red test 2): the log opens healthy over
    // `voicen.log` -> /dev/full (the T-008 DiskFull probe), the latch attaches the
    // session, and the first failing write runs inside `Indicator::set_tray`,
    // under the session lock, from `hotkey_registration(false)`. The call returns
    // within BUDGET, exactly one Message{notice.logs_unwritable,
    // reason = logs_reason.disk_full} is shown, and a later dictation (its tray
    // change writes to the degraded log again) is delivered with no second notice.
    // Bite: the latch calling the session inline (the session mutex is taken twice
    // on one thread: this call never returns), a notice per failed write, no
    // notice for a failure after the attach.
    let probe = std::fs::OpenOptions::new()
        .append(true)
        .open("/dev/full")
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"x\n"));
    assert_eq!(
        probe.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::StorageFull),
        "precondition: /dev/full refuses writes with StorageFull"
    );
    let tmp = TempDir::new();
    let logs = tmp.path().join("logs");
    std::fs::create_dir_all(&logs).expect("logs dir");
    std::os::unix::fs::symlink("/dev/full", logs.join(diag_support::ACTIVE)).expect("symlink");
    // The clock's day is the day of the link target's modification time (see
    // diag_log.rs `a_full_disk_degrades_with_one_disk_full_callback`): no date roll
    // can move the link away.
    const DAY: u64 = 86_400;
    let file_day = std::fs::metadata(logs.join(diag_support::ACTIVE))
        .and_then(|m| m.modified())
        .expect("modification time of the linked /dev/full")
        .duration_since(UNIX_EPOCH)
        .expect("/dev/full modified after the epoch")
        .as_secs()
        / DAY
        * DAY;
    let notice = Arc::new(voicen_core::diag::LogsNotice::new());
    let log = Arc::new(voicen_core::diag::Log::open(
        logs.clone(),
        Arc::new(FakeClock::at(diag_support::at(file_day + 3_600, 0))),
        Arc::new(diag_support::Offset(0)),
        LogConfig::default(),
        notice.callback(),
    ));
    let shown = Arc::new(FakeIndicator::new());
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            indicator: Some(Arc::new(LogOnTray {
                shown: Arc::clone(&shown),
                log: Arc::clone(&log),
            })),
            ..Custom::default()
        },
    );
    notice.attach(Arc::clone(&rig.session) as Arc<dyn voicen_core::diag::LogsNoticeSink>);
    assert!(
        shown.calls().is_empty(),
        "premise: the log opened healthy, so the attach shows nothing: {:?}",
        shown.calls()
    );

    let session = Arc::clone(&rig.session);
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        session.hotkey_registration(false, now());
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(BUDGET).is_err() {
        // The helper holds the session lock forever: dropping the rig would wait
        // for it too.
        std::mem::forget(rig);
        panic!("hotkey_registration(false) did not return within {BUDGET:?}: the logs notice was delivered inline under the session lock");
    }
    assert!(
        eventually(|| logs_notices(&shown.overlays()) >= 1),
        "no logs notice within {BUDGET:?}: {:?}",
        shown.calls()
    );
    assert!(
        shown
            .overlays()
            .iter()
            .any(|o| is_logs_notice(o, "logs_reason.disk_full")),
        "{:?}",
        shown.overlays()
    );

    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    assert!(
        eventually(|| job_count(&rig.events()) >= 1),
        "the dictation did not end within {BUDGET:?}: {:?}",
        rig.events()
    );
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(logs_notices(&shown.overlays()), 1, "{:?}", shown.overlays());
}

// ---- T-007: the Notifier port (invariant I1) --------------------------------------------
//
// Pinned API (docs/tasks/T-007.md ## Tests): `platform::Notifier` with
// `fn notify(&self, id: MessageId, params: &[(&'static str, String)], retry: Option<PendingId>)`
// (core-traits.md `Notifier::notify(key, params, retry)`; this tree names the key type
// `MessageId` and the parameters as the controller and the overlay carry them),
// `platform::FakeNotifier` (`new()`, `calls() -> Vec<NotifyCall>`; `NotifyCall { id, params,
// retry }`, `Debug + Clone + PartialEq + Eq`) and `SessionDeps::notifier:
// Arc<dyn Notifier>`. The tests read a call through its three fields only.

/// What one `Notifier::notify` call carried.
type Offer = (
    i18n::MessageId,
    Vec<(&'static str, String)>,
    Option<PendingId>,
);

fn offers(rig: &Rig) -> Vec<Offer> {
    rig.notifier
        .calls()
        .into_iter()
        .map(|c| {
            // T-213: the port carries a `ToastAction`; the session's outbox offers `Retry`
            // only (Open comes from call notices), so every assertion below keeps its
            // meaning: the third field is the retry id, or None for no action.
            let retry = c.action.map(|a| match a {
                ToastAction::Retry(id) => id,
                other => panic!("the session offered a non-retry action: {other:?}"),
            });
            (c.id, c.params, retry)
        })
        .collect()
}

#[track_caller]
fn wait_offers(rig: &Rig, n: usize) {
    assert!(
        eventually(|| rig.notifier.calls().len() >= n),
        "{n} offer(s) not made within {BUDGET:?}: {:?}",
        offers(rig)
    );
}

/// An input that shows a message on the caller's own thread has offered it by the
/// time it returns: no waiting, so a drain left to a later lock section or to the
/// timer's expiry tick (the message's 3 s) cannot pass for it.
#[track_caller]
fn assert_offered_on_return(rig: &Rig, n: usize) {
    assert_eq!(
        rig.notifier.calls().len(),
        n,
        "the input returned without offering its message: {:?}",
        offers(rig)
    );
}

/// The one id in the store (a failed job keeps exactly one pending recording).
#[track_caller]
fn only_stored(rig: &Rig) -> PendingId {
    let ids = rig.store.stored_ids();
    assert_eq!(ids.len(), 1, "premise: one pending recording: {ids:?}");
    ids[0]
}

/// The offer a failed job makes: its message, with the pending id it left (or none).
fn failure_offer(reason: &FailureReason, retry: Option<PendingId>) -> Offer {
    (reason.message_id(), reason.message_params(), retry)
}

#[test]
fn failed_jobs_are_offered_once_each_with_the_pending_id_only_when_it_was_stored() {
    // T-007 Acceptance 2 (I1; Failure-reason rule: retry = Some(id) only for a retryable
    // JobEnd::Failed whose job left id in the pending slot). Three failing jobs and a
    // delivered one behind them: a 503 (stored: Some(id1)), a timeout (replaces it:
    // Some(id2), id2 != id1), a failure whose audio cannot be stored (the slot is empty:
    // None). Each message is offered exactly once, in order; the delivered job after
    // them is the FIFO barrier for "no later duplicate" and makes no offer. Bite: no
    // drain after job_finished (no offers), the drain on the worker only for the first
    // job, `retry` always None or always Some, the id taken from the previous job
    // (id1 on the second offer) or from the slot after the failed store (a stale id
    // on the third), two offers per message (one per publish).
    let rig = Rig::new(
        api_settings(),
        in_order(vec![
            Err(FailureReason::ServerError { status: 503 }),
            Err(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            Err(FailureReason::CannotReach {
                host: "api.example.com:8443".to_string(),
            }),
            Ok(TEXT.to_string()),
        ]),
    );
    let speech = fixtures::speech_3s();
    let t0 = past();

    rig.hold(&speech, t0, ms(3000));
    wait_offers(&rig, 1);
    let first = only_stored(&rig);
    rig.hold(&speech, t0 + ms(10_000), ms(3000));
    wait_offers(&rig, 2);
    let second = only_stored(&rig);
    assert_ne!(first, second, "premise: a newer failure takes a new id");
    rig.store.set_fail_put(true);
    rig.hold(&speech, t0 + ms(20_000), ms(3000));
    wait_offers(&rig, 3);
    rig.store.set_fail_put(false);
    rig.hold(&speech, t0 + ms(30_000), ms(3000));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the delivered job did not end: {:?}",
        rig.clipboard.texts()
    );

    assert_eq!(
        offers(&rig),
        vec![
            failure_offer(&FailureReason::ServerError { status: 503 }, Some(first)),
            failure_offer(
                &FailureReason::Timeout {
                    origin: TimeoutOrigin::Server
                },
                Some(second)
            ),
            failure_offer(
                &FailureReason::CannotReach {
                    host: "api.example.com:8443".to_string()
                },
                None
            ),
        ]
    );
}

#[test]
fn a_capture_failure_is_offered_once_without_a_retry_id_at_the_press_and_at_the_stop() {
    // T-007 Acceptance 2 (I1; `RecordingController::fail`, two lock sites:
    // hotkey_pressed and stop_recording; MicrophoneUnavailable is not retryable and has
    // no audio, so retry is None). A start error (access denied) and a stop error (busy)
    // give one offer each, with the closed `reason` id; a delivered hold behind them is
    // the barrier for "no duplicate". Bite: the drain missing at the press site or at
    // the stop site (one offer short), `retry` Some for a capture failure, the OS text
    // of the error in the params.
    let rig = Rig::new(api_settings(), always(TEXT));
    let speech = fixtures::speech_3s();
    // The failure steps run at `now()`, so their 3 s messages have not expired and the
    // timer's expiry tick cannot drain them; each offer must be there on return.
    let t1 = now();
    let t0 = past();

    rig.audio.set_start_error(Some(CaptureError::AccessDenied));
    rig.session.hotkey_pressed(t1);
    assert_offered_on_return(&rig, 1);
    rig.audio.set_start_error(None);

    rig.audio.set_stop_error(Some(CaptureError::DeviceBusy));
    rig.hold(&speech, t1 + ms(10_000), ms(3000));
    assert_offered_on_return(&rig, 2);
    rig.audio.set_stop_error(None);

    rig.hold(&speech, t0 + ms(20_000), ms(3000));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the delivered job did not end: {:?}",
        rig.clipboard.texts()
    );
    let reason = |r: &str| vec![("reason", r.to_string())];
    assert_eq!(
        offers(&rig),
        vec![
            (
                i18n::FAILURE_MICROPHONE_UNAVAILABLE,
                reason("mic_reason.access_denied"),
                None
            ),
            (
                i18n::FAILURE_MICROPHONE_UNAVAILABLE,
                reason("mic_reason.busy"),
                None
            ),
        ]
    );
}

#[test]
fn a_blocked_press_offers_the_choose_engine_notice_once() {
    // T-007 Acceptance 2 (I1; the `notice` caller, from hotkey_pressed under the lock):
    // engine = none blocks the press with notice.choose_engine; one offer, no params,
    // no retry; the release adds none. Bite: no drain at the blocked-press site, the
    // notice offered again by the release.
    let mut s = api_settings();
    s.engine = EngineKind::None;
    let rig = Rig::new(s, always(TEXT));
    let tp = now();
    rig.session.hotkey_pressed(tp);
    assert_offered_on_return(&rig, 1);
    rig.session.hotkey_released(tp + ms(50));
    assert_eq!(
        offers(&rig),
        vec![(i18n::NOTICE_CHOOSE_ENGINE, vec![], None)]
    );
}

#[test]
fn a_failed_hotkey_registration_offers_the_one_hotkey_notice_once_per_transition() {
    // T-007 Acceptance 3/2 (#274 Q4: one id, `notice.hotkey_unavailable`, for overlay and
    // toast; I1: one offer per show, and decision #131 shows once per transition
    // registered -> failed). failed, failed (silent), registered, failed: two offers,
    // no params, no retry. Bite: no drain in hotkey_registration (none), an offer per
    // call while failing (three), a second id (`failure.hotkey_unavailable`,
    // `notice.hotkey_failed_startup`) or a `{hotkey}` param on the toast.
    let rig = Rig::new(api_settings(), always(TEXT));
    let id = declared(HOTKEY_NOTICE);
    let t = now();
    rig.session.hotkey_registration(false, t);
    assert_offered_on_return(&rig, 1);
    rig.session.hotkey_registration(false, t + ms(10));
    rig.session.hotkey_registration(true, t + ms(20));
    rig.session.hotkey_registration(false, t + ms(30));
    assert_offered_on_return(&rig, 2);
    // Barrier: a later input has been served, so a wrong third offer would be there.
    rig.session.tray_menu_opened(t + ms(40));
    assert_eq!(offers(&rig), vec![(id, vec![], None), (id, vec![], None)]);
}

#[test]
fn notice_with_is_offered_once_with_its_params() {
    // T-007 Acceptance 2 (I1; `notice_with`, the path of notice.logs_unwritable and,
    // after T-210, error.open_logs_folder): one offer carrying the id and the params as
    // given, retry None. Bite: no drain in notice_with, params dropped, retry Some.
    let rig = Rig::new(api_settings(), always(TEXT));
    let id = declared(LOGS_NOTICE);
    let params = vec![("reason", "logs_reason.disk_full".to_string())];
    rig.session.notice_with(id, params.clone(), now());
    assert_offered_on_return(&rig, 1);
    assert_eq!(offers(&rig), vec![(id, params, None)]);
}

#[test]
fn the_max_length_stop_offers_its_notice_once() {
    // T-007 Acceptance 2 (I1; the max-length stop in `tick`, which shows
    // notice.max_length itself, not through a job): the tick at exactly MAX_LENGTH
    // gives one offer, no params, no retry; the job that follows is delivered (no more
    // offers). Bite: no drain in tick/run_timer, a second offer from the worker.
    let rig = Rig::new(api_settings(), always(TEXT));
    // At `now()`, so the notice's 3 s have not expired and the timer's expiry tick
    // cannot be what drains it: the tick that stops the recording offers it on return.
    let t0 = now();
    rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
    rig.session.hotkey_pressed(t0);
    rig.session.tick(t0 + MAX_LENGTH);
    assert_offered_on_return(&rig, 1);
    rig.wait_jobs(1);
    assert_eq!(offers(&rig), vec![(i18n::NOTICE_MAX_LENGTH, vec![], None)]);
}

#[test]
fn job_notices_are_offered_once_each_without_a_retry_id() {
    // T-007 Acceptance 2 (I1; job_finished's Notice and Delivered{notice} ends): a
    // silent recording ends as notice.no_speech, and a text whose start window is not in
    // front ends as notice.copied_paste_manually (FR-10); one offer each, no params,
    // retry None (neither leaves a pending recording). A delivered, pasted job after
    // them is the barrier and offers nothing. Bite: the drain only for Failed ends,
    // `retry` Some for a notice.
    let paster = Arc::new(
        FakePaster::new()
            .with_start_window(Some(window(W1)))
            .with_in_front(false),
    );
    let rig = Rig::with(
        api_settings(),
        always(TEXT),
        Custom {
            paster: Some(paster),
            ..Custom::default()
        },
    );
    let t0 = past();
    rig.hold(&fixtures::silence_3s(), t0, ms(3000));
    wait_offers(&rig, 1);
    rig.hold(&fixtures::speech_3s(), t0 + ms(10_000), ms(3000));
    wait_offers(&rig, 2);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    assert_eq!(
        offers(&rig),
        vec![
            (i18n::NOTICE_NO_SPEECH, vec![], None),
            (i18n::NOTICE_COPIED_PASTE_MANUALLY, vec![], None),
        ]
    );
}

#[test]
fn a_failure_that_ends_while_a_recording_is_live_is_offered_though_it_is_never_published() {
    // T-007 Acceptance 2 "also when a later press drops it from the overlay" (I1,
    // approach option C rejected: toasts derived from published overlay states).
    // A's job fails (503) on the worker while B records: the overlay keeps Recording
    // and the message is not published (T-053 pin above), yet the offer, with A's
    // pending id, is made at once, while B is still recording. Bite: the offer made from
    // the published overlay state, or in `publish` (deduplicated: nothing published,
    // nothing offered), or only at B's release.
    let [a, b, _] = three_recordings();
    let (a_entered_tx, a_entered) = mpsc::channel::<()>();
    let (go_a, go_a_rx) = mpsc::channel::<()>();
    let a_entered_tx = Mutex::new(a_entered_tx);
    let go_a_rx = Mutex::new(go_a_rx);
    let reply: Reply = Box::new(move |audio: &AudioBuffer| match audio.samples().len() {
        48_000 => {
            let _ = lock(&a_entered_tx).send(());
            let _ = lock(&go_a_rx).recv_timeout(BUDGET);
            Err(FailureReason::ServerError { status: 503 })
        }
        _ => Ok("B".to_string()),
    });
    let rig = Rig::new(api_settings(), reply);

    rig.hold(&a, past(), ms(3000));
    assert!(
        a_entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    let tb = now();
    rig.frames(&b, tb + FIRST_FRAME);
    rig.session.hotkey_pressed(tb);
    go_a.send(()).expect("A's engine is waiting");

    wait_offers(&rig, 1);
    let id = only_stored(&rig);
    assert_eq!(
        offers(&rig),
        vec![failure_offer(
            &FailureReason::ServerError { status: 503 },
            Some(id)
        )]
    );
    assert_eq!(
        rig.indicator.overlays().last(),
        Some(&OverlayState::Recording),
        "premise: A's message was not published while B records: {:?}",
        rig.indicator.overlays()
    );
    rig.session.hotkey_released(tb + ms(1000));
    rig.wait_jobs(2);
}

#[test]
fn a_failure_that_ends_while_the_next_stop_is_in_flight_is_offered_at_once() {
    // T-007 Acceptance 2 "a message shown while stopping" (I1; `publish` sends nothing
    // between a stop's release and its finish, so a drain inside publish would hold the
    // offer back). A's job fails (503) while B's capture is stopping (B's `stop` is
    // blocked): the offer is made before B's stop returns. Bite: the drain inside
    // `publish` (or after it, behind the `stopping` early return), the offer made only
    // at B's finish.
    let [a, b, _] = three_recordings();
    let (a_entered_tx, a_entered) = mpsc::channel::<()>();
    let (go_a, go_a_rx) = mpsc::channel::<()>();
    let a_entered_tx = Mutex::new(a_entered_tx);
    let go_a_rx = Mutex::new(go_a_rx);
    let reply: Reply = Box::new(move |audio: &AudioBuffer| match audio.samples().len() {
        48_000 => {
            let _ = lock(&a_entered_tx).send(());
            let _ = lock(&go_a_rx).recv_timeout(BUDGET);
            Err(FailureReason::ServerError { status: 503 })
        }
        _ => Ok("B".to_string()),
    });
    let (source, stop_entered, stop_go) = BlockingStopSource::new();
    let rig = Rig::with(
        api_settings(),
        reply,
        Custom {
            audio: Some(source.clone()),
            ..Custom::default()
        },
    );
    let t0 = past();
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&a, t0 + FIRST_FRAME)];
    rig.session.hotkey_pressed(t0);
    rig.session.hotkey_released(t0 + ms(3000));
    assert!(
        a_entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );

    let tb = t0 + ms(4000);
    *lock(&source.chunks) = vec![FrameChunk::from_buffer(&b, tb + FIRST_FRAME)];
    source.block_stop.store(true, Ordering::SeqCst);
    rig.session.hotkey_pressed(tb);
    let session = &rig.session;
    thread::scope(|s| {
        let releasing = s.spawn(move || session.hotkey_released(tb + ms(2000)));
        assert!(
            stop_entered.recv_timeout(BUDGET).is_ok(),
            "B's capture was never stopped"
        );
        go_a.send(()).expect("A's engine is waiting");
        let offered = eventually(|| !rig.notifier.calls().is_empty());
        // Let B's release finish whatever the verdict, so the scope ends.
        stop_go.send(()).expect("B's stop is waiting");
        assert!(
            offered,
            "A's failure was not offered while B's stop was in flight"
        );
        releasing.join().expect("B's release must not panic");
    });
    rig.wait_jobs(2);
    let id = rig
        .store
        .stored_ids()
        .first()
        .copied()
        .expect("A's audio is pending");
    assert_eq!(
        offers(&rig),
        vec![failure_offer(
            &FailureReason::ServerError { status: 503 },
            Some(id)
        )]
    );
}

/// A notifier that calls back into the session from inside `notify`, as a shell
/// notifier may (the session lock is not reentrant: under the lock this never returns).
#[derive(Default)]
struct ReenteringNotifier {
    session: OnceLock<Weak<DictationSession>>,
    calls: AtomicUsize,
}

impl Notifier for ReenteringNotifier {
    fn notify(
        &self,
        _id: i18n::MessageId,
        _params: &[(&'static str, String)],
        _action: Option<ToastAction>,
    ) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(session) = self.session.get().and_then(Weak::upgrade) {
            session.tray_menu_opened(now());
        }
    }
}

/// The inputs whose lock sections can reach `show`.
#[derive(Debug, Clone, Copy)]
enum Site {
    BlockedPress,
    CaptureFailedAtPress,
    HotkeyRegistration,
    NoticeWith,
    MaxLengthStop,
    FailedJobOnTheWorker,
}

#[test]
fn the_notifier_is_called_outside_the_session_lock_from_every_site() {
    // T-007 Acceptance 2 "outside the session lock" (I1; the Notifier doc rule: no
    // blocking, may call back). The notifier takes the session lock inside `notify`;
    // each input that can reach `show` runs on a helper thread bounded by BUDGET (and
    // the worker's job end is awaited the same way). A notify under the lock never
    // returns. Bite: the drain inside `publish` or on the lock guard's drop before the
    // lock is released, at any one of the six sites (the loop names the site).
    for site in [
        Site::BlockedPress,
        Site::CaptureFailedAtPress,
        Site::HotkeyRegistration,
        Site::NoticeWith,
        Site::MaxLengthStop,
        Site::FailedJobOnTheWorker,
    ] {
        let mut s = api_settings();
        if matches!(site, Site::BlockedPress) {
            s.engine = EngineKind::None;
        }
        let notifier = Arc::new(ReenteringNotifier::default());
        let rig = Rig::with(
            s,
            in_order(vec![Err(FailureReason::ServerError { status: 503 })]),
            Custom {
                notifier: Some(notifier.clone()),
                ..Custom::default()
            },
        );
        notifier
            .session
            .set(Arc::downgrade(&rig.session))
            .unwrap_or_else(|_| panic!("session set twice"));
        let t0 = past();
        rig.frames(&fixtures::speech_3s(), t0 + FIRST_FRAME);
        if matches!(site, Site::CaptureFailedAtPress) {
            rig.audio.set_start_error(Some(CaptureError::AccessDenied));
        }
        let notice_id = declared(LOGS_NOTICE);
        let session = Arc::clone(&rig.session);
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            match site {
                Site::BlockedPress | Site::CaptureFailedAtPress => session.hotkey_pressed(t0),
                Site::HotkeyRegistration => session.hotkey_registration(false, t0),
                Site::NoticeWith => session.notice_with(notice_id, vec![], t0),
                Site::MaxLengthStop => {
                    session.hotkey_pressed(t0);
                    session.tick(t0 + MAX_LENGTH);
                }
                Site::FailedJobOnTheWorker => {
                    session.hotkey_pressed(t0);
                    session.hotkey_released(t0 + ms(3000));
                }
            }
            let _ = done_tx.send(());
        });
        if done_rx.recv_timeout(BUDGET).is_err() {
            // The helper holds the session lock forever: dropping the rig would wait
            // for it too.
            std::mem::forget(rig);
            panic!("{site:?}: the input did not return within {BUDGET:?}: notify was called under the session lock");
        }
        if !eventually(|| notifier.calls.load(Ordering::SeqCst) >= 1) {
            std::mem::forget(rig);
            panic!("{site:?}: no offer within {BUDGET:?} (a notify under the lock on the worker never returns)");
        }
    }
}

// ---- T-007: DictationSession::retry (invariant I2) --------------------------------------
//
// Pinned API: `DictationSession::retry(&self, at: Instant, id: Option<PendingId>)`.
// `Some(id)` retries the pending recording only while `id` is still the one in the slot;
// `None` (the tray's Retry, which cannot read the slot) retries whatever is pending.
// A retry is a job on the FIFO worker, queued at the click, with the settings snapshot
// of the click; it skips the speech gate; the audio and the start window are the stored
// ones. The fake engine and the fake network are the rig's: a network that is off is
// `Err(FailureReason::NetworkUnavailable)` from the engine factory's engine, so no
// connect is made and the REFUSAL_* budgets of the transport tests have no use here.

fn network_off() -> FailureReason {
    FailureReason::NetworkUnavailable
}

/// A rig whose first job fails with the network off and whose later jobs follow `then`,
/// after that failure: its pending id.
fn failed_once(then: Vec<Result<String, FailureReason>>, custom: Custom) -> (Rig, PendingId) {
    let mut replies = vec![Err(network_off())];
    replies.extend(then);
    let rig = Rig::with(api_settings(), in_order(replies), custom);
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    wait_offers(&rig, 1);
    let id = only_stored(&rig);
    assert_eq!(
        offers(&rig),
        vec![failure_offer(&network_off(), Some(id))],
        "premise: the network failure is offered with its pending id"
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Error, true))),
        "premise: tray Error with Retry: {:?}",
        rig.indicator.trays()
    );
    (rig, id)
}

#[test]
fn retry_after_a_network_failure_uses_the_click_settings_and_delivers_to_the_stored_window() {
    // T-007 Acceptance failure branch (FR-11, Clarification 4, FR-10, FR-18): network off
    // -> notice with the retry id -> base URL and timeouts saved -> retry -> the engine
    // is built from, and the request carries, the new values; the text is pasted into
    // the STORED start window (W1, in front) though the foreground window is W2 now;
    // the pending recording is deleted; the tray drops Error and Retry. The audio is the
    // stored one. Bite: the press-time snapshot reused (old base URL / old limits),
    // Timeouts not derived from the click snapshot, the window captured again at the
    // click (IsInFront(W2), a second CaptureStartWindow), another audio, the pending
    // audio kept after a delivered retry, the retry offering a message.
    let (rig, id) = failed_once(vec![Ok(TEXT.to_string())], Custom::default());
    rig.paster.set_start_window(Some(window(W2)));
    rig.save(|s| {
        s.api.base_url = "https://api-new.example.com/v1".to_string();
        s.timeouts.api_transcription_s = 77;
        s.timeouts.connect_s = 9;
    });
    rig.session.retry(now(), Some(id));

    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the retry did not deliver: {:?}, offers {:?}",
        rig.clipboard.texts(),
        offers(&rig)
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Idle, false))),
        "tray after the delivered retry: {:?}",
        rig.indicator.trays()
    );
    let seen = rig.engine.settings();
    assert_eq!(seen.len(), 2, "one engine per job");
    assert_eq!(seen[0].api.base_url, "https://api.example.com/v1");
    assert_eq!(seen[1].api.base_url, "https://api-new.example.com/v1");
    let requests = rig.engine.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].timeouts.api_transcription,
        Duration::from_secs(30)
    );
    assert_eq!(
        requests[1].timeouts.api_transcription,
        Duration::from_secs(77)
    );
    assert_eq!(requests[1].timeouts.connect, Duration::from_secs(9));
    assert_eq!(
        rig.engine.transcribed(),
        vec![48_000, 48_000],
        "the retry transcribes the stored audio"
    );
    assert_eq!(
        rig.paster.calls(),
        pasted_into(W1),
        "one start window captured (the press), the stored one checked and pasted into"
    );
    assert_eq!(
        rig.store.stored_ids(),
        Vec::<PendingId>::new(),
        "a delivered retry deletes the pending recording"
    );
    assert!(rig.store.calls().contains(&StoreCall::Delete(id)));
    assert_eq!(offers(&rig).len(), 1, "a pasted retry offers nothing new");
}

#[test]
fn retry_without_an_id_retries_the_pending_recording() {
    // T-007 seam (the tray's Retry carries no id: it cannot read the slot, and the
    // worker checks): `retry(at, None)` after a failure delivers the pending recording
    // once and empties the slot. Bite: `None` treated as "nothing to retry".
    let (rig, _id) = failed_once(vec![Ok(TEXT.to_string())], Custom::default());
    rig.session.retry(now(), None);
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the retry did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert!(eventually(|| rig.store.stored_ids().is_empty()));
}

#[test]
fn retry_copies_only_when_the_stored_window_is_not_in_front_and_offers_the_notice() {
    // T-007 Acceptance failure branch (FR-10: pasted only if the start window is in
    // front again, else copied with "copied - paste manually"): the stored window is not
    // in front at the retry; the text reaches the clipboard, no Ctrl+V is sent, and
    // notice.copied_paste_manually is offered (retry None: nothing pending any more).
    // Bite: the retry always pasting, never checking the window, a notice not offered
    // for a retry's job end.
    let paster = Arc::new(
        FakePaster::new()
            .with_start_window(Some(window(W1)))
            .with_in_front(false),
    );
    let (rig, id) = failed_once(
        vec![Ok(TEXT.to_string())],
        Custom {
            paster: Some(paster),
            ..Custom::default()
        },
    );
    rig.session.retry(now(), Some(id));
    wait_offers(&rig, 2);
    assert_eq!(rig.clipboard.texts(), vec![TEXT.to_string()]);
    let calls = rig.paster.calls();
    assert!(calls.contains(&PasterCall::IsInFront(W1)), "{calls:?}");
    assert!(!calls.contains(&PasterCall::SendCtrlV), "{calls:?}");
    assert_eq!(
        offers(&rig)[1],
        (i18n::NOTICE_COPIED_PASTE_MANUALLY, vec![], None)
    );
    assert!(eventually(|| rig.store.stored_ids().is_empty()));
}

#[test]
fn a_failed_retry_shows_the_reason_again_keeps_the_same_id_and_audio_and_can_be_retried() {
    // T-007 Acceptance failure branch "a failed retry shows the reason again and keeps
    // the audio" (I2: Failed keeps the same id and audio, updates the reason; no new id
    // through keep_pending). The retry fails with a 503: the message is offered with
    // the SAME id, the slot still holds that id with the same 48000 samples, exactly one
    // put (the first failure's) and no delete happened, the tray is still Error + Retry;
    // a second retry with the same id then delivers. Bite: a new PendingId from
    // keep_pending (the offer carries id2, the old audio deleted), the audio deleted on
    // failure, the failure not offered (Notifier skipped for a retry), the slot emptied.
    let (rig, id) = failed_once(
        vec![
            Err(FailureReason::ServerError { status: 503 }),
            Ok(TEXT.to_string()),
        ],
        Custom::default(),
    );
    rig.session.retry(now(), Some(id));
    wait_offers(&rig, 2);
    assert_eq!(
        offers(&rig)[1],
        failure_offer(&FailureReason::ServerError { status: 503 }, Some(id)),
        "the reason is shown again with the same id"
    );
    assert_eq!(rig.store.stored_ids(), vec![id]);
    let calls = rig.store.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, StoreCall::Put(_)))
            .count(),
        1,
        "{calls:?}"
    );
    assert!(!calls.contains(&StoreCall::Delete(id)), "{calls:?}");
    assert_eq!(
        rig.store.get_pending(id).map(|a| a.samples().len()).ok(),
        Some(48_000)
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Error, true))),
        "tray after the failed retry: {:?}",
        rig.indicator.trays()
    );
    assert!(rig.clipboard.texts().is_empty());

    rig.session.retry(now(), Some(id));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the second retry did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert!(eventually(|| rig.store.stored_ids().is_empty()));
}

#[test]
fn a_retry_that_finds_no_speech_deletes_the_pending_recording() {
    // T-007 I2 (NoSpeech: delete it; data-model "Retry": NoSpeech is "the engine now
    // returns empty text"): notice.no_speech is offered (retry None), nothing reaches
    // the clipboard, the slot is empty. Bite: the pending audio kept after NoSpeech
    // (Retry stays on the tray), the release branch for a retry missing NoSpeech.
    let (rig, id) = failed_once(vec![Ok(String::new())], Custom::default());
    rig.session.retry(now(), Some(id));
    wait_offers(&rig, 2);
    assert_eq!(offers(&rig)[1], (i18n::NOTICE_NO_SPEECH, vec![], None));
    assert!(rig.clipboard.texts().is_empty());
    assert!(
        eventually(|| rig.store.stored_ids().is_empty()),
        "pending after a NoSpeech retry: {:?}",
        rig.store.stored_ids()
    );
    assert!(eventually(
        || rig.indicator.trays().last() == Some(&(TrayState::Idle, false))
    ));
}

/// A detector that finds speech in the first recording only: a speech gate run on the
/// retry (second decision) would end it as NoSpeech.
struct SpeechOnce(AtomicUsize);

impl SpeechDetector for SpeechOnce {
    fn name(&self) -> &'static str {
        "energy"
    }
    fn contains_speech(&self, _audio: &AudioBuffer) -> Result<bool, voicen_core::vad::VadError> {
        Ok(self.0.fetch_add(1, Ordering::SeqCst) == 0)
    }
}

#[test]
fn a_retry_does_not_run_the_speech_gate_again() {
    // T-007 I2 ("It skips the speech gate": the audio passed it at its first run;
    // data-model "Retry"). The gate says speech once and silence after: the retry
    // still delivers, and the gate was asked exactly once (by the first job). Bite: the
    // retry built into the same `process` with the gate (NoSpeech, nothing delivered,
    // gate asked twice).
    let detector = Arc::new(SpeechOnce(AtomicUsize::new(0)));
    struct Shared(Arc<SpeechOnce>);
    impl SpeechDetector for Shared {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn contains_speech(&self, audio: &AudioBuffer) -> Result<bool, voicen_core::vad::VadError> {
            self.0.contains_speech(audio)
        }
    }
    let gate = SpeechGate::new(
        Ok(Box::new(Shared(Arc::clone(&detector))) as Box<dyn SpeechDetector>),
        EnergyDetector::new(),
    );
    let (rig, id) = failed_once(
        vec![Ok(TEXT.to_string())],
        Custom {
            gate: Some(gate),
            ..Custom::default()
        },
    );
    rig.session.retry(now(), Some(id));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the retry did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert_eq!(
        detector.0.load(Ordering::SeqCst),
        1,
        "the gate ran on the retry"
    );
}

/// Clicks Retry with `id`, then runs one normal hold behind it (the FIFO makes the
/// worker serve the click first), and checks that the click changed nothing: no engine
/// ran for it, no message was shown or offered, no Error on the tray, nothing
/// delivered, and the overlay is not left on Processing. The rig's last reply is a
/// text.
#[track_caller]
fn assert_retry_is_a_no_op(rig: &Rig, id: Option<PendingId>, barrier_at: Instant) {
    // A failure left tray Error on; the product clears it by opening the tray menu (the
    // user opens it to click Retry). Clear it first, so that any Error after the click
    // is the click's: the barrier hold itself derives Recording, then Idle (a delivery
    // clears Error), never Error, once it is off.
    rig.session.tray_menu_opened(now());
    let factory_before = rig.engine.factory_calls();
    let offers_before = offers(rig);
    let texts_before = rig.clipboard.texts();
    let overlays_before = rig.indicator.overlays().len();
    let trays_before = rig.indicator.trays().len();

    rig.session.retry(now(), id);
    rig.hold(&fixtures::speech_3s(), barrier_at, ms(3000));
    let want_texts: Vec<String> = texts_before
        .iter()
        .cloned()
        .chain([TEXT.to_string()])
        .collect();
    assert!(
        eventually(|| rig.clipboard.texts() == want_texts),
        "the barrier job did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert!(
        eventually(|| rig.indicator.overlays().last() == Some(&OverlayState::Hidden)),
        "the overlay is stuck: {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        rig.engine.factory_calls(),
        factory_before + 1,
        "an engine ran for the no-op retry"
    );
    assert_eq!(
        offers(rig),
        offers_before,
        "the no-op retry offered a message"
    );
    let shown = &rig.indicator.overlays()[overlays_before..];
    assert!(
        !shown
            .iter()
            .any(|o| matches!(o, OverlayState::Message { .. })),
        "the no-op retry showed a message: {shown:?}"
    );
    let all_trays = rig.indicator.trays();
    let trays = &all_trays[trays_before..];
    assert!(
        !trays.iter().any(|(s, _)| *s == TrayState::Error),
        "the no-op retry set tray Error: {trays:?}"
    );
}

#[test]
fn a_retry_with_a_stale_id_runs_no_engine_and_changes_nothing() {
    // T-007 Acceptance "an absent or stale id is a no-op" (data-model "Retry: if no
    // pending recording exists or the id is stale, nothing happens"; I2: the queued
    // entry is cleared with no message, no offer and no tray change). Stale twice over:
    // an id replaced by a newer failure (id1 while id2 is pending: id2's audio stays),
    // and an id already retried and delivered. Bite: the id not compared (the retry runs
    // the pending recording, a second engine run and a second text), a no-op that leaves
    // the overlay on Processing (the queued entry kept), a message or an offer for the
    // no-op, a retry of id1 that deletes id2's audio.
    let rig = Rig::new(
        api_settings(),
        in_order(vec![
            Err(FailureReason::ServerError { status: 503 }),
            Err(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            Ok(TEXT.to_string()),
        ]),
    );
    let speech = fixtures::speech_3s();
    let t0 = past();
    rig.hold(&speech, t0, ms(3000));
    wait_offers(&rig, 1);
    let id1 = only_stored(&rig);
    rig.hold(&speech, t0 + ms(10_000), ms(3000));
    wait_offers(&rig, 2);
    let id2 = only_stored(&rig);
    assert_ne!(id1, id2, "premise: a newer failure takes a new id");

    assert_retry_is_a_no_op(&rig, Some(id1), t0 + ms(20_000));
    assert_eq!(
        rig.store.stored_ids(),
        vec![id2],
        "the stale retry touched the pending recording"
    );

    // id2 is retried and delivered (the rig's last reply is a text); then it is stale.
    rig.session.retry(now(), Some(id2));
    assert!(
        eventually(|| rig.clipboard.texts().len() == 2),
        "the retry of the current id did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert!(eventually(|| rig.store.stored_ids().is_empty()));
    assert_retry_is_a_no_op(&rig, Some(id2), t0 + ms(30_000));
}

#[test]
fn a_retry_with_nothing_pending_runs_no_engine_and_changes_nothing() {
    // T-007 Acceptance "an absent id is a no-op": a Retry click with no pending
    // recording (the tray's `None`, or a toast from before a restart) runs nothing.
    // Same checks as the stale id. Bite: `None` with an empty slot starting a job (an
    // engine run on empty audio), the queued entry left (overlay stuck on Processing).
    let rig = Rig::new(api_settings(), always(TEXT));
    assert_retry_is_a_no_op(&rig, None, past());
}

/// The catalog id string of a message id (the id's field is private to the crate).
fn id_str(id: i18n::MessageId) -> String {
    serde_json::to_value(id)
        .expect("a message id serializes")
        .as_str()
        .expect("as a string")
        .to_string()
}

const RETRY_UNAVAILABLE: &str = "notice.retry_unavailable";

/// What an unreadable retry leaves: one `notice.retry_unavailable` on the overlay for 3 s
/// from the worker's instant, exactly one offer of it with no retry id (after the
/// failure's own), no engine run, the slot empty (tray without Retry) and no tray Error,
/// the one typed warning. `click` is an instant taken before the retry, and the barrier
/// job behind it proves no later offer or message followed.
fn assert_unreadable_retry_shows_the_notice(rig: &Rig, id: PendingId, factory_before: usize) {
    // A failure left tray Error on; opening the tray menu (to click Retry) clears it, so
    // an Error after the click is the click's.
    rig.session.tray_menu_opened(now());
    let offers_before = offers(rig);
    assert_eq!(offers_before.len(), 1, "premise: the failure's offer only");
    let trays_before = rig.indicator.trays().len();
    let overlays_before = rig.indicator.overlays().len();
    let click = now();
    rig.session.retry(click, Some(id));

    wait_offers(rig, 2);
    let seen = now();
    let all = offers(rig);
    let (nid, params, retry) = &all[1];
    assert_eq!(id_str(*nid), RETRY_UNAVAILABLE, "the second offer: {all:?}");
    assert!(params.is_empty(), "no parameters: {params:?}");
    assert_eq!(*retry, None, "the notice offers no retry id");

    assert!(
        eventually(|| rig.indicator.overlays().iter().any(
            |o| matches!(o, OverlayState::Message { id, .. } if id_str(*id) == RETRY_UNAVAILABLE)
        )),
        "no notice.retry_unavailable on the overlay: {:?}",
        rig.indicator.overlays()
    );
    let shown: Vec<_> = rig
        .indicator
        .overlays()
        .into_iter()
        .skip(overlays_before)
        .filter_map(|o| match o {
            OverlayState::Message { id, params, until } => Some((id_str(id), params, until)),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown.len(),
        1,
        "exactly one message on the overlay after the click: {shown:?}"
    );
    let (mid, mparams, until) = &shown[0];
    assert_eq!(mid, RETRY_UNAVAILABLE);
    assert!(mparams.is_empty(), "{mparams:?}");
    assert!(
        *until >= click + MESSAGE_DURATION && *until <= seen + MESSAGE_DURATION,
        "the notice is not shown for 3 s from the worker's instant: {:?} after the click, {:?} after the offer",
        until.saturating_duration_since(click),
        until.saturating_duration_since(seen)
    );

    // The FIFO barrier: a delivered job behind the retry. The retry ran no engine.
    rig.hold(&fixtures::speech_3s(), past() + ms(20_000), ms(3000));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the barrier job did not deliver: {:?}",
        rig.clipboard.texts()
    );
    assert_eq!(
        rig.engine.factory_calls(),
        factory_before + 1,
        "an engine ran for the unreadable retry"
    );
    assert_eq!(
        offers(rig).len(),
        2,
        "more than one offer for the unreadable retry: {:?}",
        offers(rig)
    );
    let all_trays = rig.indicator.trays();
    let trays = &all_trays[trays_before..];
    assert!(
        !trays.iter().any(|(s, _)| *s == TrayState::Error),
        "the unreadable retry set tray Error: {trays:?}"
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Idle, false))),
        "the slot is not empty after the unreadable retry (Retry still on the tray): {:?}",
        rig.indicator.trays()
    );
    // The retry's queued entry ended (`retry_dropped`): once the notice's 3 s are over
    // the overlay is Hidden, not Processing for a job that never ends.
    assert!(
        eventually(|| rig.indicator.overlays().last() == Some(&OverlayState::Hidden)),
        "the overlay does not return to Hidden after the notice (the retry stays queued): {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        warnings(&rig.events()),
        vec![WarningCode::PendingAudioUnreadable],
        "exactly one typed warning for the unreadable pending audio"
    );
}

#[test]
fn a_retry_whose_audio_cannot_be_read_back_empties_the_slot_and_warns() {
    // T-007 review 1 #1 (P-004/P-005, P-009), rewritten for decision #280 (OQ-86,
    // T-210 I9): the store holds the pending id but `get_pending` fails. The retry runs
    // no engine and shows ONE `notice.retry_unavailable` (overlay 3 s, one Notifier
    // offer with retry None, offered after the failure's own), sets no tray Error and
    // leaves the tray as after any dropped retry; the slot is emptied (tray without
    // Retry), the audio delete is attempted, and one `Warning{pending_audio_unreadable}`
    // is emitted, after the failed read. Bite: the read error swallowed without a
    // warning, the slot kept, the audio left behind, an engine run on missing audio, no
    // notice (the pre-#280 silence), the notice twice, an offer with a retry id, the
    // notice through `retry_finished(JobEnd::Notice)` (tray Error handling), the notice
    // for a stale id or nothing pending (those two tests stay silent).
    let (rig, id) = failed_once(vec![Ok(TEXT.to_string())], Custom::default());
    rig.store.set_fail_get(true);
    let factory_before = rig.engine.factory_calls();
    assert_unreadable_retry_shows_the_notice(&rig, id, factory_before);

    let calls = rig.store.calls();
    let get_at = calls.iter().position(|c| *c == StoreCall::Get(id));
    let delete_at = calls.iter().position(|c| *c == StoreCall::Delete(id));
    assert!(
        get_at.is_some() && delete_at.is_some() && get_at < delete_at,
        "the read is tried, then the audio deleted: {calls:?}"
    );
    assert_eq!(
        rig.store.stored_ids(),
        Vec::<PendingId>::new(),
        "the unreadable audio is left in the store"
    );
}

/// A rig over the real `FsTempAudioStore` in `dir`, whose first job fails with the
/// network off and whose later jobs follow `then`: the pending id the failure left and
/// the file it wrote.
fn failed_once_on_disk(
    dir: &std::path::Path,
    then: Vec<Result<String, FailureReason>>,
) -> (Rig, PendingId, std::path::PathBuf) {
    let calls_root = dir.join("calls");
    let store = Arc::new(voicen_core::pending::FsTempAudioStore::new(
        dir.join("audio"),
        Arc::new(move || Some(vec![calls_root.clone()])),
    ));
    let mut replies = vec![Err(network_off())];
    replies.extend(then);
    let rig = Rig::with(
        api_settings(),
        in_order(replies),
        Custom {
            fs_store: Some(store),
            ..Custom::default()
        },
    );
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    wait_offers(&rig, 1);
    let first = offers(&rig);
    let id = first[0].2.expect("premise: the failure left a pending id");
    // The store's own name pattern `pending-<id>.wav`, found by listing (the id's
    // number is crate-private): exactly one file.
    let files: Vec<std::path::PathBuf> = std::fs::read_dir(dir.join("audio"))
        .expect("the store's folder exists after the failure")
        .map(|e| e.expect("entry").path())
        .collect();
    assert_eq!(
        files.len(),
        1,
        "premise: one pending file on disk: {files:?}"
    );
    let file = files[0].clone();
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    assert!(
        name.starts_with("pending-") && name.ends_with(".wav"),
        "premise: the pending audio is pending-<id>.wav: {name}"
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Error, true))),
        "premise: tray Error with Retry: {:?}",
        rig.indicator.trays()
    );
    (rig, id, file)
}

#[test]
fn a_retry_over_the_real_file_store_delivers_the_stored_audio_and_removes_the_file() {
    // T-007 review 3 #3 (characterization of the real store behind the session): a
    // stored `pending-<id>.wav` read back by the retry is transcribed (the text
    // delivered), and the file is gone afterwards. Bite: a retry that reads nothing
    // from disk, a file left behind after delivery, an id mapped to another file name.
    let tmp = TempDir::new();
    let (rig, id, file) = failed_once_on_disk(tmp.path(), vec![Ok(TEXT.to_string())]);
    rig.session.retry(now(), Some(id));
    assert!(
        eventually(|| rig.clipboard.texts() == vec![TEXT.to_string()]),
        "the retry did not deliver: {:?}, offers {:?}",
        rig.clipboard.texts(),
        offers(&rig)
    );
    assert!(
        eventually(|| !file.exists()),
        "the delivered recording's file is left: {}",
        file.display()
    );
    assert!(
        eventually(|| rig.indicator.trays().last() == Some(&(TrayState::Idle, false))),
        "tray after the delivered retry: {:?}",
        rig.indicator.trays()
    );
}

#[test]
fn a_retry_over_a_corrupt_stored_file_warns_shows_the_notice_and_removes_the_file() {
    // T-007 review 3 #3 + decision #280: the stored file is not a readable recording
    // (the real store's `get_pending` fails). One typed warning, one
    // `notice.retry_unavailable` (overlay 3 s, one offer with retry None), the slot
    // empty, no engine run on it, and the corrupt file removed. Bite: the file left on
    // disk (its audio kept after the slot is emptied), the read error treated as
    // nothing pending (no notice, no warning), a retry that runs the engine on an
    // empty buffer.
    let tmp = TempDir::new();
    let (rig, id, file) = failed_once_on_disk(tmp.path(), vec![Ok(TEXT.to_string())]);
    std::fs::write(&file, b"this is not a wav file").expect("corrupt the stored file");
    let factory_before = rig.engine.factory_calls();
    assert_unreadable_retry_shows_the_notice(&rig, id, factory_before);
    assert!(
        !file.exists(),
        "the corrupt file is left on disk: {}",
        file.display()
    );
}

#[test]
fn a_retry_is_ordered_after_the_jobs_queued_before_the_click_and_keeps_the_click_settings() {
    // T-007 Acceptance / I2 (spec 001 Clarification 3, FR-029: a retry enters the order
    // at the click; Clarification 4: the settings current at the click). A fails (503,
    // pending). B is in the engine (blocked). The user saves a new base URL X, clicks
    // Retry (queued behind B), saves Y, and records C (its press takes Y). Delivery
    // order is B, A (retry), C, on the one worker; the retry's engine got X (the
    // snapshot of the click on the input thread: not the press-time original, not Y,
    // which is current when the worker gets to it). Bite: a retry on its own thread (A
    // delivered while B is blocked: order A, B, C), the retry queued after C, the
    // snapshot read on the worker (Y) or kept from the press (original), a retry that
    // takes the next sequence number at the worker instead of at the click.
    let [a, b, c] = three_recordings();
    let g = gated(32_000, &[(32_000, "B"), (24_000, "C")]);
    let a_runs = AtomicUsize::new(0);
    let other = g.reply;
    let reply: Reply = Box::new(move |audio: &AudioBuffer| {
        if audio.samples().len() == 48_000 {
            if a_runs.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(FailureReason::ServerError { status: 503 })
            } else {
                Ok("A".to_string())
            }
        } else {
            other(audio)
        }
    });
    let rig = Rig::new(api_settings(), reply);
    let t0 = past();

    rig.hold(&a, t0, ms(3000));
    wait_offers(&rig, 1);
    let id = only_stored(&rig);
    rig.hold(&b, t0 + ms(10_000), ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "B's job never reached the engine"
    );
    rig.save(|s| s.api.base_url = "https://x.example.com/v1".to_string());
    rig.session.retry(now(), Some(id));
    rig.save(|s| s.api.base_url = "https://y.example.com/v1".to_string());
    rig.hold(&c, t0 + ms(20_000), ms(3000));
    g.go.send(()).expect("B's engine is waiting");

    let want: Vec<String> = ["B", "A", "C"].iter().map(|t| t.to_string()).collect();
    assert!(
        eventually(|| rig.clipboard.texts() == want),
        "delivery order: {:?}",
        rig.clipboard.texts()
    );
    let seen = rig.engine.settings();
    assert_eq!(seen.len(), 4, "A, B, the retry, C");
    assert_eq!(
        seen[2].api.base_url, "https://x.example.com/v1",
        "the retry"
    );
    assert_eq!(seen[3].api.base_url, "https://y.example.com/v1", "C");
}

// ---- shutdown --------------------------------------------------------------------------

#[test]
fn drop_finishes_the_job_in_flight_drops_the_queued_one_and_joins_threads() {
    // Row 18 (analysis Q3; core-traits "shutdown: drop in-flight results"): drop
    // with A in its job and B queued returns once A is done (A delivered), B's
    // engine is never called, and every port the session held is released (its
    // threads are gone: a thread still running would hold the pipeline). The
    // drop runs on a helper thread, bounded by BUDGET. Bite: a detached worker
    // (drop returns before A, ports still held), a hang, queued jobs run after
    // drop (mpsc still hands out B after the sender is dropped).
    let [a, b, _] = three_recordings();
    let g = gated(48_000, &[(48_000, "A"), (32_000, "B")]);
    let rig = Rig::new(api_settings(), g.reply);
    let t0 = past();
    rig.hold(&a, t0, ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    rig.hold(&b, t0 + ms(4000), ms(2000));

    let Rig {
        session,
        audio,
        indicator,
        requests,
        clipboard,
        paster,
        store,
        observer,
        settings,
        engine,
        cancel: _,
        notifier: _,
    } = rig;
    // The dropper reports what the clipboard held at the moment drop returned.
    let (dropped_tx, dropped_rx) = mpsc::channel();
    let clipboard_seen = Arc::clone(&clipboard);
    let dropper = thread::spawn(move || {
        drop(session);
        let _ = dropped_tx.send(clipboard_seen.texts());
    });
    // Let the drop begin before A's job can end; A is still blocked, so a drop
    // that waits for its threads cannot have returned yet.
    thread::sleep(ms(300));
    let early = dropped_rx.try_recv().is_ok();
    let _ = g.go.send(());
    let at_return = if early {
        None
    } else {
        dropped_rx.recv_timeout(BUDGET).ok()
    };
    dropper.join().expect("drop must not panic");
    assert!(
        !early,
        "drop returned while A was still in its job (threads not joined)"
    );
    assert_eq!(
        at_return,
        Some(vec!["A".to_string()]),
        "drop did not return within {BUDGET:?}, or returned before A was delivered"
    );

    assert_eq!(clipboard.texts(), vec!["A".to_string()]);
    assert_eq!(engine.transcribed(), vec![48_000], "B's engine was called");
    let held = [
        ("audio", Arc::strong_count(&audio)),
        ("indicator", Arc::strong_count(&indicator)),
        ("requests", Arc::strong_count(&requests)),
        ("clipboard", Arc::strong_count(&clipboard)),
        ("paster", Arc::strong_count(&paster)),
        ("store", Arc::strong_count(&store)),
        ("observer", Arc::strong_count(&observer)),
        ("settings", Arc::strong_count(&settings)),
        ("engine factory", Arc::strong_count(&engine)),
    ];
    let still: Vec<_> = held.iter().filter(|(_, n)| *n != 1).collect();
    assert!(still.is_empty(), "still held after drop: {still:?}");
}

#[test]
fn session_is_send_and_sync() {
    // Compile-time guard: shell threads (hotkey, tray, timer) share one session.
    fn shared<T: Send + Sync>() {}
    shared::<DictationSession>();
    shared::<SessionDeps>();
}

// ---- RealtimeSource (test_support) -------------------------------------------------------

/// A sink that keeps every frame and counts frames that arrive after `stopped`.
#[derive(Default)]
struct CollectingSink {
    /// `(interleaved sample count, rate, channels, at)` per call.
    calls: Mutex<Vec<(usize, u32, u16, Instant)>>,
    samples: Mutex<Vec<f32>>,
    stopped: AtomicBool,
    after_stop: AtomicUsize,
}

impl CollectingSink {
    fn calls(&self) -> Vec<(usize, u32, u16, Instant)> {
        lock(&self.calls).clone()
    }
    fn seconds(&self) -> f64 {
        self.calls()
            .iter()
            .map(|(n, rate, channels, _)| *n as f64 / f64::from(*channels) / f64::from(*rate))
            .sum()
    }
}

/// The id of the one device `source` lists (T-012: `start` opens by id).
fn realtime_device(source: &RealtimeSource) -> DeviceId {
    source
        .devices()
        .expect("devices")
        .into_iter()
        .next()
        .expect("one device")
        .id
}

impl FrameSink for CollectingSink {
    fn frames(&self, interleaved: &[f32], rate: u32, channels: u16, at: Instant) {
        if self.stopped.load(Ordering::SeqCst) {
            self.after_stop.fetch_add(1, Ordering::SeqCst);
        }
        lock(&self.calls).push((interleaved.len(), rate, channels, at));
        lock(&self.samples).extend_from_slice(interleaved);
    }
    fn device_lost(&self, _at: Instant) {}
}

#[test]
fn realtime_source_paces_frames_by_real_time_and_pads_with_silence() {
    // Row 19 (analysis Q5): a 250 ms clip held until about 1 s of audio has
    // arrived yields the clip first and then silence, never ahead of real time,
    // stamped with instants inside the capture. Bite: not paced (the whole clip,
    // or endless silence, at once: more audio than the capture's time), stopping
    // when the data runs out (only 250 ms: no 1 s within BUDGET), instants not
    // stamped at push time. No wall-clock ceiling (T-080 I2, review 1 #4): the
    // hold ends on the audio, not on a sleep, and the capture's measured time is
    // checked only from below (chunk k is pushed no earlier than k x 10 ms after
    // the start, so the capture lasted at least the audio less one chunk).
    let clip = fixtures::speech_250ms();
    let source = RealtimeSource::from_buffer(&clip);
    let sink = Arc::new(CollectingSink::default());
    let started = now();
    let handle = source
        .start(&realtime_device(&source), sink.clone())
        .expect("start");
    assert!(
        eventually(|| sink.seconds() >= 1.0),
        "no 1 s of audio within {BUDGET:?}: {:.3} s",
        sink.seconds()
    );
    handle.stop().expect("stop");
    let stopped = now();
    let got = sink.seconds();
    at_least(
        between(started, stopped),
        Duration::from_secs_f64(got).saturating_sub(ms(20)),
    );
    let calls = sink.calls();
    assert!(
        calls
            .iter()
            .all(|(_, rate, channels, _)| (*rate, *channels) == (16_000, 1)),
        "format: {:?}",
        calls.first()
    );
    assert!(
        calls.windows(2).all(|w| w[0].3 <= w[1].3)
            && calls.iter().all(|c| c.3 >= started && c.3 <= stopped),
        "instants not stamped at push time"
    );
    let samples = lock(&sink.samples).clone();
    let n = clip.samples().len();
    let head = AudioBuffer::from_frames(&samples[..n], 16_000, 1).expect("valid frames");
    assert!(
        head.samples()
            .iter()
            .zip(clip.samples())
            .all(|(a, b)| (i32::from(*a) - i32::from(*b)).abs() <= 1),
        "the clip is not the first {n} samples"
    );
    assert!(
        samples[n..].iter().all(|v| v.abs() < 1e-6),
        "not silence after the clip"
    );
}

#[test]
fn realtime_source_pushes_nothing_after_stop_or_drop() {
    // Row 19: once `stop` returns, or the handle is dropped, no frame reaches the
    // sink. The premise (something was pushed before the stop) is awaited, not
    // timed: a host that schedules the push thread late only delays the test
    // (T-110, no wall-clock ceiling). Bite: a push thread that is not joined, a
    // drop that does not stop.
    let source = RealtimeSource::from_buffer(&fixtures::speech_3s());
    for how in ["stop", "drop"] {
        let sink = Arc::new(CollectingSink::default());
        let handle = source
            .start(&realtime_device(&source), sink.clone())
            .expect("start");
        assert!(
            eventually(|| !sink.calls().is_empty()),
            "{how}: nothing pushed within {BUDGET:?}"
        );
        if how == "stop" {
            handle.stop().expect("stop");
        } else {
            drop(handle);
        }
        sink.stopped.store(true, Ordering::SeqCst);
        let count = sink.calls().len();
        thread::sleep(ms(150));
        assert_eq!(
            sink.after_stop.load(Ordering::SeqCst),
            0,
            "{how}: frames after the capture ended"
        );
        assert_eq!(sink.calls().len(), count, "{how}");
    }
}

/// A PCM 16-bit little-endian WAV, header written out here (independent of
/// `wav::encode`).
fn pcm16_wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).expect("small");
    let block_align = channels * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[test]
fn read_wav_inverts_wav_encode_and_reads_stereo_at_any_rate() {
    // Row 19: wav::encode(speech_3s) reads back as 16 kHz mono with the same
    // samples (within 1 LSB after AudioBuffer::from_frames); a 44.1 kHz stereo
    // file keeps its rate, channel count and interleaving. Bite: a reader that
    // assumes 16 kHz mono, swaps channels, reads big-endian, or scales wrongly.
    let speech = fixtures::speech_3s();
    let encoded = wav::encode(&speech);
    assert_eq!(
        pcm16_wav(16_000, 1, speech.samples()),
        encoded,
        "premise: the hand-written header is wav::encode's"
    );
    let frames = read_wav(&encoded).expect("wav::encode output reads");
    assert_eq!((frames.rate, frames.channels), (16_000, 1));
    assert_eq!(frames.samples.len(), speech.samples().len());
    let back = AudioBuffer::from_frames(&frames.samples, 16_000, 1).expect("valid frames");
    assert!(
        back.samples()
            .iter()
            .zip(speech.samples())
            .all(|(a, b)| (i32::from(*a) - i32::from(*b)).abs() <= 1),
        "samples changed in the round trip"
    );
    assert!(RealtimeSource::from_wav(&encoded).is_ok());

    let stereo: [i16; 8] = [1000, -1000, 2000, -2000, 32767, -32768, 0, 7];
    let frames = read_wav(&pcm16_wav(44_100, 2, &stereo)).expect("stereo reads");
    assert_eq!((frames.rate, frames.channels), (44_100, 2));
    assert_eq!(frames.samples.len(), stereo.len());
    for (i, (got, want)) in frames.samples.iter().zip(stereo).enumerate() {
        assert!(
            (f64::from(*got) * 32767.0 - f64::from(want)).abs() <= 1.5,
            "sample {i}: {got}, expected about {want}/32768"
        );
    }
}

#[test]
fn read_wav_rejects_what_is_not_pcm16() {
    // Row 19: not RIFF, cut short, float or 8-bit samples, or zero channels is an
    // error, never a panic and never garbage audio. Bite: indexing past the end,
    // a division by a zero channel count, float bytes read as PCM16.
    let good = pcm16_wav(16_000, 1, &[1, 2, 3, 4]);
    let with = |offset: usize, bytes: &[u8]| {
        let mut w = good.clone();
        w[offset..offset + bytes.len()].copy_from_slice(bytes);
        w
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        (
            "not RIFF",
            b"not a wav file, only some bytes here......".to_vec(),
        ),
        ("cut in the header", good[..30].to_vec()),
        ("float format", with(20, &3u16.to_le_bytes())),
        ("8-bit samples", with(34, &8u16.to_le_bytes())),
        ("zero channels", with(22, &0u16.to_le_bytes())),
    ];
    for (label, bytes) in cases {
        // A panic fails the test too.
        let got = read_wav(&bytes);
        assert!(got.is_err(), "{label}: accepted as {got:?}");
    }
    assert!(RealtimeSource::from_wav(b"junk").is_err());
}

// ---- T-211: a dead dictation worker is visible -----------------------------------------
//
// Decisions #274 Q1/Q2, docs/tasks/T-211.md. A `panic!` inside the engine reply runs in
// `Pipeline::run_job` on `dictation-worker` (tests unwind; the panic message goes to
// stderr, the test thread is not affected). Pinned (the names the analysis gives, matched
// here by catalog id / `Debug` form so this binary compiles before they exist and the
// tests fail on the behaviour): the catalog id `failure.internal`, `WarningCode::
// DictationWorkerStopped`. After the worker ended without a shutdown: one
// `failure.internal` offer + overlay message for the death, tray Error that nothing
// clears, a warning event, and every input that needs the worker (a press, a stop that
// keeps audio, a Retry) ends in one `failure.internal` and does nothing else.

const INTERNAL: &str = "failure.internal";

/// The offer the worker's death and each blocked input make.
fn internal_offer() -> Offer {
    (declared(INTERNAL), Vec::new(), None)
}

fn panicking() -> Reply {
    Box::new(|_| panic!("planted engine panic (T-211)"))
}

/// The overlay states as labels: a message by its catalog id, the rest by name.
fn overlay_trace(overlays: &[OverlayState]) -> Vec<String> {
    overlays
        .iter()
        .map(|o| match o {
            OverlayState::Message { id, .. } => format!("message:{}", catalog_id(*id)),
            other => format!("{other:?}"),
        })
        .collect()
}

fn worker_stopped_warnings(events: &[DictationEvent]) -> usize {
    warnings(events)
        .iter()
        .filter(|w| format!("{w:?}") == "DictationWorkerStopped")
        .count()
}

/// Waits for the death to show: the offer made and the warning emitted, then lets a
/// second (wrong) one show up.
#[track_caller]
fn wait_dead(rig: &Rig) {
    wait_offers(rig, 1);
    assert!(
        eventually(|| worker_stopped_warnings(&rig.events()) >= 1),
        "no dictation_worker_stopped warning: {:?}",
        rig.events()
    );
    thread::sleep(NOTICE_SETTLE);
}

/// The overlay has left every state but Hidden (the message's 3 s passed).
#[track_caller]
fn wait_overlay_hidden(rig: &Rig) {
    assert!(
        eventually(|| rig.indicator.overlays().last() == Some(&OverlayState::Hidden)),
        "the overlay never left Processing / the message: {:?}",
        rig.indicator.overlays()
    );
}

/// A reply that signals `entered` when it gets the audio of `slow_len` samples, waits
/// for `go` (bounded), then panics; any other audio gets `TEXT`.
fn gated_panic(slow_len: usize) -> (Reply, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered_tx, entered) = mpsc::channel::<()>();
    let (go, go_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    let reply: Reply = Box::new(move |audio: &AudioBuffer| {
        if audio.samples().len() == slow_len {
            let _ = lock(&entered_tx).send(());
            let _ = lock(&go_rx).recv_timeout(BUDGET);
            panic!("planted engine panic (T-211)");
        }
        Ok(TEXT.to_string())
    });
    (reply, entered, go)
}

#[test]
fn a_panic_in_run_job_offers_failure_internal_once_with_tray_error_and_one_warning() {
    // T-211 Acceptance 1. One hold; the engine panics on the worker. Exactly one
    // `failure.internal` offer (no retry id), the overlay Recording -> Processing ->
    // the message -> Hidden (never left on Processing), the tray ends in Error with no
    // Retry, one `Warning{DictationWorkerStopped}`, no job finished, nothing pasted.
    // Bite: no drop guard in `run_worker` (nothing offered, overlay stuck), the offer
    // made twice (guard and `send` Err both report), the message not shown on the
    // overlay, no warning, the warning emitted twice.
    let rig = Rig::new(api_settings(), panicking());
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    wait_dead(&rig);

    assert_eq!(offers(&rig), vec![internal_offer()]);
    wait_overlay_hidden(&rig);
    assert_eq!(
        overlay_trace(&rig.indicator.overlays()),
        vec![
            "Recording".to_string(),
            "Processing".to_string(),
            format!("message:{INTERNAL}"),
            "Hidden".to_string(),
        ]
    );
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false)),
        "{:?}",
        rig.indicator.trays()
    );
    assert_eq!(
        worker_stopped_warnings(&rig.events()),
        1,
        "{:?}",
        rig.events()
    );
    assert_eq!(job_count(&rig.events()), 0, "{:?}", rig.events());
    assert!(rig.clipboard.texts().is_empty());
}

#[test]
fn after_the_worker_died_the_menu_keeps_tray_error_and_a_press_records_nothing() {
    // T-211 Acceptance 2. Opening the tray menu does not clear the Error; a press
    // opens no capture (no `start`, no Esc claim, no event), shows `failure.internal`
    // again (overlay + offer, on the caller's thread), and its release changes
    // nothing; a second press does the same. Bite: no press check in the idle branch
    // (the capture opens, `Recording` shown), the Error cleared by `tray_menu_opened`,
    // the press blocked silently (no offer), a `PressBlocked` event.
    let rig = Rig::new(api_settings(), panicking());
    rig.hold(&fixtures::speech_3s(), past(), ms(3000));
    wait_dead(&rig);
    let starts = rig.audio.start_calls();
    let claims = rig.cancel.calls();
    let events = rig.events();

    rig.session.tray_menu_opened(now());
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false)),
        "the menu opening cleared the Error: {:?}",
        rig.indicator.trays()
    );

    for n in 2..=3usize {
        let t = now();
        rig.session.hotkey_pressed(t);
        assert_offered_on_return(&rig, n);
        assert_eq!(offers(&rig).last(), Some(&internal_offer()));
        assert!(
            matches!(rig.indicator.overlays().last(),
                Some(OverlayState::Message { id, .. }) if catalog_id(*id) == INTERNAL),
            "the press did not show the notice: {:?}",
            rig.indicator.overlays()
        );
        rig.session.hotkey_released(t + ms(10));
    }
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(rig.audio.start_calls(), starts, "a capture was opened");
    assert_eq!(rig.cancel.calls(), claims, "Esc was claimed");
    assert_eq!(rig.events(), events, "a blocked press emitted an event");
    assert_eq!(offers(&rig).len(), 3, "{:?}", offers(&rig));
    assert_eq!(
        overlay_trace(&rig.indicator.overlays())
            .iter()
            .filter(|l| *l == "Recording")
            .count(),
        1,
        "only the first hold recorded: {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false))
    );
}

#[test]
fn a_worker_dying_with_a_job_queued_drops_it_and_leaves_processing() {
    // T-211 Acceptance 3 (failure branch). Job 1 blocks in the engine, job 2 is
    // queued behind it (overlay Processing), then job 1 panics: job 2 is never
    // transcribed, nothing is delivered, exactly one offer (the death's), the overlay
    // ends Processing -> the message -> Hidden, the tray Error. Bite: `queued` not
    // cleared by the transition (overlay back on Processing for ever), the guard
    // missing (job 2 is dropped silently, no offer), one offer per dropped job.
    let (reply, entered, go) = gated_panic(48_000);
    let rig = Rig::new(api_settings(), reply);
    let [one, two, _] = three_recordings();
    let t0 = past();
    rig.hold(&one, t0, ms(3000));
    assert!(entered.recv_timeout(BUDGET).is_ok(), "job 1 never started");
    rig.hold(&two, t0 + ms(10_000), ms(3000));
    assert_eq!(
        rig.indicator.overlays().last(),
        Some(&OverlayState::Processing),
        "premise: job 2 is queued behind job 1"
    );
    assert_eq!(rig.engine.transcribed(), vec![48_000], "premise");

    let _ = go.send(());
    wait_dead(&rig);
    wait_overlay_hidden(&rig);
    let trace = overlay_trace(&rig.indicator.overlays());
    assert_eq!(
        trace[trace.len() - 3..],
        [
            "Processing".to_string(),
            format!("message:{INTERNAL}"),
            "Hidden".to_string(),
        ],
        "{trace:?}"
    );
    assert_eq!(offers(&rig), vec![internal_offer()]);
    assert_eq!(
        rig.engine.transcribed(),
        vec![48_000],
        "job 2 was transcribed"
    );
    assert!(rig.clipboard.texts().is_empty());
    assert_eq!(job_count(&rig.events()), 0, "{:?}", rig.events());
    assert_eq!(worker_stopped_warnings(&rig.events()), 1);
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false))
    );
}

#[test]
fn a_recording_live_at_the_death_offers_failure_internal_at_its_stop_and_queues_nothing() {
    // T-211 investigation: the worker dies while a second recording is live. Its stop
    // (the release) keeps audio that has no worker to go to: one more
    // `failure.internal` offer on the releasing thread, no job queued (the overlay
    // never shows a second Processing, the engine never gets the audio, no event for
    // a finished job), and the overlay ends Hidden. Bite: `finish` before the
    // stopped check (the job is counted, overlay Processing for ever), the stop
    // silent (`let _ = queue.send(..)` swallowed), the recording dropped without the
    // notice.
    let (reply, entered, go) = gated_panic(48_000);
    let rig = Rig::new(api_settings(), reply);
    let [one, two, _] = three_recordings();
    let t0 = past();
    rig.hold(&one, t0, ms(3000));
    assert!(entered.recv_timeout(BUDGET).is_ok(), "job 1 never started");
    rig.frames(&two, t0 + ms(10_000) + FIRST_FRAME);
    rig.session.hotkey_pressed(t0 + ms(10_000));
    assert_eq!(
        rig.indicator.overlays().last(),
        Some(&OverlayState::Recording),
        "premise: a recording is live"
    );

    let _ = go.send(());
    wait_dead(&rig);
    assert_eq!(offers(&rig), vec![internal_offer()], "the death's offer");

    rig.session.hotkey_released(t0 + ms(13_000));
    assert_offered_on_return(&rig, 2);
    assert_eq!(offers(&rig)[1], internal_offer());
    wait_overlay_hidden(&rig);
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(offers(&rig).len(), 2, "{:?}", offers(&rig));
    assert_eq!(
        overlay_trace(&rig.indicator.overlays())
            .iter()
            .filter(|l| *l == "Processing")
            .count(),
        1,
        "the stop queued a job: {:?}",
        rig.indicator.overlays()
    );
    assert_eq!(rig.engine.transcribed(), vec![48_000]);
    assert_eq!(job_count(&rig.events()), 0, "{:?}", rig.events());
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false))
    );
}

#[test]
fn a_retry_after_the_worker_died_offers_failure_internal_and_runs_nothing() {
    // T-211 investigation point (i): a Retry click (the toast button, with the
    // pending id of an earlier 503) after the death shows `failure.internal` once
    // instead of the silent `retry_dropped`; the pending audio is not transcribed
    // again. Also (iii): the tray's Retry is withdrawn by the death
    // ((Error, true) before, (Error, false) after). Bite: `retry` not consulting the
    // stopped state (send Err -> silent drop, no offer), the offer made twice
    // (guard + send Err), the tray Retry left on.
    let calls = AtomicUsize::new(0);
    let reply: Reply = Box::new(move |_| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(FailureReason::ServerError { status: 503 })
        } else {
            panic!("planted engine panic (T-211)")
        }
    });
    let rig = Rig::new(api_settings(), reply);
    let speech = fixtures::speech_3s();
    let t0 = past();
    rig.hold(&speech, t0, ms(3000));
    wait_offers(&rig, 1);
    let id = only_stored(&rig);
    assert!(eventually(
        || rig.indicator.trays().last() == Some(&(TrayState::Error, true))
    ));

    rig.hold(&speech, t0 + ms(10_000), ms(3000));
    assert!(
        eventually(|| worker_stopped_warnings(&rig.events()) >= 1),
        "premise: the second job's panic ended the worker: {:?}",
        rig.events()
    );
    wait_offers(&rig, 2);
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(offers(&rig)[1], internal_offer());
    assert_eq!(offers(&rig).len(), 2, "{:?}", offers(&rig));
    assert_eq!(
        rig.indicator.trays().last(),
        Some(&(TrayState::Error, false)),
        "the tray Retry stayed on: {:?}",
        rig.indicator.trays()
    );
    let transcribed = rig.engine.transcribed();

    rig.session.retry(now(), Some(id));
    wait_offers(&rig, 3);
    thread::sleep(NOTICE_SETTLE);
    assert_eq!(offers(&rig).len(), 3, "{:?}", offers(&rig));
    assert_eq!(offers(&rig)[2], internal_offer());
    assert_eq!(rig.engine.transcribed(), transcribed, "the retry ran");
    assert!(rig.clipboard.texts().is_empty());
}

// ---- T-011: overlapping dictations (FR-23, decisions #310) -----------------------------
//
// Characterization tests of the existing FIFO worker (`dictation::run_worker`): they pass
// on today's code and fail under their named bites (docs/tasks/T-011.mutants/). Ordering
// is made by gates (the engine blocks the first job until the later ones are queued),
// never by sleeps.

/// Like [`gated`], but each reply is a `Result`: the job whose audio has `slow_len`
/// samples signals `entered`, blocks until `go` (bounded by `BUDGET`) and then answers
/// as scripted. An audio length not scripted answers with an `Ok` that names it.
fn gated_results(slow_len: usize, replies: Vec<(usize, Result<String, FailureReason>)>) -> Gated {
    let (entered_tx, entered) = mpsc::channel::<()>();
    let (go, go_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    let reply: Reply = Box::new(move |audio: &AudioBuffer| {
        let n = audio.samples().len();
        if n == slow_len {
            let _ = lock(&entered_tx).send(());
            let _ = lock(&go_rx).recv_timeout(BUDGET);
        }
        replies
            .iter()
            .find(|(len, _)| *len == n)
            .map(|(_, r)| r.clone())
            .unwrap_or_else(|| Ok(format!("unexpected audio of {n} samples")))
    });
    Gated { reply, entered, go }
}

/// The windows the paster found in front, one per paste attempt, in call order.
fn fronts(calls: &[PasterCall]) -> Vec<WindowRef> {
    calls
        .iter()
        .filter_map(|c| match c {
            PasterCall::IsInFront(w) => Some(*w),
            _ => None,
        })
        .collect()
}

fn ctrl_v_count(calls: &[PasterCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, PasterCall::SendCtrlV))
        .count()
}

/// The `outcome` of every `JobFinished`, in event order.
fn job_outcomes(events: &[DictationEvent]) -> Vec<OutcomeCode> {
    events
        .iter()
        .filter_map(|e| match e {
            DictationEvent::JobFinished { outcome, .. } => Some(*outcome),
            _ => None,
        })
        .collect()
}

#[test]
fn overlapping_dictations_are_delivered_each_to_its_own_window_in_order() {
    // T-011 Acceptance 1 (FR-23; spec 001 FR-029). A is pressed in W1 and blocked in
    // the engine; the foreground window becomes W2 and B is pressed and released
    // while A is still there. A's text is pasted into W1, then B's into W2, the
    // clipboard gets A then B. Bite: a thread per job or concurrent processing (B
    // delivered before A: B answers at once, A is gated), LIFO (B first), the start
    // window read at release or at delivery (W2 twice, or a delivery to the window
    // in front then).
    let [a, b, _] = three_recordings();
    let g = gated(48_000, &[(48_000, "A"), (32_000, "B")]);
    let rig = Rig::new(api_settings(), g.reply);
    let t0 = past();

    rig.hold(&a, t0, ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    rig.paster.set_start_window(Some(window(W2)));
    rig.hold(&b, t0 + ms(4000), ms(2000));
    g.go.send(()).expect("A's engine is waiting");
    rig.wait_jobs(2);

    assert_eq!(rig.clipboard.texts(), vec!["A", "B"]);
    let calls = rig.paster.calls();
    assert_eq!(fronts(&calls), vec![W1, W2], "paster calls {calls:?}");
    assert_eq!(ctrl_v_count(&calls), 2, "paster calls {calls:?}");
    assert_eq!(
        delivery_events(&rig.events()),
        vec![DeliveryResult::Pasted, DeliveryResult::Pasted]
    );
}

#[test]
fn a_failing_first_dictation_does_not_block_the_queued_second() {
    // T-011 Acceptance 2 (FR-23, FR-11). A is blocked in the engine, B (another
    // window, W2) is recorded and queued, then A's engine answers 503. A's failure
    // is offered once with the pending id it left (FR-11), and B is then delivered
    // into W2. B's recording is not the pending one: the store holds at most A's id.
    // Bite: the queue halted on a failure (B never delivered), A's failure not
    // offered or offered without its id, B's audio kept as pending (a second id) or
    // B's text delivered into A's window.
    let [a, b, _] = three_recordings();
    let g = gated_results(
        48_000,
        vec![
            (48_000, Err(FailureReason::ServerError { status: 503 })),
            (32_000, Ok("B".to_string())),
        ],
    );
    let rig = Rig::new(api_settings(), g.reply);
    let t0 = past();

    rig.hold(&a, t0, ms(3000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "A's job never reached the engine"
    );
    rig.paster.set_start_window(Some(window(W2)));
    rig.hold(&b, t0 + ms(4000), ms(2000));
    g.go.send(()).expect("A's engine is waiting");
    wait_offers(&rig, 1);
    rig.wait_jobs(2);

    let made = offers(&rig);
    assert_eq!(made.len(), 1, "one offer, for A only: {made:?}");
    let id = made[0].2;
    assert!(id.is_some(), "A's failure carries its pending id: {made:?}");
    assert_eq!(
        made[0],
        failure_offer(&FailureReason::ServerError { status: 503 }, id)
    );
    assert_eq!(rig.clipboard.texts(), vec!["B"], "only B is delivered");
    let calls = rig.paster.calls();
    assert_eq!(fronts(&calls), vec![W2], "paster calls {calls:?}");
    assert_eq!(ctrl_v_count(&calls), 1, "paster calls {calls:?}");
    assert_eq!(
        job_outcomes(&rig.events()),
        vec![OutcomeCode::Failed, OutcomeCode::Text]
    );
    assert_eq!(rig.engine.transcribed(), vec![48_000, 32_000]);
    let stored = rig.store.stored_ids();
    assert!(
        stored.len() <= 1 && stored.iter().all(|s| Some(*s) == id),
        "B's recording was stored as pending: {stored:?}, A's id {id:?}"
    );
}

#[test]
fn a_no_speech_first_dictation_leaves_the_order_without_blocking_the_second() {
    // T-011 Acceptance 2 (FR-23). Z is blocked in the engine; a silent A and a speech
    // B (W2) are recorded and queued behind it. Z is delivered, then A ends as
    // notice.no_speech (offered once, no retry id, never reaching the engine), then B
    // is delivered into W2. Bite: the queue halted at the no-speech job (B never
    // delivered), A sent to the engine (a third transcribe), A's notice missing or
    // after B, B before Z (LIFO / concurrent processing), B delivered into W1.
    let z = fixtures::speech(11, 2.0, 0.0, -12.0);
    let a = fixtures::silence_3s();
    let b = fixtures::speech(12, 1.5, 0.0, -12.0);
    assert!(!EnergyDetector::new().detect(&a), "premise: A is silence");
    assert_eq!(
        [z.samples().len(), a.samples().len(), b.samples().len()],
        [32_000, 48_000, 24_000],
        "premise: distinct lengths"
    );
    let g = gated(32_000, &[(32_000, "Z"), (24_000, "B")]);
    let rig = Rig::new(api_settings(), g.reply);
    let t0 = past();

    rig.hold(&z, t0, ms(2000));
    assert!(
        g.entered.recv_timeout(BUDGET).is_ok(),
        "Z's job never reached the engine"
    );
    rig.hold(&a, t0 + ms(3000), ms(3000));
    rig.paster.set_start_window(Some(window(W2)));
    rig.hold(&b, t0 + ms(7000), ms(1500));
    g.go.send(()).expect("Z's engine is waiting");
    rig.wait_jobs(3);

    assert_eq!(
        job_outcomes(&rig.events()),
        vec![OutcomeCode::Text, OutcomeCode::NoSpeech, OutcomeCode::Text]
    );
    assert_eq!(rig.clipboard.texts(), vec!["Z", "B"]);
    let calls = rig.paster.calls();
    assert_eq!(fronts(&calls), vec![W1, W2], "paster calls {calls:?}");
    assert_eq!(
        rig.engine.transcribed(),
        vec![32_000, 24_000],
        "A never reaches the engine"
    );
    assert_eq!(
        offers(&rig),
        vec![(i18n::NOTICE_NO_SPEECH, vec![], None)],
        "A's no-speech notice, offered once, without a retry id"
    );
}
