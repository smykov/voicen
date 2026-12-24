//! T-006 Acceptance line 1: "Windows CI: integration test pastes a transcript (mock
//! engine, injected WAV source) into a test window and the clipboard holds it, excluded
//! from clipboard history". Through the real wiring: `build_app` (as `run()`), then
//! `voicen_lib::dictation::start_dictation` with the injected ports (the real-time WAV
//! source `RealtimeSource` over `fixtures::speech_3s`, a fixed-text test engine of kind
//! `api`, the real `WinClipboard` and `WinPaster`, `FakeIndicator`), the real hotkey
//! thread and a synthetic Ctrl+Alt+Space hold. Windows CI only (decision #5).
//!
//! Runner capabilities (docs/decisions/windows-ci-runner.md): `sendinput`, `hotkey`,
//! `async_keys`, `clipboard` (`ok` in runs A and B) and `foreground_again` (re-measured by
//! the probe in every job); asserted loudly by `win32_support`. The hold is timed from the observed press (the indicator's
//! Recording), and every wait is at least 3 s (run B: ~1 s to `WM_HOTKEY`).
//!
//! Red-test table row 18. The data dir and the log are a `TempDir`; the key is fake; the
//! transcript carries a canary that must never reach the log (FR-020, NFR-04).
//!
//! T-009: Esc during a hold through the same wiring discards the recording.
//!
//! T-074 (decision #91 follow-up 1): the same hold with post-processing enabled through a
//! settings save, so the post-processor `start_dictation` itself installs runs. The chat
//! endpoint is a raw-TCP loopback mock ([`ChatMock`], on the shared stoppable
//! `loopback_support::LoopbackServer`, T-175) answering every request with a fixed reply;
//! the failure branch points the base URL at core's refused case,
//! `common::os_answer::OsAnswer::refused()` (decision #53, probed at each call; T-175, I1),
//! with the case's own connect and post-processing deadlines, so the refusal, not a timer,
//! ends the request. Fake key only; the transcript, the reply, the prompt and the key must
//! never reach the log.
#![cfg(windows)]

/// Core's test helpers: the one refused case, its probe and its deadlines
/// (`common::os_answer::OsAnswer`; T-080, T-175; docs/decisions/core-tests.md), one copy for
/// the core and the shell tests, as `settings_ipc.rs` includes it.
#[path = "../../crates/voicen-core/tests/common/mod.rs"]
mod common;
mod loopback_support;
/// The checks of `OsAnswer::refused()`, run in the process that relies on it.
#[path = "../../crates/voicen-core/tests/common/refused_addr_tests.rs"]
mod refused_addr_tests;
mod timing_support;
mod win32_support;

use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use voicen_core::audio::AudioBuffer;
use voicen_core::platform::FakeIndicator;
use voicen_core::post_process::settings::PostProcessingSettings;
use voicen_core::recording::TrayState;
use voicen_core::secrets::{KeyEdit, KeyEdits, Secret};
use voicen_core::settings::service::{SaveOutcome, SaveRequest};
use voicen_core::settings::EngineKind;
use voicen_core::test_support::fixtures;
use voicen_core::test_support::realtime::RealtimeSource;
use voicen_core::test_support::TempDir;
use voicen_core::timeouts::Timeouts;
use voicen_core::vad::silero_model::SILERO_MODEL;
use voicen_core::vad::{SpeechDetector, VadError};
use voicen_lib::dictation::{start_dictation, DictationPorts};
use voicen_lib::win::clipboard::WinClipboard;
use voicen_lib::win::paste::WinPaster;
use win32_support::{
    assert_hotkey_free, dictation_lines, engine_factory, eventually, has_pair, headed, lock,
    read_clipboard, serial, shown, AppRig, ClipboardState, Keys, Shape, Shown, TestWindow,
    TextEngine, HOLD, HOTKEY_KEYS, SETTLE, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SPACE,
};

use timing_support::HANG;

/// The test engine's transcript: non-ASCII, and a canary the log must never contain.
const TRANSCRIPT: &str = "Voicen e2e TRANSCRIPT-CANARY-5d1 проверка";
const CANARY: &str = "TRANSCRIPT-CANARY-5d1";

#[test]
fn a_hotkey_hold_through_the_real_wiring_pastes_the_transcript_into_the_window() {
    // T-006 row 18 (Acceptance line 1; invariant 5): a synthetic Ctrl+Alt+Space hold of
    // 1.5 s from the observed press, with engine `api` (a test engine) and the WAV source
    // injected through `start_dictation`'s ports, ends with
    // - the transcript in the foreground test window's text (Ctrl+V into the start window);
    // - the clipboard holding it with CanIncludeInClipboardHistory = 0,
    //   CanUploadToCloudClipboard = 0 and ExcludeClipboardContentFromMonitorProcessing;
    // - exactly one `dictation … engine=api outcome=delivered result=pasted` line, and no
    //   log line containing the transcript;
    // - the overlay going Recording, Processing, Hidden (nothing else).
    // Bite: no wiring or no hotkey thread (nothing happens), a second observer (two
    // dictation lines), the injected ports not used (no paste), a transcript logged.
    let _serial = serial();
    assert_hotkey_free();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let _dictation = start_dictation(
        rig.app.handle(),
        DictationPorts {
            audio: Arc::new(RealtimeSource::from_buffer(&fixtures::speech_3s())),
            clipboard: Arc::new(WinClipboard::new()),
            paster: Arc::new(WinPaster::new()),
            engine_factory: Some(engine_factory(&engine)),
            builtin: None,
            indicator: indicator.clone(),
            credentials: Arc::clone(&rig.creds),
            hotkeys: Arc::clone(&rig.hotkeys),
            detector: Err(voicen_core::vad::VadError::Unavailable),
            temp_audio: Arc::new(voicen_core::platform::FakeTempAudioStore::new()),
            history: voicen_lib::dictation::HistorySink::Discard,
        },
    )
    .expect("start_dictation");

    let mut keys = Keys::press(&HOTKEY_KEYS);
    assert!(
        eventually(|| shown(&indicator.overlays()).contains(&Shown::Recording)),
        "no Recording within {HANG:?} of the injected Ctrl+Alt+Space: {:?}",
        indicator.overlays()
    );
    thread::sleep(HOLD);
    keys.release(&[VK_SPACE, VK_CONTROL, VK_MENU]);

    assert!(
        eventually(|| window.text() == TRANSCRIPT),
        "the window text {HANG:?} after the release: {:?} (engine calls {})",
        window.text(),
        engine.calls()
    );
    assert_eq!(
        read_clipboard(),
        ClipboardState {
            text: Some(TRANSCRIPT.to_string()),
            exclude_from_monitor: true,
            can_include_in_history: Some(0),
            can_upload_to_cloud: Some(0),
        }
    );
    assert!(
        eventually(|| !dictation_lines(&rig.log_lines()).is_empty()),
        "no dictation line in the log"
    );
    let lines = rig.log_lines();
    let dictation = dictation_lines(&lines);
    assert_eq!(dictation.len(), 1, "dictation lines: {dictation:?}");
    for (key, value) in [
        ("engine", "api"),
        ("outcome", "delivered"),
        ("result", "pasted"),
    ] {
        assert!(
            has_pair(&dictation[0], key, value),
            "{key}={value}: {}",
            dictation[0]
        );
    }
    let leaked: Vec<&String> = lines.iter().filter(|l| l.contains(CANARY)).collect();
    assert!(
        leaked.is_empty(),
        "the transcript reached the log: {leaked:?}"
    );
    assert!(
        eventually(|| shown(&indicator.overlays())
            == vec![Shown::Recording, Shown::Processing, Shown::Hidden]),
        "overlays: {:?}",
        shown(&indicator.overlays())
    );
    assert_eq!(engine.calls(), 1, "engine calls");
}

#[test]
fn esc_through_the_real_wiring_discards_the_recording() {
    // T-009 Acceptance "Esc cancel" through `start_dictation` (FR-22, FR-20): the wiring
    // attaches the Esc claim to the real hotkey thread; Esc during a Ctrl+Alt+Space hold
    // discards the recording: nothing reaches the window or the engine, the overlay goes
    // Recording, Hidden, and the log has exactly one `dictation … outcome=cancelled`
    // line. Bite: start_dictation not wiring a CancelKeyHandle into the session and the
    // thread (Esc does nothing; the hold is delivered at its release), a cancelled
    // recording without its dictation line.
    let _serial = serial();
    assert_hotkey_free();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let _dictation = start_dictation(
        rig.app.handle(),
        DictationPorts {
            audio: Arc::new(RealtimeSource::from_buffer(&fixtures::speech_3s())),
            clipboard: Arc::new(WinClipboard::new()),
            paster: Arc::new(WinPaster::new()),
            engine_factory: Some(engine_factory(&engine)),
            builtin: None,
            indicator: indicator.clone(),
            credentials: Arc::clone(&rig.creds),
            hotkeys: Arc::clone(&rig.hotkeys),
            detector: Err(voicen_core::vad::VadError::Unavailable),
            temp_audio: Arc::new(voicen_core::platform::FakeTempAudioStore::new()),
            history: voicen_lib::dictation::HistorySink::Discard,
        },
    )
    .expect("start_dictation");

    let mut keys = Keys::press(&HOTKEY_KEYS);
    assert!(
        eventually(|| shown(&indicator.overlays()).contains(&Shown::Recording)),
        "no Recording within {HANG:?} of the injected Ctrl+Alt+Space: {:?}",
        indicator.overlays()
    );
    thread::sleep(HOLD);
    let mut esc = Keys::press(&[VK_ESCAPE]);
    assert!(
        eventually(|| shown(&indicator.overlays()) == vec![Shown::Recording, Shown::Hidden]),
        "overlays after Esc: {:?}",
        shown(&indicator.overlays())
    );
    esc.release_all();
    keys.release(&[VK_SPACE, VK_CONTROL, VK_MENU]);

    assert!(
        eventually(|| !dictation_lines(&rig.log_lines()).is_empty()),
        "no dictation line for the cancelled recording"
    );
    thread::sleep(SETTLE);
    let dictation = dictation_lines(&rig.log_lines());
    assert_eq!(dictation.len(), 1, "dictation lines: {dictation:?}");
    assert!(
        has_pair(&dictation[0], "outcome", "cancelled"),
        "{}",
        dictation[0]
    );
    assert_eq!(engine.calls(), 0, "the cancelled audio reached the engine");
    assert_eq!(window.text(), "", "something was pasted");
    assert_eq!(
        shown(&indicator.overlays()),
        vec![Shown::Recording, Shown::Hidden]
    );
}

// ---- T-074: chat post-processing through the real wiring ----------------------------

/// The post-processing key: fake, and a canary the log must never contain.
const PP_KEY: &str = "sk-test-T074-PP-FAKE-KEY";
const PP_MODEL: &str = "gpt-test-mini";
/// The system prompt: a canary the log must never contain.
const PP_PROMPT: &str = "PROMPT-CANARY-T074 fix punctuation";
/// The mock's reply: non-ASCII, and a canary the log must never contain.
const REPLY: &str = "Voicen e2e REPLY-CANARY-74c, проверено.";
const REPLY_CANARY: &str = "REPLY-CANARY-74c";

/// One request the mock chat server read.
#[derive(Debug, Clone)]
struct ChatRequest {
    /// `POST /v1/chat/completions HTTP/1.1`.
    request_line: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

/// A loopback OpenAI-compatible chat endpoint over raw TCP: every connection is read
/// (head plus `Content-Length` body), recorded and answered `200` with
/// `{"choices":[{"message":{"role":"assistant","content":REPLY}}]}`. Runs on the shared
/// [`loopback_support::LoopbackServer`], so it stops when dropped (T-175).
struct ChatMock {
    server: loopback_support::LoopbackServer,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
}

impl ChatMock {
    fn start() -> ChatMock {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        let server = loopback_support::LoopbackServer::start(move |stream| {
            if let Ok(request) = answer_chat(stream) {
                lock(&seen).push(request);
            }
        });
        ChatMock { server, requests }
    }

    /// The base URL the settings store (`http://127.0.0.1:<port>/v1`).
    fn base_url(&self) -> String {
        format!("http://{}/v1", self.server.addr())
    }

    fn requests(&self) -> Vec<ChatRequest> {
        lock(&self.requests).clone()
    }
}

/// Reads one request and answers it with the fixed reply.
fn answer_chat(mut s: TcpStream) -> io::Result<ChatRequest> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = s.read(&mut chunk)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut length = 0usize;
    let mut authorization = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.to_string());
            }
        }
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < length {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let reply = serde_json::json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": REPLY },
            "finish_reason": "stop",
        }],
    })
    .to_string();
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )?;
    s.flush()?;
    Ok(ChatRequest {
        request_line,
        authorization,
        body,
    })
}

/// Saves post-processing on, with `base_url`, the test model and prompt, the connect and
/// post-processing seconds of `timeouts` (a case's deadlines, e.g. `OsAnswer::refused()`'s:
/// connect 60 s, post-processing 120 s, inside decision #99's maxima; or
/// `common::os_answer::in_time()` for a leg that expects an answer), and stores [`PP_KEY`]
/// through the save (the settings service's own credential store, the one `start_dictation`
/// gets).
fn enable_post_processing(rig: &AppRig, base_url: &str, timeouts: &Timeouts) {
    let secs = |d: Duration| u32::try_from(d.as_secs()).expect("a case deadline in u32 s");
    let mut s = (*rig.service.snapshot()).clone();
    s.post_processing = PostProcessingSettings {
        enabled: true,
        base_url: base_url.to_string(),
        model: PP_MODEL.to_string(),
        prompt: PP_PROMPT.to_string(),
    };
    s.timeouts.connect_s = secs(timeouts.connect);
    s.timeouts.post_processing_s = secs(timeouts.post_processing);
    match rig.service.save(SaveRequest {
        settings: s,
        keys: KeyEdits {
            post_processing: KeyEdit::Replace(Secret::new(PP_KEY)),
            ..KeyEdits::default()
        },
        click_through: None,
    }) {
        SaveOutcome::Saved { .. } => {}
        other => panic!("premise: saving post-processing on is refused: {other:?}"),
    }
    let saved = rig.service.snapshot();
    assert!(
        saved.post_processing.enabled && saved.post_processing.base_url == base_url,
        "premise: the saved post-processing settings: {:?}",
        saved.post_processing
    );
}

/// Starts the dictation of `rig` through `start_dictation` (the ports of the T-006
/// test) and makes one synthetic Ctrl+Alt+Space hold of [`HOLD`] from the observed
/// Recording. Returns the handle (dropping it frees the hotkey).
fn dictate_once(
    rig: &AppRig,
    engine: &Arc<TextEngine>,
    indicator: &Arc<FakeIndicator>,
) -> voicen_lib::dictation::DictationHandle {
    let dictation = start_dictation(
        rig.app.handle(),
        DictationPorts {
            audio: Arc::new(RealtimeSource::from_buffer(&fixtures::speech_3s())),
            clipboard: Arc::new(WinClipboard::new()),
            paster: Arc::new(WinPaster::new()),
            engine_factory: Some(engine_factory(engine)),
            builtin: None,
            indicator: indicator.clone(),
            credentials: Arc::clone(&rig.creds),
            hotkeys: Arc::clone(&rig.hotkeys),
            detector: Err(voicen_core::vad::VadError::Unavailable),
            temp_audio: Arc::new(voicen_core::platform::FakeTempAudioStore::new()),
            history: voicen_lib::dictation::HistorySink::Discard,
        },
    )
    .expect("start_dictation");
    let mut keys = Keys::press(&HOTKEY_KEYS);
    assert!(
        eventually(|| shown(&indicator.overlays()).contains(&Shown::Recording)),
        "no Recording within {HANG:?} of the injected Ctrl+Alt+Space: {:?}",
        indicator.overlays()
    );
    thread::sleep(HOLD);
    keys.release(&[VK_SPACE, VK_CONTROL, VK_MENU]);
    dictation
}

/// The log carries none of the canaries (FR-020, NFR-04, spec 003 FR-014).
fn assert_no_canary(lines: &[String]) {
    for canary in [CANARY, REPLY_CANARY, PP_KEY, "PROMPT-CANARY-T074"] {
        let leaked: Vec<&String> = lines.iter().filter(|l| l.contains(canary)).collect();
        assert!(leaked.is_empty(), "{canary:?} reached the log: {leaked:?}");
    }
}

/// The one `dictation` line of the log, `outcome=delivered result=pasted`.
fn assert_one_pasted_dictation_line(rig: &AppRig) {
    assert!(
        eventually(|| !dictation_lines(&rig.log_lines()).is_empty()),
        "no dictation line in the log"
    );
    let dictation = dictation_lines(&rig.log_lines());
    assert_eq!(dictation.len(), 1, "dictation lines: {dictation:?}");
    for (key, value) in [("outcome", "delivered"), ("result", "pasted")] {
        assert!(
            has_pair(&dictation[0], key, value),
            "{key}={value}: {}",
            dictation[0]
        );
    }
}

#[test]
fn post_processing_on_through_the_real_wiring_pastes_the_chat_reply() {
    // T-074 Acceptance line 1: with post-processing enabled and configured (base URL =
    // the loopback chat mock, a key stored through the save), a hotkey hold through
    // `start_dictation` and the real hotkey thread ends with
    // - the mock's reply, not the transcript, in the foreground test window and on the
    //   clipboard;
    // - exactly one request at the mock: `POST /v1/chat/completions`, `Bearer PP_KEY`,
    //   body {model, messages: [system PP_PROMPT, user TRANSCRIPT]};
    // - no skip: overlays Recording, Processing, Hidden and no tray Error;
    // - one `dictation … outcome=delivered result=pasted` line and none of the
    //   transcript, reply, prompt or key in the log.
    // Bite: PassThrough in start_dictation (the transcript is pasted, no request), a
    // processor other than the settings' (no request / another URL), the key not read
    // from the session's credential store (no Authorization), the raw text delivered
    // after an Applied reply.
    let _serial = serial();
    assert_hotkey_free();
    let mock = ChatMock::start();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    enable_post_processing(&rig, &mock.base_url(), &common::os_answer::in_time());
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let _dictation = dictate_once(&rig, &engine, &indicator);

    assert!(
        eventually(|| window.text() == REPLY),
        "the window text {HANG:?} after the release: {:?} (expected the chat reply; \
         engine calls {}, chat requests {})",
        window.text(),
        engine.calls(),
        mock.requests().len()
    );
    assert_eq!(
        read_clipboard().text.as_deref(),
        Some(REPLY),
        "clipboard text"
    );
    assert_one_pasted_dictation_line(&rig);

    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "chat requests: {requests:?}");
    let request = &requests[0];
    assert_eq!(request.request_line, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(
        request.authorization.as_deref(),
        Some(format!("Bearer {PP_KEY}").as_str()),
        "Authorization"
    );
    let body: serde_json::Value =
        serde_json::from_slice(&request.body).expect("the chat request body is JSON");
    assert_eq!(body["model"], PP_MODEL, "model: {body}");
    assert_eq!(
        body["messages"],
        serde_json::json!([
            { "role": "system", "content": PP_PROMPT },
            { "role": "user", "content": TRANSCRIPT },
        ]),
        "messages"
    );

    assert!(
        eventually(|| shown(&indicator.overlays())
            == vec![Shown::Recording, Shown::Processing, Shown::Hidden]),
        "overlays: {:?}",
        shown(&indicator.overlays())
    );
    let trays = indicator.trays();
    assert!(
        !trays.iter().any(|(state, _)| *state == TrayState::Error),
        "an applied post-processing set tray Error: {trays:?}"
    );
    assert_eq!(engine.calls(), 1, "engine calls");
    assert_no_canary(&rig.log_lines());
}

#[test]
fn loopback_server_stops_on_drop() {
    // T-175 (T-074 r1 Low): the accept thread of the shared loopback server ends when its
    // owner drops it (ChatMock and call_chain's Mock both run on it). Observed through the
    // accept thread's own exit flag, a clone taken before the drop. Deliberately NOT "the
    // port is refused afterwards": a released port may be taken by another process (F-004,
    // class test-port-race). Bite: a loop with no stop, a Drop that does not wake the blocked
    // accept, a flag set before the thread has returned its listener.
    let server = loopback_support::LoopbackServer::start(|_stream| {});
    let exited = server.exit_flag();
    assert!(
        !exited.load(Ordering::SeqCst),
        "premise: the accept thread is running before the drop"
    );
    // `Drop` joins the accept thread, so a Drop that loses the stop flag (the wake-up connect is
    // accepted, the loop does not break) or the wake-up (no accept returns) blocks for good.
    // The drop runs on its own thread under the hang bound, so that is a named red, not a hung
    // test. The thread of a hung drop is left behind (`within_hang`).
    assert!(
        timing_support::within_hang(move || drop(server)).is_some(),
        "dropping the loopback server did not return within {HANG:?}: its Drop joins the \
         accept thread, which was never told to stop (the stop flag, or the wake-up connect)"
    );
    assert!(
        timing_support::eventually(|| exited.load(Ordering::SeqCst)),
        "the accept thread was still running {HANG:?} after its server was dropped"
    );
}

/// Set by the parent tests below; the `child_report_*` tests do nothing without it, so a plain
/// run of this binary only checks that they pass.
const REPORT_CHILD_ENV: &str = "VOICEN_T175_REPORT_CHILD";
const REPORT_MARK: &str = "T175-REPORT-LINE-MARK";
/// The exit code of the watchdog-shape child; the parent's positive control that the child ran
/// its exit path and not something else.
const REPORT_EXIT: i32 = 7;

/// Runs the named `child_report_*` test of this binary as its own process, under libtest's
/// default capture (no `--nocapture`); returns its status and stderr.
fn report_child(mode: &str, test: &str) -> (std::process::ExitStatus, String, String) {
    let exe = std::env::current_exe().expect("this test binary's path");
    let out = std::process::Command::new(exe)
        .args([test, "--exact", "--test-threads=1"])
        .env(REPORT_CHILD_ENV, mode)
        .output()
        .expect("run the child test process");
    (
        out.status,
        String::from_utf8_lossy(&out.stderr).into_owned(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn child_report_writes_one_line() {
    if std::env::var(REPORT_CHILD_ENV).as_deref() == Ok("line") {
        timing_support::report(REPORT_MARK);
    }
}

#[test]
fn child_report_from_a_thread_then_exits() {
    if std::env::var(REPORT_CHILD_ENV).as_deref() == Ok("exit") {
        let _keep_alive = {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            thread::spawn(move || {
                // The watchdog shape: a spawned thread writes its message, then ends the process.
                timing_support::report(REPORT_MARK);
                std::process::exit(REPORT_EXIT);
            });
            // The test thread waits for the watchdog thread to end the process.
            let _ = rx.recv_timeout(HANG);
            tx
        };
    }
}

#[test]
fn a_report_line_reaches_the_real_stderr_under_libtest_capture() {
    // T-175 (T-097 r2#3): a record line written with a print macro is captured by libtest for
    // a passing test, so the job log never carried it. `timing_support::report` writes to
    // `std::io::stderr()` raw. Checked in a child process: inside this process the captured and
    // the real stderr look the same to the test. Bite: the writer using `eprintln!` / `println!`,
    // the line dropped, no newline.
    let (status, stderr, stdout) = report_child("line", "child_report_writes_one_line");
    assert!(
        status.success(),
        "the child failed ({status:?}): {stderr:?} {stdout:?}"
    );
    assert!(
        stdout.contains("1 passed"),
        "the child did not run exactly its test: {stdout}"
    );
    assert!(
        stderr.lines().any(|l| l.contains(REPORT_MARK)),
        "the report line is not on the child's stderr: {stderr:?}"
    );
}

#[test]
fn a_report_line_from_a_thread_survives_process_exit() {
    // T-175 (the watchdog shape, proved 2026-11-18): a spawned thread inherits the test's
    // capture, so a print macro there is dropped when the thread then calls `process::exit`.
    // The three-plus watchdogs (`lifecycle`, `overlay`, `watch_for_hang`, ...) report a hang
    // this way. Bite: `eprintln!`, a buffered writer not flushed before the exit.
    let (status, stderr, _stdout) = report_child("exit", "child_report_from_a_thread_then_exits");
    assert_eq!(
        status.code(),
        Some(REPORT_EXIT),
        "positive control: the child ended through its thread's exit ({stderr:?})"
    );
    assert!(
        stderr.lines().any(|l| l.contains(REPORT_MARK)),
        "the thread's report line is lost at process exit; the child's stderr: {stderr:?}"
    );
}

#[test]
fn post_processing_server_refusing_still_pastes_the_raw_transcript_with_tray_error() {
    // T-074 Acceptance line 2 (failure branch): post-processing enabled with base URL =
    // core's refused case (`common::os_answer::OsAnswer::refused()`, with its own connect and
    // post-processing deadlines, T-175 I1) ends with
    // - the raw transcript, byte for byte, in the test window and on the clipboard;
    // - the skip reason reaching the session: overlay Recording, Processing, then
    //   `notice.post_processing_skipped.unreachable` with host = the case's host, and tray
    //   Error (decision #91(3));
    // - one `dictation … outcome=delivered result=pasted` line (a skip is a delivery)
    //   and none of the transcript, prompt or key in the log.
    // Bite: PassThrough in start_dictation (NotRun: no message, no Error), a skip that
    // fails the dictation (nothing pasted, outcome=failed), the reason lost (another
    // message or no host).
    let _serial = serial();
    assert_hotkey_free();
    let case = common::os_answer::OsAnswer::refused();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    enable_post_processing(&rig, &format!("http://{}/v1", case.host), &case.timeouts);
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let _dictation = dictate_once(&rig, &engine, &indicator);

    assert!(
        eventually(|| window.text() == TRANSCRIPT),
        "the window text {HANG:?} after the release: {:?} (expected the raw transcript; \
         engine calls {})",
        window.text(),
        engine.calls()
    );
    assert_eq!(
        read_clipboard().text.as_deref(),
        Some(TRANSCRIPT),
        "clipboard text"
    );
    let skipped = Shown::Message(
        "notice.post_processing_skipped.unreachable",
        vec![("host", case.host.clone())],
    );
    assert!(
        eventually(|| shown(&indicator.overlays()).contains(&skipped)),
        "no skip message {skipped:?}; overlays: {:?}",
        shown(&indicator.overlays())
    );
    let overlays = shown(&indicator.overlays());
    assert_eq!(
        overlays.get(..3),
        Some(&[Shown::Recording, Shown::Processing, skipped.clone()][..]),
        "overlays: {overlays:?}"
    );
    assert!(
        eventually(|| indicator
            .trays()
            .last()
            .is_some_and(|(state, _)| *state == TrayState::Error)),
        "tray after the skip: {:?}",
        indicator.trays()
    );
    assert_one_pasted_dictation_line(&rig);
    assert_eq!(engine.calls(), 1, "engine calls");
    assert_no_canary(&rig.log_lines());
}

// ---- T-102: the Silero detector through the real wiring ----------------------------------
//
// The injected audio is real speech (`crates/voicen-whisper/tests/clips/speech-id-phrase.s16le`,
// 16 kHz mono s16le, 2.7 s), not `fixtures::speech_3s`, which is a synthetic signal for the
// energy rule. The model is the CI-fetched one (`VOICEN_SILERO_TEST_MODEL/<SILERO_MODEL.file_name>`,
// a missing variable or file is red, never a skip); the detector goes in through
// `DictationPorts::detector`, loaded by `voicen_lib::vad::load_shared` as the shell's loader does.
// The corrupt model is a real, truncated copy of the file (F-024: no fake that fails every
// call). The log is the real log: `vad detector=<tag>` once per `start_dictation`, the
// `dictation` line's `detector=`, and `warning kind=vad_fallback` once per process.

const SPEECH_CLIP: &[u8] =
    include_bytes!("../../crates/voicen-whisper/tests/clips/speech-id-phrase.s16le");
/// Holds the whole 2.7 s clip: the real-time source plays it from the press.
const CLIP_HOLD: Duration = Duration::from_millis(3000);
const MODEL_VAR: &str = "VOICEN_SILERO_TEST_MODEL";

fn speech_clip() -> AudioBuffer {
    assert_eq!(SPEECH_CLIP.len() % 2, 0, "the clip is whole s16le samples");
    AudioBuffer::from_16k_mono(
        SPEECH_CLIP
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect(),
    )
}

/// The fetched model, which must exist.
fn fetched_model() -> PathBuf {
    let dir = std::env::var_os(MODEL_VAR)
        .unwrap_or_else(|| panic!("{MODEL_VAR} is not set: the CI fetch step must run first"));
    let path = PathBuf::from(dir).join(SILERO_MODEL.file_name);
    assert!(
        path.is_file(),
        "{MODEL_VAR} has no {}",
        SILERO_MODEL.file_name
    );
    path
}

/// A real copy of the fetched model cut to half its size (a corrupt file on disk), staged under
/// `dir`'s `vad/` folder; returns the resource directory to load from (`dir` itself).
fn truncated_model(dir: &TempDir) -> PathBuf {
    stage_model(dir.path(), &fetched_model());
    let path = dir.path().join("vad").join(SILERO_MODEL.file_name);
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("open the copy");
    file.set_len(SILERO_MODEL.size_bytes / 2).expect("truncate");
    dir.path().to_path_buf()
}

/// Stages `model` as the bundled layout under `resource_dir`: `<resource_dir>/vad/<model file
/// name>`, where the shell's loader looks (`voicen_core::vad::silero_model::bundled_path`).
fn stage_model(resource_dir: &Path, model: &Path) {
    let vad = resource_dir.join("vad");
    fs::create_dir_all(&vad).expect("create <resources>/vad");
    fs::copy(model, vad.join(SILERO_MODEL.file_name)).expect("stage the model");
}

/// The dictation half of the detector the shell's loader gives for `resource_dir`: the product's
/// one loader, `voicen_lib::vad::load_shared` (T-139), not `SileroDetector` directly (T-227,
/// T-102 r1#3). The model must be staged under `<resource_dir>/vad/` (see [`stage_model`]).
fn load(resource_dir: &Path) -> Result<Box<dyn SpeechDetector>, VadError> {
    voicen_lib::vad::load_shared(resource_dir).0
}

/// The ports of the T-006 test over the real clip and `detector`.
fn clip_ports(
    rig: &AppRig,
    engine: &Arc<TextEngine>,
    indicator: &Arc<FakeIndicator>,
    detector: Result<Box<dyn SpeechDetector>, VadError>,
) -> DictationPorts {
    DictationPorts {
        audio: Arc::new(RealtimeSource::from_buffer(&speech_clip())),
        clipboard: Arc::new(WinClipboard::new()),
        paster: Arc::new(WinPaster::new()),
        engine_factory: Some(engine_factory(engine)),
        builtin: None,
        indicator: indicator.clone(),
        credentials: Arc::clone(&rig.creds),
        hotkeys: Arc::clone(&rig.hotkeys),
        detector,
        temp_audio: Arc::new(voicen_core::platform::FakeTempAudioStore::new()),
        history: voicen_lib::dictation::HistorySink::Discard,
    }
}

fn recordings(indicator: &FakeIndicator) -> usize {
    shown(&indicator.overlays())
        .iter()
        .filter(|s| **s == Shown::Recording)
        .count()
}

/// One synthetic Ctrl+Alt+Space hold of [`CLIP_HOLD`], then waits until the log holds
/// `lines` dictation lines.
fn clip_hold(rig: &AppRig, indicator: &FakeIndicator, lines: usize) {
    let before = recordings(indicator);
    let mut keys = Keys::press(&HOTKEY_KEYS);
    assert!(
        eventually(|| recordings(indicator) > before),
        "no Recording within {HANG:?} of the injected Ctrl+Alt+Space: {:?}",
        indicator.overlays()
    );
    thread::sleep(CLIP_HOLD);
    keys.release(&[VK_SPACE, VK_CONTROL, VK_MENU]);
    assert!(
        eventually(|| dictation_lines(&rig.log_lines()).len() >= lines),
        "fewer than {lines} dictation lines {HANG:?} after the release: {:?}",
        rig.log_lines()
    );
}

fn warning_fallbacks(lines: &[String]) -> Vec<String> {
    headed(lines, "warning")
        .into_iter()
        .filter(|l| has_pair(l, "kind", "vad_fallback"))
        .collect()
}

#[test]
fn a_hold_with_the_loaded_silero_detector_logs_detector_silero_and_no_vad_fallback() {
    // T-102 Acceptance 2 (first half): real speech through the real wiring with the
    // detector the shell's loader gives (`vad::load_shared` on the fetched model)
    // ends with one `vad detector=silero` start line, one `dictation` line with
    // `detector=silero outcome=delivered`, and no `vad_fallback` of any kind.
    // Bite: the gate still built from `Err(Unavailable)` (detector=energy and a
    // vad_fallback), the port ignored, the start line missing or naming the wrong tag.
    let _serial = serial();
    assert_hotkey_free();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let resources = TempDir::new();
    stage_model(resources.path(), &fetched_model());
    let detector = load(resources.path());
    assert!(detector.is_ok(), "loading the fetched model failed");
    let _dictation = start_dictation(
        rig.app.handle(),
        clip_ports(&rig, &engine, &indicator, detector),
    )
    .expect("start_dictation");
    clip_hold(&rig, &indicator, 1);

    thread::sleep(SETTLE);
    let lines = rig.log_lines();
    let dictation = dictation_lines(&lines);
    assert_eq!(dictation.len(), 1, "dictation lines: {dictation:?}");
    for (key, value) in [("detector", "silero"), ("outcome", "delivered")] {
        assert!(
            has_pair(&dictation[0], key, value),
            "{key}={value}: {}",
            dictation[0]
        );
    }
    let start = headed(&lines, "vad");
    assert_eq!(start.len(), 1, "vad start lines: {start:?}");
    assert!(has_pair(&start[0], "detector", "silero"), "{}", start[0]);
    let fallbacks: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("vad_fallback"))
        .collect();
    assert!(
        fallbacks.is_empty(),
        "vad_fallback in the log: {fallbacks:?}"
    );
    assert_eq!(engine.calls(), 1, "engine calls");
}

#[test]
fn a_truncated_model_falls_back_to_energy_with_one_vad_fallback_over_two_holds() {
    // T-102 Acceptance 2 (failure half) and invariant 2: a real, truncated copy of the
    // model makes the loader give `Err(Unavailable)`; the app still starts, `vad
    // detector=energy` is the start line, both holds are decided by the energy detector
    // (`detector=energy outcome=delivered`) and exactly one `warning kind=vad_fallback`
    // is written over the two (the first decision only).
    // Bite: a load that panics or aborts, a fallback warning per decision (two), none at
    // all, a start line naming silero, the second hold refused after the first fallback.
    let _serial = serial();
    assert_hotkey_free();
    let window = TestWindow::open(Shape::TopLevel);
    window.front();
    let rig = AppRig::new(EngineKind::Api);
    let engine = TextEngine::new(TRANSCRIPT);
    let indicator = Arc::new(FakeIndicator::new());
    let models = TempDir::new();
    let detector = load(&truncated_model(&models));
    assert!(
        matches!(detector, Err(VadError::Unavailable)),
        "a truncated model must be Err(Unavailable)"
    );
    let _dictation = start_dictation(
        rig.app.handle(),
        clip_ports(&rig, &engine, &indicator, detector),
    )
    .expect("start_dictation");
    clip_hold(&rig, &indicator, 1);
    clip_hold(&rig, &indicator, 2);

    thread::sleep(SETTLE);
    let lines = rig.log_lines();
    let dictation = dictation_lines(&lines);
    assert_eq!(dictation.len(), 2, "dictation lines: {dictation:?}");
    for line in &dictation {
        for (key, value) in [("detector", "energy"), ("outcome", "delivered")] {
            assert!(has_pair(line, key, value), "{key}={value}: {line}");
        }
    }
    let start = headed(&lines, "vad");
    assert_eq!(start.len(), 1, "vad start lines: {start:?}");
    assert!(has_pair(&start[0], "detector", "energy"), "{}", start[0]);
    let fallbacks = warning_fallbacks(&lines);
    assert_eq!(
        fallbacks.len(),
        1,
        "vad_fallback warnings over two holds: {fallbacks:?}"
    );
    assert_eq!(engine.calls(), 2, "engine calls: the app kept running");
    let _session = rig.session();
}

#[test]
fn the_silero_model_loads_from_a_non_ascii_directory() {
    // T-102 re-check finding: %LOCALAPPDATA% under a Cyrillic user name. whisper.cpp
    // opens the VAD model through a UTF-8 to wide conversion; a failure would be silent
    // (energy with one warning), so the load itself is checked: the detector is
    // `silero`, and it decides real speech as speech.
    // Bite: a load that rejects or lossily rewrites a non-ASCII path (Err(Unavailable)).
    let dir = TempDir::new();
    let resources = dir.path().join("Пользователь").join("Voicen");
    stage_model(&resources, &fetched_model());
    let detector = match load(&resources) {
        Ok(d) => d,
        Err(e) => panic!("loading from a Cyrillic-named directory failed: {e:?}"),
    };
    assert_eq!(detector.name(), "silero");
    assert_eq!(detector.contains_speech(&speech_clip()), Ok(true));
}
