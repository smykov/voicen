//! T-147: the mock OpenAI-compatible transcription server and the engine-settings save that
//! `call_chain.rs` (T-139) and `call_ipc.rs` (T-147) share, moved here from `call_chain.rs`
//! unchanged in behaviour (decisions #298). Windows CI only.
//!
//! The including test crate declares `mod call_shell_support;`, `mod loopback_support;` and
//! `mod timing_support;` too (this module reaches them as `crate::..`). A raw-TCP answer on the
//! shared stoppable [`crate::loopback_support::LoopbackServer`]: no new dependency (T-175).
//! [`Mock::held`] reads each request, records it, and answers only after
//! [`Mock::release`] (or when the mock is dropped): a pass that is "cut while transcribing" has
//! its request in flight against it.
#![allow(dead_code)]

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::json;
use voicen_core::secrets::{KeyEdit, KeyEdits, Secret as KeyText};
use voicen_core::settings::service::{SaveOutcome, SaveRequest};
use voicen_core::settings::EngineKind;

use crate::call_shell_support::CallRig;
use crate::loopback_support::LoopbackServer;
use crate::timing_support;

/// The fake key and model the pass must use: nothing else of the settings carries them.
pub const KEY: &str = "fake-chain-key-t139";
pub const MODEL: &str = "whisper-test-t139";

/// Where the local server engine points: a loopback port no test serves. A pass that read
/// `local_server.base_url` instead of `api.base_url` would reach nothing the mock records.
pub const LOCAL_SERVER_URL: &str = "http://127.0.0.1:9/v1";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One request the mock read.
#[derive(Debug, Clone)]
pub struct Seen {
    /// `POST /v1/audio/transcriptions HTTP/1.1`.
    pub request_line: String,
    pub authorization: Option<String>,
    pub body: Vec<u8>,
}

/// A loopback server over raw TCP: every connection is read (head plus `Content-Length` body),
/// recorded and answered with `status`; a `200` carries a timed transcription of one line.
/// Runs on the shared [`LoopbackServer`], so it stops when dropped (T-175).
pub struct Mock {
    server: LoopbackServer,
    seen: Arc<Mutex<Vec<Seen>>>,
    open: Arc<AtomicBool>,
}

impl Mock {
    pub fn start(status: u16) -> Mock {
        Mock::start_gated(status, true)
    }

    /// A mock that records every request at once and answers none until [`release`](Self::release).
    pub fn held(status: u16) -> Mock {
        Mock::start_gated(status, false)
    }

    /// A mock on the fixed loopback `port` is not offered: the port is free per run.
    fn start_gated(status: u16, open: bool) -> Mock {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(AtomicBool::new(open));
        let record = Arc::clone(&seen);
        let wait_on = Arc::clone(&gate);
        let server = LoopbackServer::start(move |mut stream| {
            if let Ok(request) = read_request(&mut stream) {
                lock(&record).push(request);
                // The gate is a positive wait bounded by the hang bound.
                timing_support::eventually(|| wait_on.load(Ordering::SeqCst));
                let _ = reply(stream, status);
            }
        });
        Mock {
            server,
            seen,
            open: gate,
        }
    }

    /// Lets every held request, and every later one, be answered.
    pub fn release(&self) {
        self.open.store(true, Ordering::SeqCst);
    }

    /// What the settings store: `http://127.0.0.1:<port>/v1`.
    pub fn base_url(&self) -> String {
        format!("http://{}/v1", self.server.addr())
    }

    pub fn requests(&self) -> Vec<Seen> {
        lock(&self.seen).clone()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        // A connection thread parked on the gate must not outlive the test.
        self.open.store(true, Ordering::SeqCst);
    }
}

/// Reads one request: the head and the `Content-Length` body.
fn read_request(s: &mut TcpStream) -> io::Result<Seen> {
    s.set_read_timeout(Some(timing_support::HANG))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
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
    Ok(Seen {
        request_line,
        authorization,
        body,
    })
}

/// Answers with `status`; a `200` carries a timed transcription of one line.
fn reply(mut s: TcpStream, status: u16) -> io::Result<()> {
    let reply = if status == 200 {
        json!({
            "task": "transcribe",
            "language": "english",
            "duration": 1.0,
            "text": "hello",
            "segments": [{"id": 0, "start": 0.0, "end": 1.0, "text": "hello"}]
        })
    } else {
        json!({"error": {"message": "refused by the T-139 mock"}})
    }
    .to_string();
    let phrase = if status == 200 { "OK" } else { "Refused" };
    write!(
        s,
        "HTTP/1.1 {status} {phrase}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )?;
    s.flush()
}

/// Saves the engine settings with the mock as the API, and the key through the service's own
/// store. The dictation engine is the local server, not the API: the pass must not depend on
/// the dictation engine choice (FR-022). Round 2 (T-139): the first version chose
/// `BuiltinLocal`, which the service refuses with no downloaded model (`engine.builtin_local
/// .model_id` `model_not_downloaded`), so every chain test ended at this premise.
pub fn save_api(rig: &CallRig, mock: &Mock, key: bool) {
    save_api_at(rig, &mock.base_url(), key);
}

/// [`save_api`] with the API base URL given as text (a child process gets the parent's mock
/// URL through its environment).
pub fn save_api_at(rig: &CallRig, base_url: &str, key: bool) {
    let mut settings = (*rig.service.snapshot()).clone();
    settings.engine = EngineKind::LocalServer;
    settings.local_server.base_url = LOCAL_SERVER_URL.to_string();
    settings.api.base_url = base_url.to_string();
    settings.api.model = MODEL.to_string();
    let keys = KeyEdits {
        transcription_api: if key {
            KeyEdit::Replace(KeyText::new(KEY))
        } else {
            KeyEdit::Untouched
        },
        ..KeyEdits::default()
    };
    match rig.service.save(SaveRequest {
        settings,
        keys,
        click_through: None,
    }) {
        SaveOutcome::Saved { .. } => {}
        other => panic!("premise: saving the engine settings is refused: {other:?}"),
    }
}
