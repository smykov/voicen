//! T-040: the OpenAI-compatible transcription client against a mock server
//! (contracts/openai-transcription.md "Test oracle"; T-040 Investigation (5)).
//!
//! wiremock serves on its own thread and runtime; the engine is called on a plain
//! std thread, because the blocking reqwest client panics inside a tokio runtime
//! context (T-001 Investigation (e)). Fake data only: 127.0.0.1, the RFC 6761
//! reserved TLD (through `common::os_answer`), `sk-test-SECRET`.

mod common;
#[path = "common/mock_http.rs"]
mod mock_http;
/// The checks of `common::os_answer::OsAnswer::refused()`, in each binary that takes it
/// (T-047).
#[path = "common/refused_addr_tests.rs"]
mod refused_addr_tests;

use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use common::deadlines::{
    held_lookup_api, held_lookup_total_below_connect, short_api_total, stall_mid_body_api_total,
    SHORT_LIMIT, STALL_LIMIT,
};
use common::held::{returns_while_held, Held};
use common::os_answer::{in_time, OsAnswer, Unanswered, OS_ANSWER_BUDGET};
use common::timing::{at_least, late_answer, measure, Took, M};
use serde_json::json;
use voicen_core::audio::{wav, AudioBuffer};
use voicen_core::call::events::FailReason;
use voicen_core::call::transcript::EngineSegment;
use voicen_core::engine::lookup::{install, FixedLookup};
use voicen_core::engine::openai::{OpenAiCompatibleEngine, ResponseShape, Timed, TimedFailure};
use voicen_core::engine::{engine_for, Engine, TranscribeRequest};
use voicen_core::failure::{FailureReason, TimeoutOrigin};
use voicen_core::i18n::{text, UiLanguage};
use voicen_core::secrets::{FakeCredentialStore, KeySlot, Secret};
use voicen_core::settings::url::check_base_url;
use voicen_core::settings::{defaults, EngineKind, LangCode};
use voicen_core::timeouts::Timeouts;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-test-SECRET";
const QUERY_SECRET: &str = "SECRETQ";
const TRANSCRIPT: &str = "TRANSCRIPT-MARKER";
const MIB: usize = 1024 * 1024;

// ---- helpers ------------------------------------------------------------------

/// 100 ms of a 16 kHz sawtooth.
fn audio() -> AudioBuffer {
    AudioBuffer::from_16k_mono((0..1600).map(|i| ((i % 64) as i16 - 32) * 512).collect())
}

/// The whole-request limit of the cases that expect an answer and whose deadline is
/// not the subject (`no_failure_contains_query_key_or_transcript`'s http cases but
/// the delayed one; T-111).
fn in_time_total() -> Duration {
    in_time().api_transcription
}

/// How long `partial_body_server` waits for the request head before it gives up: a
/// test-owned deadline (T-111: the same kind as the in-time limits).
const SERVER_READ_TIMEOUT: Duration = OS_ANSWER_BUDGET;

/// The server's answer of the short timeout legs (`common::deadlines::short_api_total`),
/// and how long the server of the mid-body stall
/// (`common::deadlines::stall_mid_body_api_total`) holds the body back.
const SHORT_LATE_ANSWER: Duration = late_answer(SHORT_LIMIT);
const STALL_HOLD: Duration = late_answer(STALL_LIMIT);

#[test]
fn timeout_legs_answer_at_least_m_after_their_deadline() {
    // T-111 review 1 #2, a value pin: kind (1) of the invariant. Bite: the old answer
    // at 5 s, the old stall of 4 s.
    assert!(SHORT_LATE_ANSWER >= SHORT_LIMIT + M, "answer");
    assert!(STALL_HOLD >= STALL_LIMIT + M, "stall");
}

#[test]
fn in_time_deadlines_of_this_file_are_at_the_budget_scale() {
    // T-111: a loopback connect cannot be delayed, so the connect limit of the
    // helper is pinned by its value (the in-time connect, the budget); the
    // in-time total of the http cases and the partial-body server's read timeout
    // (a test-owned deadline: the request must reach it in time) are twice / once
    // the budget. Bite: the old 2 s connect, the 5 s totals, the 5 s server read.
    assert_eq!(in_time().connect, OS_ANSWER_BUDGET, "helper connect");
    assert_eq!(
        short_api_total().connect,
        OS_ANSWER_BUDGET,
        "short total connect"
    );
    assert_eq!(
        stall_mid_body_api_total().connect,
        OS_ANSWER_BUDGET,
        "stall total connect"
    );
    assert_eq!(in_time_total(), 2 * OS_ANSWER_BUDGET, "http cases total");
    assert!(
        SERVER_READ_TIMEOUT >= OS_ANSWER_BUDGET,
        "partial_body_server read timeout {SERVER_READ_TIMEOUT:?}"
    );
}

#[tokio::test]
async fn the_helper_total_survives_an_answer_stalled_past_its_old_margin() {
    // T-111: the helper's whole-request limit is an in-time one, so an answer 5.5 s
    // late (past the old 5 s total) is still delivered. Bite: the helper's total
    // left at 5 s (Timeout).
    let server =
        server_with(ok_text("late but in time").set_delay(Duration::from_millis(5500))).await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Ok("late but in time".to_string()));
}

fn req(language: Option<&str>) -> TranscribeRequest {
    TranscribeRequest {
        language: language.map(str::to_string),
        timeouts: in_time(),
    }
}

/// A request for an OS-answer case: the case's deadlines, which let the OS answer
/// itself (a refusal, ~2.17 s on Windows; a failed lookup, ~20 s when a resolver
/// answer is lost) end the connect (T-048, T-078, T-080 I1).
fn req_os_answer(case: &OsAnswer) -> TranscribeRequest {
    TranscribeRequest {
        language: None,
        timeouts: case.timeouts,
    }
}

/// A request under the named deadlines `t` (`common::deadlines`).
fn req_with(t: Timeouts) -> TranscribeRequest {
    TranscribeRequest {
        language: None,
        timeouts: t,
    }
}

fn api_engine(base: &str, key: Option<&str>) -> Box<OpenAiCompatibleEngine> {
    let base =
        check_base_url(base).unwrap_or_else(|e| panic!("test base URL {base:?} refused: {e:?}"));
    Box::new(OpenAiCompatibleEngine::new(
        base,
        Some("whisper-1".to_string()),
        key.map(Secret::new),
    ))
}

/// `transcribe` on a plain std thread (no runtime context there).
fn transcribe<E: Engine + ?Sized + 'static>(
    engine: Box<E>,
    req: TranscribeRequest,
) -> Result<String, FailureReason> {
    std::thread::spawn(move || engine.transcribe(&audio(), &req))
        .join()
        .expect("transcribe must not panic")
}

async fn server_with(response: ResponseTemplate) -> MockServer {
    let server = mock_http::start().await;
    Mock::given(any())
        .respond_with(response)
        .mount(&server)
        .await;
    server
}

fn ok_text(text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "text": text }))
}

async fn only_request(server: &MockServer) -> wiremock::Request {
    let mut requests = server
        .received_requests()
        .await
        .expect("request recording is on");
    assert_eq!(requests.len(), 1, "exactly one request (no retries)");
    requests.remove(0)
}

fn header<'a>(r: &'a wiremock::Request, name: &str) -> Option<&'a str> {
    r.headers.get(name).and_then(|v| v.to_str().ok())
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

#[derive(Debug)]
struct Part {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

fn disposition_param(disposition: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    disposition
        .split(';')
        .map(str::trim)
        .find_map(|p| p.strip_prefix(prefix.as_str()))
        .map(|v| v.trim_matches('"').to_string())
}

/// The parts of a `multipart/form-data` request body (RFC 7578), in order.
fn multipart(r: &wiremock::Request) -> Vec<Part> {
    let content_type = header(r, "content-type").expect("Content-Type header");
    assert!(
        content_type.starts_with("multipart/form-data"),
        "Content-Type {content_type}"
    );
    let boundary = content_type
        .split(';')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("boundary="))
        .expect("multipart boundary")
        .trim_matches('"');
    let delim = format!("--{boundary}").into_bytes();
    let next_delim = [b"\r\n".as_slice(), delim.as_slice()].concat();
    let body = &r.body;
    let mut parts = Vec::new();
    let mut pos = find(body, &delim, 0).expect("first boundary");
    loop {
        let after = pos + delim.len();
        if body.get(after..after + 2) == Some(b"--".as_slice()) {
            break;
        }
        let head_start = after + 2;
        let head_end = find(body, b"\r\n\r\n", head_start).expect("end of part headers");
        let head =
            std::str::from_utf8(&body[head_start..head_end]).expect("part headers are UTF-8");
        let content_end = find(body, &next_delim, head_end + 4).expect("next boundary");
        let mut part = Part {
            name: String::new(),
            filename: None,
            content_type: None,
            body: body[head_end + 4..content_end].to_vec(),
        };
        for line in head.split("\r\n") {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            match k.trim().to_ascii_lowercase().as_str() {
                "content-disposition" => {
                    part.name = disposition_param(v, "name").unwrap_or_default();
                    part.filename = disposition_param(v, "filename");
                }
                "content-type" => part.content_type = Some(v.trim().to_string()),
                _ => {}
            }
        }
        parts.push(part);
        pos = content_end + 2;
    }
    parts
}

fn part<'a>(parts: &'a [Part], name: &str) -> Option<&'a Part> {
    parts.iter().find(|p| p.name == name)
}

fn part_text(parts: &[Part], name: &str) -> Option<String> {
    part(parts, name).map(|p| String::from_utf8_lossy(&p.body).into_owned())
}

/// A 2xx body `{"text":"aaa…"}` of exactly `total` bytes.
fn text_body_of_len(total: usize) -> (Vec<u8>, String) {
    let prefix = b"{\"text\":\"";
    let suffix = b"\"}";
    let text = "a".repeat(total - prefix.len() - suffix.len());
    let body = [prefix.as_slice(), text.as_bytes(), suffix.as_slice()].concat();
    assert_eq!(body.len(), total);
    (body, text)
}

/// Reads one HTTP request (headers + Content-Length or chunked body).
fn read_request(s: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        let Some(head_end) = find(&buf, b"\r\n\r\n", 0) else {
            continue;
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok());
        match length {
            Some(len) if buf.len() >= head_end + 4 + len => return,
            None if buf.ends_with(b"0\r\n\r\n") => return,
            _ => {}
        }
    }
}

/// One-shot raw HTTP server: reads the request, sends `200` with
/// `Content-Length: 100` and only part of the body (containing the transcript
/// marker), then holds the connection for `hold` and closes it (FIN). Returns the
/// base URL (with the secret query). The thread is not joined: with an engine that
/// never connects it just waits in `accept`.
fn partial_body_server(hold: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        let Ok((mut s, _)) = listener.accept() else {
            return;
        };
        let _ = s.set_read_timeout(Some(SERVER_READ_TIMEOUT));
        read_request(&mut s);
        let head =
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n";
        let _ = s.write_all(format!("{head}{{\"text\":\"{TRANSCRIPT}").as_bytes());
        let _ = s.flush();
        std::thread::sleep(hold);
        let _ = s.shutdown(Shutdown::Both);
    });
    format!("http://{addr}/v1?api-version={QUERY_SECRET}")
}

// ---- Acceptance 1: request shape --------------------------------------------

#[tokio::test]
async fn request_is_multipart_with_file_model_language_and_bearer() {
    // Contract "Request". Bite: wrong path, no Bearer, file not the WAV of the
    // buffer (raw PCM, another name or type), a missing model/language/
    // response_format part, a JSON body instead of multipart, a second request.
    let server = server_with(ok_text("hello world")).await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(Some("de")),
    );
    assert_eq!(got, Ok("hello world".to_string()));

    let r = only_request(&server).await;
    assert_eq!(r.method.as_str(), "POST");
    assert_eq!(r.url.path(), "/v1/audio/transcriptions");
    assert_eq!(r.url.query(), None);
    assert_eq!(header(&r, "authorization"), Some("Bearer sk-test-SECRET"));

    let parts = multipart(&r);
    let mut names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["file", "language", "model", "response_format"]);

    let file = part(&parts, "file").expect("file part");
    assert_eq!(file.filename.as_deref(), Some("audio.wav"));
    assert_eq!(file.content_type.as_deref(), Some("audio/wav"));
    assert!(
        file.body == wav::encode(&audio()),
        "file part is not wav::encode(&buffer)"
    );
    assert_eq!(part_text(&parts, "model").as_deref(), Some("whisper-1"));
    assert_eq!(part_text(&parts, "language").as_deref(), Some("de"));
    assert_eq!(
        part_text(&parts, "response_format").as_deref(),
        Some("json")
    );
}

#[tokio::test]
async fn auto_language_omits_language_part() {
    // language = auto -> no `language` part at all (not an empty one, not "auto").
    let server = server_with(ok_text("hello")).await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Ok("hello".to_string()));
    let parts = multipart(&only_request(&server).await);
    assert!(
        part(&parts, "language").is_none(),
        "language part sent for auto: {:?}",
        part_text(&parts, "language")
    );
    assert!(part(&parts, "file").is_some() && part(&parts, "model").is_some());
}

#[tokio::test]
async fn no_key_sends_no_authorization_header() {
    // NFR-04 / contract: no key stored -> no Authorization header (not
    // "Bearer " with an empty key).
    let server = server_with(ok_text("hello")).await;
    let got = transcribe(api_engine(&format!("{}/v1", server.uri()), None), req(None));
    assert_eq!(got, Ok("hello".to_string()));
    let r = only_request(&server).await;
    assert_eq!(header(&r, "authorization"), None);
}

#[tokio::test]
async fn base_url_with_query_keeps_query_and_gets_path() {
    // Decision #27(2): `?api-version=…` stays, the path is appended before it.
    // Bite: string concatenation (path inside the query) or `Url::join`.
    let server = server_with(ok_text("hello")).await;
    let base = format!("{}/v1?api-version=2024-06-01", server.uri());
    let got = transcribe(api_engine(&base, Some(KEY)), req(None));
    assert_eq!(got, Ok("hello".to_string()));
    let r = only_request(&server).await;
    assert_eq!(r.url.path(), "/v1/audio/transcriptions");
    assert_eq!(r.url.query(), Some("api-version=2024-06-01"));
}

#[tokio::test]
async fn trailing_slash_base_url_gives_same_path() {
    // `…/v1`, `…/v1/` and `…/v1//` (stored as `…/v1/`) all post to
    // `/v1/audio/transcriptions`; a root base posts to `/audio/transcriptions`.
    // Bite: no pop_if_empty (`/v1//audio/…`).
    for (suffix, path) in [
        ("/v1", "/v1/audio/transcriptions"),
        ("/v1/", "/v1/audio/transcriptions"),
        ("/v1//", "/v1/audio/transcriptions"),
        ("", "/audio/transcriptions"),
        ("/", "/audio/transcriptions"),
    ] {
        let server = server_with(ok_text("hello")).await;
        let got = transcribe(
            api_engine(&format!("{}{suffix}", server.uri()), Some(KEY)),
            req(None),
        );
        assert_eq!(got, Ok("hello".to_string()), "{suffix:?}");
        assert_eq!(only_request(&server).await.url.path(), path, "{suffix:?}");
    }
}

#[tokio::test]
async fn full_endpoint_url_is_requested_as_is() {
    // T-072, decision #96: an API base URL that already ends in
    // `/audio/transcriptions` (trailing `/` or not, any ASCII case, with a query)
    // is requested as is: exactly one POST at that path, nothing appended, the
    // query kept, the text delivered. Bite: the unconditional append
    // (`…/audio/transcriptions/audio/transcriptions`), an exact-case match (the
    // mixed-case row doubles), a dropped query, the trailing `/` sent.
    for (suffix, path, query) in [
        ("/v1/audio/transcriptions", "/v1/audio/transcriptions", None),
        (
            "/v1/audio/transcriptions/",
            "/v1/audio/transcriptions",
            None,
        ),
        (
            "/v1/audio/transcriptions//",
            "/v1/audio/transcriptions",
            None,
        ),
        (
            "/v1/audio/transcriptions?api-version=2024-06-01",
            "/v1/audio/transcriptions",
            Some("api-version=2024-06-01"),
        ),
        ("/audio/transcriptions", "/audio/transcriptions", None),
        ("/v1/Audio/Transcriptions", "/v1/Audio/Transcriptions", None),
    ] {
        let server = server_with(ok_text("hello")).await;
        let got = transcribe(
            api_engine(&format!("{}{suffix}", server.uri()), Some(KEY)),
            req(None),
        );
        assert_eq!(got, Ok("hello".to_string()), "{suffix:?}");
        let r = only_request(&server).await;
        assert_eq!(r.method.as_str(), "POST", "{suffix:?}");
        assert_eq!(r.url.path(), path, "{suffix:?}");
        assert_eq!(r.url.query(), query, "{suffix:?}");
    }
}

#[tokio::test]
async fn text_is_trimmed_and_blank_text_is_ok_empty() {
    // Contract "Response": leading/trailing whitespace trimmed, inner kept; empty
    // or whitespace-only text is Ok("") (the pipeline's NoSpeech), not an error;
    // extra response fields (verbose servers) are ignored.
    // Bite: no trim, blank text as UnexpectedResponse, deny_unknown_fields.
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({ "text": "  hello  world \n" }), "hello  world"),
        (json!({ "text": "hello" }), "hello"),
        (json!({ "text": "   \n\t" }), ""),
        (json!({ "text": "" }), ""),
        (
            json!({ "text": " hi ", "language": "en", "duration": 1.25, "x_groq": { "id": "req_x" } }),
            "hi",
        ),
    ];
    for (body, expected) in cases {
        let server = server_with(ResponseTemplate::new(200).set_body_json(&body)).await;
        let got = transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
        );
        assert_eq!(got, Ok(expected.to_string()), "{body}");
    }
}

#[tokio::test]
async fn engine_for_api_settings_sends_stored_key_and_model() {
    // The factory's engine uses the stored key, the settings' model and base URL.
    // Bite: engine_for dropping the key it read, or using the default model.
    let server = server_with(ok_text("hi")).await;
    let mut settings = defaults(None);
    settings.engine = EngineKind::Api;
    settings.api.base_url = format!("{}/v1", server.uri());
    settings.api.model = "whisper-large-v3-turbo".to_string();
    let creds = FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY);
    let engine = match engine_for(&settings, &creds, None) {
        Ok(engine) => engine,
        Err(e) => panic!("API engine expected, got {e:?}"),
    };
    assert_eq!(transcribe(engine, req(Some("ru"))), Ok("hi".to_string()));
    let r = only_request(&server).await;
    assert_eq!(r.url.path(), "/v1/audio/transcriptions");
    assert_eq!(header(&r, "authorization"), Some("Bearer sk-test-SECRET"));
    let parts = multipart(&r);
    assert_eq!(
        part_text(&parts, "model").as_deref(),
        Some("whisper-large-v3-turbo")
    );
    assert_eq!(part_text(&parts, "language").as_deref(), Some("ru"));
}

/// An API-engine factory run against `server` with `model` as stored (a hand-edited
/// settings file bypasses the save-time trim), and the one request it sent.
async fn api_request_for_model(model: &str) -> Vec<Part> {
    let server = server_with(ok_text("hi")).await;
    let mut settings = defaults(None);
    settings.engine = EngineKind::Api;
    settings.api.base_url = format!("{}/v1", server.uri());
    settings.api.model = model.to_string();
    let creds = FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY);
    let engine = match engine_for(&settings, &creds, None) {
        Ok(engine) => engine,
        Err(e) => panic!("API engine expected, got {e:?}"),
    };
    assert_eq!(transcribe(engine, req(None)), Ok("hi".to_string()));
    multipart(&only_request(&server).await)
}

#[tokio::test]
async fn api_whitespace_only_model_omits_model_part() {
    // T-169: a whitespace-only API model counts as unset, as for the local server
    // (tests/local_server.rs). Bite: the API arm of engine_for sending the raw text
    // (" \t "), or treating only the exact empty string as unset.
    let parts = api_request_for_model(" \t ").await;
    assert_eq!(
        part_text(&parts, "model"),
        None,
        "model part sent for an unset model"
    );
}

#[tokio::test]
async fn api_set_model_is_sent_trimmed() {
    // T-169: a set API model is sent trimmed. Bite: the stored text sent with its
    // spaces, or the model dropped altogether.
    let parts = api_request_for_model(" whisper-test ").await;
    assert_eq!(part_text(&parts, "model").as_deref(), Some("whisper-test"));
}

// ---- Acceptance 3: failure branch -------------------------------------------

#[tokio::test]
async fn status_401_and_403_are_invalid_api_key() {
    // Bite: 403 as ServerError, or the error body parsed for `text`.
    for status in [401u16, 403] {
        let server = server_with(
            ResponseTemplate::new(status)
                .set_body_json(json!({ "text": TRANSCRIPT, "error": KEY })),
        )
        .await;
        let got = transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
        );
        assert_eq!(got, Err(FailureReason::InvalidApiKey), "{status}");
        only_request(&server).await;
    }
}

#[tokio::test]
async fn other_status_is_server_error() {
    // Any other non-2xx -> ServerError{status}, one request, no retry (spec edge
    // case). Bite: a retry on 429/5xx, a status mapped to UnexpectedResponse, a
    // body with `text` accepted on an error status.
    for status in [400u16, 404, 413, 429, 500, 503] {
        let server =
            server_with(ResponseTemplate::new(status).set_body_json(json!({ "text": TRANSCRIPT })))
                .await;
        let got = transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
        );
        assert_eq!(got, Err(FailureReason::ServerError { status }), "{status}");
        only_request(&server).await;
    }
}

#[tokio::test]
async fn cross_origin_307_is_refused_and_nothing_reaches_the_target() {
    // T-186 acceptance 2: a 307 to another origin (127.0.0.1, another port) is not
    // followed, so the audio is not re-sent; the 3xx is a classified
    // ServerError{307} (nothing of the Location kept). Bite: reqwest's default
    // redirect policy on `engine::http::client` (the target gets the audio and its
    // text is the result).
    let target = server_with(ok_text(TRANSCRIPT)).await;
    let origin = server_with(ResponseTemplate::new(307).insert_header(
        "location",
        format!("{}/v1/audio/transcriptions", target.uri()),
    ))
    .await;
    let got = transcribe(
        api_engine(&format!("{}/v1", origin.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Err(FailureReason::ServerError { status: 307 }));
    let first = only_request(&origin).await;
    assert_eq!(
        header(&first, "authorization"),
        Some("Bearer sk-test-SECRET")
    );
    let reached = target.received_requests().await.expect("recording is on");
    assert_eq!(
        reached.len(),
        0,
        "the refused redirect still sent a request"
    );
}

#[tokio::test]
async fn same_origin_307_is_followed_with_body_and_key() {
    // T-186 acceptance 3 (green pin): path A answers 307 to path B on the same
    // server; B's request keeps the multipart audio and Authorization, and B's
    // text is the result. Bite: Policy::none() on the shared client, an origin
    // comparison that includes the path, a policy that stops every redirect.
    use wiremock::matchers::path;
    let server = mock_http::start().await;
    Mock::given(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/moved/here"))
        .mount(&server)
        .await;
    Mock::given(path("/moved/here"))
        .respond_with(ok_text("from B"))
        .mount(&server)
        .await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Ok("from B".to_string()));

    let all = server.received_requests().await.expect("recording is on");
    assert_eq!(all.len(), 2, "A then B");
    let b = &all[1];
    assert_eq!(b.url.path(), "/moved/here");
    assert_eq!(b.method.as_str(), "POST");
    assert_eq!(header(b, "authorization"), Some("Bearer sk-test-SECRET"));
    let parts = multipart(b);
    let file = part(&parts, "file").expect("file part on the followed request");
    assert!(file.body == wav::encode(&audio()), "audio not re-sent to B");
}

#[tokio::test]
async fn followed_redirect_carries_no_referer() {
    // T-186 hardening (`engine::http::client` doc: "No `Referer` is sent"): the
    // followed request must not carry the configured base URL (path and query, which
    // may hold a URL secret) as `Referer`. Bite: dropping `.referer(false)` from
    // `client()` (reqwest's default sends the previous URL as Referer).
    use wiremock::matchers::path;
    let server = mock_http::start().await;
    Mock::given(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/moved/here"))
        .mount(&server)
        .await;
    Mock::given(path("/moved/here"))
        .respond_with(ok_text("from B"))
        .mount(&server)
        .await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Ok("from B".to_string()));
    let all = server.received_requests().await.expect("recording is on");
    assert_eq!(all.len(), 2, "A then B");
    for r in &all {
        assert_eq!(
            header(r, "referer"),
            None,
            "Referer sent to {}",
            r.url.path()
        );
    }
}

#[tokio::test]
async fn cross_origin_307_on_the_second_hop_is_refused_and_nothing_reaches_the_target() {
    // T-186 invariant and acceptance 2, on a later hop of a chain: a same-origin 307
    // is followed, then a 307 from there to another origin is refused, so the audio
    // is not re-sent. Characterization: the policy holds this today. Bite: mutant
    // 12, the origin check skipped from the second hop on (the target gets the audio
    // and its text is the result).
    use wiremock::matchers::path;
    let target = server_with(ok_text(TRANSCRIPT)).await;
    let origin = mock_http::start().await;
    Mock::given(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/moved/here"))
        .mount(&origin)
        .await;
    Mock::given(path("/moved/here"))
        .respond_with(ResponseTemplate::new(307).insert_header(
            "location",
            format!("{}/v1/audio/transcriptions", target.uri()),
        ))
        .mount(&origin)
        .await;
    let got = transcribe(
        api_engine(&format!("{}/v1", origin.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Err(FailureReason::ServerError { status: 307 }));
    let all = origin.received_requests().await.expect("recording is on");
    assert_eq!(all.len(), 2, "A then the same-origin hop");
    assert_eq!(all[1].url.path(), "/moved/here");
    let reached = target.received_requests().await.expect("recording is on");
    assert_eq!(
        reached.len(),
        0,
        "the refused redirect still sent a request"
    );
}

#[tokio::test]
async fn same_origin_redirect_loop_stops_at_the_hop_limit() {
    // T-186 approach: a followed same-origin redirect keeps reqwest's default
    // 10-hop limit, so a redirect loop ends fast as a classified failure
    // (TooManyRedirects -> UnexpectedResponse) after exactly 11 requests (the first
    // plus 10 followed hops), not at the
    // whole-request deadline. Bite: `attempt.follow()` instead of delegating to
    // `Policy::default().redirect(attempt)` (the loop runs until the 5 s deadline:
    // Timeout, and far more requests).
    use wiremock::matchers::path;
    let server = mock_http::start().await;
    Mock::given(path("/v1/audio/transcriptions"))
        .respond_with(
            ResponseTemplate::new(307).insert_header("location", "/v1/audio/transcriptions"),
        )
        .mount(&server)
        .await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Err(FailureReason::UnexpectedResponse));
    let all = server.received_requests().await.expect("recording is on");
    assert_eq!(all.len(), 11, "the first request plus the 10-hop limit");
}

#[tokio::test]
async fn delay_past_ms_timeout_is_timeout() {
    // FR-24: the whole-request duration comes from the request's Timeouts.
    // An answer M after a 300 ms limit is Timeout, well before the answer.
    // Bite: the client's 30 s default or the production defaults used instead of
    // req.timeouts (the call then succeeds at the late answer), or a timeout mapped to
    // CannotReach.
    let server = server_with(ok_text("late").set_delay(SHORT_LATE_ANSWER)).await;
    // No upper bound (T-080 I2): a longer wrong limit lets the late answer through
    // as Ok, which the Timeout assertion catches.
    let t = short_api_total();
    let total = t.api_transcription;
    let (got, took) = measure(|| {
        transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req_with(t),
        )
    });
    assert_eq!(
        got,
        Err(FailureReason::Timeout {
            origin: TimeoutOrigin::Server
        })
    );
    at_least(took, total);
}

#[tokio::test]
async fn an_api_timeout_still_shows_the_server_did_not_answer_in_time() {
    // T-106 failure branch (decision #147): only the built-in engine's timeout
    // gets `failure.local_timeout`; an API timeout keeps `failure.timeout`, code
    // "Timeout", and the server text in en and ru (contracts/messages.md, spelled
    // here). Bite: every Timeout mapped to the new local text, or `classify`
    // building the built-in timeout.
    let server = server_with(ok_text("late").set_delay(SHORT_LATE_ANSWER)).await;
    let reason = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req_with(short_api_total()),
    )
    .expect_err("past the deadline");
    assert_eq!(reason.code(), "Timeout");
    assert_eq!(
        serde_json::to_value(reason.message_id()).expect("id serializes"),
        json!("failure.timeout")
    );
    assert_eq!(
        text(UiLanguage::En, reason.message_id(), &[]),
        "The server did not answer in time"
    );
    assert_eq!(
        text(UiLanguage::Ru, reason.message_id(), &[]),
        "Сервер не ответил вовремя"
    );
}

#[test]
fn refused_loopback_port_is_cannot_reach_host_port() {
    // Connection refused -> CannotReach with the base URL's host:port.
    // Bite: NetworkUnavailable for a refused port, the whole URL as `host`.
    // The case's deadlines: with the 2 s connect of `req(None)` the connect
    // timeout, not the refusal, ended this connect on Windows (T-048).
    let case = OsAnswer::refused();
    let got = transcribe(
        api_engine(&format!("http://{}/v1", case.host), Some(KEY)),
        req_os_answer(&case),
    );
    assert_eq!(
        got,
        Err(FailureReason::CannotReach {
            host: case.host.clone()
        })
    );
}

#[test]
fn invalid_host_is_network_unavailable() {
    // An RFC 6761 reserved name never resolves; reqwest reports is_dns AND is_connect.
    // Bite: is_connect checked before is_dns (-> CannotReach). The case's
    // deadlines: reqwest times the lookup inside the connect timeout, so a 2 s
    // connect cut a lookup whose UDP answer was lost (F-013, T-080 I1).
    let case = OsAnswer::unresolvable();
    let got = transcribe(
        api_engine(&format!("http://{}/v1", case.host), Some(KEY)),
        req_os_answer(&case),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
}

#[tokio::test]
async fn malformed_bodies_are_unexpected_response() {
    // 2xx bodies that are not {"text": "<string>"} -> UnexpectedResponse, never
    // a panic and never Ok. Bite: lossy UTF-8 decoding, `text` defaulting to "",
    // a number/null coerced to a string, any unwrap on the body.
    let cases: Vec<(&str, ResponseTemplate)> = vec![
        (
            "not JSON",
            ResponseTemplate::new(200).set_body_string(format!("hello {TRANSCRIPT}")),
        ),
        (
            "text missing",
            ResponseTemplate::new(200).set_body_json(json!({ "transcript": TRANSCRIPT })),
        ),
        (
            "text a number",
            ResponseTemplate::new(200).set_body_json(json!({ "text": 42 })),
        ),
        (
            "text null",
            ResponseTemplate::new(200).set_body_json(json!({ "text": null })),
        ),
        (
            "JSON array",
            ResponseTemplate::new(200).set_body_json(json!([TRANSCRIPT])),
        ),
        (
            "JSON string",
            ResponseTemplate::new(200).set_body_json(json!(TRANSCRIPT)),
        ),
        (
            "invalid UTF-8",
            ResponseTemplate::new(200).set_body_raw(
                b"{\"text\":\"\xff\xfe TRANSCRIPT-MARKER\"}".to_vec(),
                "application/json",
            ),
        ),
        ("empty body", ResponseTemplate::new(200)),
    ];
    let mut wrong = Vec::new();
    for (name, template) in cases {
        let server = server_with(template).await;
        let got = transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
        );
        if got != Err(FailureReason::UnexpectedResponse) {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn oversized_body_is_unexpected_response() {
    // Body cap 1 MiB (contract: "> 1 MiB" -> UnexpectedResponse): a valid JSON
    // body of 1 MiB + 1 bytes is refused, one of exactly 1 MiB is accepted.
    // Bite: `json()` / read_to_end without a cap (the 1 MiB + 1 body would be Ok),
    // or an off-by-one cap (`take(1 MiB)` refusing nothing / exactly 1 MiB).
    let (over, _) = text_body_of_len(MIB + 1);
    let server =
        server_with(ResponseTemplate::new(200).set_body_raw(over, "application/json")).await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert_eq!(got, Err(FailureReason::UnexpectedResponse), "1 MiB + 1");

    let (exact, text) = text_body_of_len(MIB);
    let server =
        server_with(ResponseTemplate::new(200).set_body_raw(exact, "application/json")).await;
    let got = transcribe(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
    );
    assert!(
        got.as_deref() == Ok(text.as_str()),
        "exactly 1 MiB must be Ok(text): {:?}",
        got.map(|t| t.len())
    );
}

#[test]
fn stall_mid_body_is_timeout_and_cut_mid_body_is_unexpected_response() {
    // T-040 probe: a stall mid-body surfaces as io::Error wrapping a reqwest
    // timeout -> Timeout (FR-24: the whole request); a connection closed mid-body
    // is the same wrapper without timeout -> UnexpectedResponse.
    // Bite: the adapter not downcasting io::Error::get_ref() to reqwest::Error
    // (stall -> UnexpectedResponse), or treating every body error as Timeout.
    // No upper bound (T-080 I2): a longer wrong limit lets the stall end as
    // the closed body (UnexpectedResponse), which the Timeout assertion catches.
    let t = stall_mid_body_api_total();
    let total = t.api_transcription;
    let (got, took) = measure(|| {
        transcribe(
            api_engine(&partial_body_server(STALL_HOLD), Some(KEY)),
            req_with(t),
        )
    });
    assert_eq!(
        got,
        Err(FailureReason::Timeout {
            origin: TimeoutOrigin::Server
        }),
        "stall mid-body"
    );
    at_least(took, total);

    let got = transcribe(
        api_engine(&partial_body_server(Duration::ZERO), Some(KEY)),
        req(None),
    );
    assert_eq!(
        got,
        Err(FailureReason::UnexpectedResponse),
        "closed mid-body"
    );
}

#[tokio::test]
async fn no_failure_contains_query_key_or_transcript() {
    // P-009 / NFR-04 / FR-20: base URL `?api-version=SECRETQ`, key
    // `sk-test-SECRET`, `TRANSCRIPT-MARKER` in the response bodies. No reason's
    // Display, Debug, code, message params or rendered message contains any of
    // them. Each case first proves it reached the expected reason (else a
    // constant reason would pass vacuously). Bite: a reason built from
    // reqwest::Error's Display (it contains the URL query), from the URL, or from
    // the body.
    let leaky = format!("{{\"error\":\"{TRANSCRIPT} {KEY} api-version={QUERY_SECRET}\"}}");
    let mut outcomes: Vec<(String, Result<String, FailureReason>, FailureReason)> = Vec::new();

    let http_cases: Vec<(&str, ResponseTemplate, Timeouts, FailureReason)> = vec![
        (
            "401",
            ResponseTemplate::new(401).set_body_string(leaky.clone()),
            in_time(),
            FailureReason::InvalidApiKey,
        ),
        (
            "500",
            ResponseTemplate::new(500).set_body_string(leaky.clone()),
            in_time(),
            FailureReason::ServerError { status: 500 },
        ),
        (
            "200 without text",
            ResponseTemplate::new(200).set_body_string(leaky.clone()),
            in_time(),
            FailureReason::UnexpectedResponse,
        ),
        (
            "200 oversized",
            ResponseTemplate::new(200).set_body_string(format!(
                "{{\"text\":\"{}\"}}",
                TRANSCRIPT.repeat(MIB / TRANSCRIPT.len() + 1)
            )),
            in_time(),
            FailureReason::UnexpectedResponse,
        ),
        (
            "delay",
            ok_text(TRANSCRIPT).set_delay(SHORT_LATE_ANSWER),
            short_api_total(),
            FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            },
        ),
    ];
    for (name, template, t, expected) in http_cases {
        let server = server_with(template).await;
        let base = format!("{}/v1?api-version={QUERY_SECRET}", server.uri());
        let got = transcribe(api_engine(&base, Some(KEY)), req_with(t));
        outcomes.push((name.to_string(), got, expected));
    }

    let refused = OsAnswer::refused();
    let got = transcribe(
        api_engine(
            &format!("http://{}/v1?api-version={QUERY_SECRET}", refused.host),
            Some(KEY),
        ),
        req_os_answer(&refused),
    );
    outcomes.push((
        "refused".to_string(),
        got,
        FailureReason::CannotReach {
            host: refused.host.clone(),
        },
    ));

    let unresolvable = OsAnswer::unresolvable();
    let got = transcribe(
        api_engine(
            &format!("http://{}/v1?api-version={QUERY_SECRET}", unresolvable.host),
            Some(KEY),
        ),
        req_os_answer(&unresolvable),
    );
    outcomes.push((
        "invalid host".to_string(),
        got,
        FailureReason::NetworkUnavailable,
    ));

    let got = transcribe(
        api_engine(&partial_body_server(Duration::ZERO), Some(KEY)),
        req(None),
    );
    outcomes.push((
        "closed mid-body".to_string(),
        got,
        FailureReason::UnexpectedResponse,
    ));

    let needles = [KEY, QUERY_SECRET, TRANSCRIPT, "api-version"];
    let mut wrong = Vec::new();
    for (name, got, expected) in outcomes {
        let reason = match got {
            Err(reason) if reason == expected => reason,
            other => {
                wrong.push(format!("{name}: {other:?}, expected Err({expected:?})"));
                continue;
            }
        };
        let params = reason.message_params();
        let args: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut texts = vec![
            format!("{reason}"),
            format!("{reason:?}"),
            reason.code().to_string(),
            text(UiLanguage::En, reason.message_id(), &args),
            text(UiLanguage::Ru, reason.message_id(), &args),
        ];
        texts.extend(params.iter().map(|(_, v)| v.clone()));
        for t in &texts {
            for needle in needles {
                if t.contains(needle) {
                    wrong.push(format!("{name}: {needle:?} in {t:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// ---- Review round 1 finding 4: an unusable stored key --------------------------

/// Keys with an inner control character that no HTTP header value may carry
/// (fake values). Tab is a legal header byte, so it is not among them.
const UNUSABLE_KEYS: [&str; 5] = [
    "sk-test-a\nb",
    "sk-test-a\rb",
    "sk-test-a\u{0}b",
    "sk-test-a\u{1}b",
    "sk-test-a\u{7f}b",
];

#[tokio::test]
async fn key_with_inner_control_char_is_invalid_api_key_and_sends_nothing() {
    // Review 1 #4: a stored key with an inner control character cannot become an
    // `Authorization` header. The user must be told the key is the problem
    // (InvalidApiKey), not that the server is unreachable (today the header build
    // error is a builder error -> Setup -> CannotReach{host}); and no request may
    // reach the server (no request without the key's header, no retry without it).
    // Bite: the header-build failure classified as Setup/CannotReach; the bad key
    // silently dropped (the request then goes out without Authorization and gets
    // Ok, or reaches the server at all).
    let mut wrong = Vec::new();
    for key in UNUSABLE_KEYS {
        let server = server_with(ok_text("hello")).await;
        let got = transcribe(
            api_engine(&format!("{}/v1", server.uri()), Some(key)),
            req(None),
        );
        if got != Err(FailureReason::InvalidApiKey) {
            wrong.push(format!("{key:?}: {got:?}, expected Err(InvalidApiKey)"));
        }
        let sent = server
            .received_requests()
            .await
            .expect("request recording is on")
            .len();
        if sent != 0 {
            wrong.push(format!("{key:?}: {sent} request(s) reached the server"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn engine_for_stored_key_with_control_char_is_invalid_api_key_and_sends_nothing() {
    // The same guarantee on the path the user hits: the key comes from the
    // credential store through `engine_for`. Either the factory refuses with
    // InvalidApiKey, or its engine's `transcribe` does; never CannotReach, never a
    // request. Bite: as above, for a fix placed only where `engine_for` does not
    // reach it.
    let server = server_with(ok_text("hello")).await;
    let mut settings = defaults(None);
    settings.engine = EngineKind::Api;
    settings.api.base_url = format!("{}/v1", server.uri());
    let creds = FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, "sk-test-a\nb");
    let got = match engine_for(&settings, &creds, None) {
        Ok(engine) => transcribe(engine, req(None)),
        Err(e) => Err(e),
    };
    assert_eq!(got, Err(FailureReason::InvalidApiKey));
    let sent = server
        .received_requests()
        .await
        .expect("request recording is on")
        .len();
    assert_eq!(sent, 0, "a request reached the server");
}

// ---- T-079: a lookup with no answer (decisions #106, #113) -------------------------
//
// The lookup is a `voicen_core::engine::lookup` fake installed for a test-only
// name (`common::held`): no host resolver, no OS-answer literal, and the verdict is
// the reason plus the ordering "returned while the lookup was held" (T-080 I1, I2).
// The only clock reading is the lower bound `at_least`.

/// A held-lookup case's request: its named deadlines (`common::deadlines::held_lookup_*`).
fn held_req(t: Timeouts) -> TranscribeRequest {
    req_with(t)
}

/// `transcribe` while `held` holds the lookup of the engine's host (see
/// `common::held::returns_while_held`).
fn transcribe_while_held(
    held: &Held,
    engine: Box<OpenAiCompatibleEngine>,
    req: TranscribeRequest,
) -> (Result<String, FailureReason>, Took) {
    returns_while_held(held, move || engine.transcribe(&audio(), &req))
}

/// The address `OsAnswer::refused()` probed (never a literal outside common).
fn refused_addr(case: &OsAnswer) -> SocketAddr {
    case.host
        .parse()
        .unwrap_or_else(|e| panic!("OsAnswer::refused host {:?}: {e}", case.host))
}

#[test]
fn unanswered_lookup_is_network_unavailable_at_the_connect_deadline() {
    // T-079 Acceptance 1-3 (#106): the reproducing test. The lookup of the API
    // host never answers while the call runs; connect 300 ms, whole request far
    // longer. Expected: NetworkUnavailable, returned while the lookup is still
    // held, not before the connect deadline. Today: reqwest's connect timer cuts
    // the lookup without a dns flag (CannotReach), and the client drop waits for
    // the lookup thread, so the call returns only after the release. Bite: no
    // lookup record read by `send_error` (CannotReach); the lookup joined at drop
    // (no return while held); a resolver that fails every lookup at once (the
    // lower bound).
    let held = Held::install("engine-held.t079.example.com", Vec::new());
    let t = held_lookup_api();
    let connect = t.connect;
    let (got, took) = transcribe_while_held(
        &held,
        api_engine(&format!("http://{}/v1", held.host), Some(KEY)),
        held_req(t),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
    at_least(took, connect);
}

#[test]
fn lookup_error_at_once_is_network_unavailable() {
    // Failure branch 1: the lookup fails at once -> a DNS error through the new
    // resolver -> NetworkUnavailable (the existing dns arm). Bite: the resolver's
    // error not passed to reqwest as a resolve error (no dns flag: CannotReach or
    // UnexpectedResponse); the seam bypassed (asked == 0).
    let fixed = Arc::new(FixedLookup::error(io::ErrorKind::Other));
    let _installed = install("lookup-error.t079.example.com", fixed.clone());
    let got = transcribe(
        api_engine("http://lookup-error.t079.example.com/v1", Some(KEY)),
        held_req(held_lookup_api()),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
    assert_eq!(
        fixed.asked(),
        1,
        "the engine's lookup goes through the seam"
    );
}

#[test]
fn lookup_error_on_a_late_thread_is_network_unavailable_and_the_seam_was_used() {
    // T-253 flake 2 (T-186 r5#1): `lookup_error_at_once_is_network_unavailable`'s
    // body, with a lookup thread that starts later than the 300 ms connect
    // deadline (the fake sleeps before it counts). The call returns
    // NetworkUnavailable at the deadline, before that thread counted, so a count
    // read right after the call is 0. Expected: the seam assertion holds anyway
    // (a synchronous `routed` count at the registry, or a bounded wait on the
    // count). Bite: the count read on the detached thread right after the call.
    let t = held_lookup_api();
    let delay = t.connect + std::time::Duration::from_millis(500);
    let fixed = Arc::new(FixedLookup::error_after(io::ErrorKind::Other, delay));
    let _installed = install("late-count.t253.example.com", fixed.clone());
    let got = transcribe(
        api_engine("http://late-count.t253.example.com/v1", Some(KEY)),
        held_req(t),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
    assert_eq!(
        fixed.asked(),
        1,
        "the engine's lookup goes through the seam (count read after the call)"
    );
}

#[tokio::test]
async fn lookup_answered_after_the_connect_deadline_is_network_unavailable_not_a_late_success() {
    // Failure branch 2: the lookup would answer with a live server's address, but
    // only after the connect deadline (the test releases it once the call
    // returned). Expected: NetworkUnavailable at the deadline and no request on
    // the server. Bite: a resolver that waits for its answer past the deadline
    // (no return while held; a late request and Ok).
    let server = server_with(ok_text(TRANSCRIPT)).await;
    let held = Held::install("late.t079.example.com", vec![*server.address()]);
    let (got, _) = transcribe_while_held(
        &held,
        api_engine(
            &format!("http://{}:{}/v1", held.host, server.address().port()),
            Some(KEY),
        ),
        held_req(held_lookup_api()),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
    let sent = server
        .received_requests()
        .await
        .expect("request recording is on")
        .len();
    assert_eq!(sent, 0, "a request reached the server after the deadline");
}

#[test]
fn lookup_answered_at_once_with_a_refused_address_is_cannot_reach() {
    // Failure branch 3: the lookup answers at once with the refused loopback
    // address -> the refusal ends the connect -> CannotReach{name:port}; the
    // record stays false because the lookup answered. The case's deadlines (T-080
    // I1). Bite: a record set on every resolver-future drop, or set after an
    // answer (-> NetworkUnavailable).
    let case = OsAnswer::refused();
    let addr = refused_addr(&case);
    let fixed = Arc::new(FixedLookup::answer(vec![addr]));
    let _installed = install("refused.t079.example.com", fixed.clone());
    let host = format!("refused.t079.example.com:{}", addr.port());
    let got = transcribe(
        api_engine(&format!("http://{host}/v1"), Some(KEY)),
        req_os_answer(&case),
    );
    assert_eq!(got, Err(FailureReason::CannotReach { host }));
    assert_eq!(
        fixed.asked(),
        1,
        "the engine's lookup goes through the seam"
    );
}

#[test]
fn answered_lookup_then_unanswered_connect_stays_cannot_reach() {
    // Failure branch 4: the lookup answers at once with the blackhole address of
    // `Unanswered::blackhole()`, so the connect timer, not the lookup, ends the
    // call -> CannotReach{name} as today (the classify_table row of the blackhole
    // connect_timeout). Where the host has no route the OS answers at once with
    // NetworkUnavailable; the case accepts both endings (vacuous there). The IP
    // literal itself never reaches the resolver and stays pinned by
    // `api_pipeline::blackhole_connect_is_bounded_by_connect_timeout`. Bite: a
    // record set although the lookup answered (-> NetworkUnavailable where the
    // blackhole holds, as in voicen-rust:1.99).
    let case = Unanswered::blackhole();
    let ip: IpAddr = case
        .host
        .parse()
        .unwrap_or_else(|e| panic!("Unanswered host {:?}: {e}", case.host));
    let fixed = Arc::new(FixedLookup::answer(vec![SocketAddr::new(ip, 0)]));
    let _installed = install("blackhole.t079.example.com", fixed.clone());
    let got = transcribe(
        api_engine("http://blackhole.t079.example.com/v1", Some(KEY)),
        TranscribeRequest {
            language: None,
            timeouts: case.timeouts,
        },
    );
    assert!(
        matches!(
            &got,
            Err(FailureReason::CannotReach { host }) if host == "blackhole.t079.example.com"
        ) || got == Err(FailureReason::NetworkUnavailable),
        "expected CannotReach(blackhole.t079.example.com) or (no route) \
         NetworkUnavailable, got {got:?}"
    );
    assert_eq!(
        fixed.asked(),
        1,
        "the engine's lookup goes through the seam"
    );
}

#[test]
fn unanswered_lookup_cut_by_a_total_deadline_below_connect_is_network_unavailable() {
    // Failure branch 5 (decision #113): connect far above the whole-request limit;
    // the lookup is still unanswered when the 300 ms total fires -> a DNS failure
    // whichever timer ended the send -> NetworkUnavailable, not Timeout. Today:
    // Timeout, and the call returns only after the release. Bite: the record read
    // only for errors with the connect flag (Timeout).
    let held = Held::install("total-held.t079.example.com", Vec::new());
    let t = held_lookup_total_below_connect();
    let total = t.api_transcription;
    let (got, took) = transcribe_while_held(
        &held,
        api_engine(&format!("http://{}/v1", held.host), Some(KEY)),
        held_req(t),
    );
    assert_eq!(got, Err(FailureReason::NetworkUnavailable));
    at_least(took, total);
}

// ---- T-136: transcribe_timed (segment times, time-less signal, FailReason) ----------
//
// Every leg goes through `transcribe_timed` on a std thread. Timeout and refused
// legs use only `common` (`in_time`, `late_answer`, `OsAnswer::refused`), per
// docs/decisions/core-tests.md.

/// `transcribe_timed` on a plain std thread (no runtime context there).
fn timed(
    engine: Box<OpenAiCompatibleEngine>,
    req: TranscribeRequest,
    shape: ResponseShape,
) -> Result<Timed, TimedFailure> {
    std::thread::spawn(move || engine.transcribe_timed(&audio(), &req, shape))
        .join()
        .expect("transcribe_timed must not panic")
}

fn lang(code: &str) -> Option<LangCode> {
    LangCode::parse(code)
}

/// A `verbose_json` reply with the given `segments` value.
fn verbose(text: &str, language: &str, segments: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "task": "transcribe",
        "language": language,
        "duration": 3.5,
        "text": text,
        "segments": segments,
    }))
}

fn one_segment() -> serde_json::Value {
    json!([{ "id": 0, "start": 0.0, "end": 1.5, "text": " hello there" }])
}

#[tokio::test]
async fn segments_request_has_verbose_json_granularity_language_and_model() {
    // Acceptance 1 and 5: a Segments request sends response_format=verbose_json and
    // timestamp_granularities[]=segment, plus model and the request's language, the
    // file as WAV and the Bearer key, in one POST. Bite: response_format left at
    // json, the granularity part missing or named without `[]`, the language not
    // sent, a second request.
    let server = server_with(verbose("hello there", "english", one_segment())).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(Some("de")),
        ResponseShape::Segments,
    );
    assert!(got.is_ok(), "{got:?}");
    let r = only_request(&server).await;
    assert_eq!(r.method.as_str(), "POST");
    assert_eq!(r.url.path(), "/v1/audio/transcriptions");
    assert_eq!(header(&r, "authorization"), Some("Bearer sk-test-SECRET"));
    let parts = multipart(&r);
    let mut names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "file",
            "language",
            "model",
            "response_format",
            "timestamp_granularities[]"
        ]
    );
    assert_eq!(
        part_text(&parts, "response_format").as_deref(),
        Some("verbose_json")
    );
    assert_eq!(
        part_text(&parts, "timestamp_granularities[]").as_deref(),
        Some("segment")
    );
    assert_eq!(part_text(&parts, "language").as_deref(), Some("de"));
    assert_eq!(part_text(&parts, "model").as_deref(), Some("whisper-1"));
    let file = part(&parts, "file").expect("file part");
    assert_eq!(file.filename.as_deref(), Some("audio.wav"));
    assert!(
        file.body == wav::encode(&audio()),
        "file part is not the WAV"
    );
}

#[tokio::test]
async fn segments_request_with_auto_language_omits_the_language_part() {
    // Acceptance 5: the request carries the dictation speech language, and none for
    // auto. Bite: an empty or "auto" language part.
    let server = server_with(verbose("hello", "english", one_segment())).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    assert!(got.is_ok(), "{got:?}");
    let parts = multipart(&only_request(&server).await);
    assert!(part(&parts, "language").is_none());
}

#[tokio::test]
async fn plain_request_is_json_without_a_granularity_part() {
    // Plain keeps the dictation request: response_format=json, no
    // timestamp_granularities[]. Bite: the shape ignored (verbose_json for both).
    let server = server_with(ok_text("hello world")).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(Some("de")),
        ResponseShape::Plain,
    );
    let Ok(ok) = got else {
        panic!("Plain OK expected, got {got:?}");
    };
    assert_eq!(ok.text, "hello world");
    assert_eq!(ok.segments, None);
    let parts = multipart(&only_request(&server).await);
    assert_eq!(
        part_text(&parts, "response_format").as_deref(),
        Some("json")
    );
    assert!(part(&parts, "timestamp_granularities[]").is_none());
}

#[tokio::test]
async fn segments_reply_parses_times_text_and_the_top_level_language() {
    // Acceptance 1 and 5: an OK reply parses its segments (start_s/end_s/text) and
    // the top-level `language` 'english' maps to en. Bite: start/end swapped or read
    // as milliseconds, the segment text dropped, segments None, the language left
    // None or the raw name.
    let segments = json!([
        { "id": 0, "start": 0.0, "end": 1.5, "text": " hello there" },
        { "id": 1, "start": 2.25, "end": 4.0, "text": " general kenobi" },
    ]);
    let server = server_with(verbose("hello there general kenobi", "english", segments)).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    let Ok(ok) = got else {
        panic!("Segments OK expected, got {got:?}");
    };
    assert_eq!(ok.language, lang("en"));
    let Some(segments) = ok.segments else {
        panic!("Ok on Segments always carries segments");
    };
    assert_eq!(segments.len(), 2);
    assert_eq!(
        (segments[0].start_s, segments[0].end_s),
        (0.0, 1.5),
        "first segment times"
    );
    assert_eq!(
        (segments[1].start_s, segments[1].end_s),
        (2.25, 4.0),
        "second segment times"
    );
    assert_eq!(segments[0].text.trim(), "hello there");
    assert_eq!(segments[1].text.trim(), "general kenobi");
}

#[tokio::test]
async fn the_engine_language_value_reaches_timed_only_through_the_mapping() {
    // Acceptance 5: "english", "English" and `en` map to en; an unknown value, an
    // empty one, a missing field and a non-string map to None (null in the log).
    // Bite: no lowercase, no code arm, an unknown value passed through or turned
    // into "en", a missing field defaulting to "en".
    let cases: Vec<(&str, serde_json::Value, Option<LangCode>)> = vec![
        ("english", json!("english"), lang("en")),
        ("English", json!("English"), lang("en")),
        ("code", json!("en"), lang("en")),
        ("german", json!("german"), lang("de")),
        ("unknown", json!("klingon"), None),
        ("empty", json!(""), None),
        ("number", json!(7), None),
        ("null", json!(null), None),
    ];
    for (name, language, expected) in cases {
        let body = json!({ "text": "hi", "language": language, "segments": one_segment() });
        let server = server_with(ResponseTemplate::new(200).set_body_json(body)).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Segments,
        );
        match got {
            Ok(ok) => assert_eq!(ok.language, expected, "{name}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    // A missing `language` field.
    let body = json!({ "text": "hi", "segments": one_segment() });
    let server = server_with(ResponseTemplate::new(200).set_body_json(body)).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    match got {
        Ok(ok) => assert_eq!(ok.language, None, "missing"),
        other => panic!("missing: {other:?}"),
    }
}

#[tokio::test]
async fn a_segment_language_is_mapped_the_same_way() {
    // decides_on (3): a per-segment `language` is parsed like the top-level one;
    // absent or unknown is None. Bite: the segment language ignored, or passed raw.
    let segments = json!([
        { "start": 0.0, "end": 1.0, "text": "a", "language": "german" },
        { "start": 1.0, "end": 2.0, "text": "b", "language": "klingon" },
        { "start": 2.0, "end": 3.0, "text": "c" },
    ]);
    let server = server_with(verbose("a b c", "english", segments)).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    let Ok(Timed {
        segments: Some(segments),
        ..
    }) = got
    else {
        panic!("Segments OK expected, got {got:?}");
    };
    let langs: Vec<Option<LangCode>> = segments.iter().map(|s: &EngineSegment| s.lang).collect();
    assert_eq!(langs, vec![lang("de"), None, None]);
}

#[tokio::test]
async fn status_400_and_422_to_segments_are_timeless_after_one_request() {
    // Acceptance 2 (FR-024): a server that does not know verbose_json answers 400 or
    // 422; the chunk is time-less, and this call does not retry as Plain (the caller
    // re-sends). Bite: 400/422 as Failed(Provider), a retry inside the call (two
    // requests), 400 only (422 left as Provider).
    for status in [400u16, 422] {
        let server = server_with(
            ResponseTemplate::new(status).set_body_json(json!({ "error": { "message": KEY } })),
        )
        .await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Segments,
        );
        assert!(
            matches!(got, Err(TimedFailure::Timeless)),
            "{status}: {got:?}"
        );
        only_request(&server).await;
    }
}

#[tokio::test]
async fn status_400_and_422_on_plain_are_provider() {
    // Acceptance 2: a 400 on Plain is `provider`, never time-less (Plain has no
    // times to lack). Bite: the Timeless rule applied without looking at the shape.
    for status in [400u16, 422] {
        let server = server_with(ResponseTemplate::new(status)).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Plain,
        );
        assert!(
            matches!(got, Err(TimedFailure::Failed(FailReason::Provider))),
            "{status}: {got:?}"
        );
        only_request(&server).await;
    }
}

#[tokio::test]
async fn a_2xx_without_segments_is_timeless() {
    // Acceptance 2: an OK reply with `segments` absent or null (a server that
    // ignores verbose_json) is time-less, its text discarded. Bite: Ok with
    // segments None on Segments (the invariant), Failed(Provider), the text used.
    let bodies: Vec<(&str, serde_json::Value)> = vec![
        ("absent", json!({ "text": "hello" })),
        ("null", json!({ "text": "hello", "segments": null })),
        (
            "absent with language",
            json!({ "text": "hello", "language": "english" }),
        ),
    ];
    for (name, body) in bodies {
        let server = server_with(ResponseTemplate::new(200).set_body_json(body)).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Segments,
        );
        assert!(
            matches!(got, Err(TimedFailure::Timeless)),
            "{name}: {got:?}"
        );
        only_request(&server).await;
    }
}

#[tokio::test]
async fn empty_segments_are_silence_only_when_the_text_is_blank() {
    // decides_on (2): `segments: []` with blank text is Ok(Some([])) (silence);
    // with non-blank text it is Timeless. Bite: empty segments always Timeless
    // (silence re-sent as Plain), always Ok (speech lost), blank text not trimmed.
    for blank in ["", "   \n\t"] {
        let server = server_with(verbose(blank, "english", json!([]))).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Segments,
        );
        match got {
            Ok(ok) => assert_eq!(ok.segments, Some(Vec::new()), "{blank:?}"),
            other => panic!("{blank:?}: {other:?}"),
        }
    }
    let server = server_with(verbose("said something", "english", json!([]))).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    assert!(matches!(got, Err(TimedFailure::Timeless)), "{got:?}");
}

#[tokio::test]
async fn plain_ok_has_no_segments_even_when_the_reply_carries_them() {
    // Invariant: Ok on Plain always has segments None. Bite: segments parsed on
    // Plain, the text not trimmed.
    let server = server_with(verbose("  plain text \n", "english", one_segment())).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Plain,
    );
    let Ok(ok) = got else {
        panic!("Plain OK expected, got {got:?}");
    };
    assert_eq!(ok.text, "plain text");
    assert_eq!(ok.segments, None);
}

#[tokio::test]
async fn status_401_and_403_are_key_and_never_timeless_with_one_request() {
    // Acceptance 3: 401 and 403 map to `key` for both shapes and never fall back,
    // exactly one request. Bite: 401/403 treated as Timeless (the 4xx range), as
    // Provider, a retry as Plain.
    for shape in [ResponseShape::Segments, ResponseShape::Plain] {
        for status in [401u16, 403] {
            let server = server_with(
                ResponseTemplate::new(status).set_body_json(json!({ "text": TRANSCRIPT })),
            )
            .await;
            let got = timed(
                api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
                req(None),
                shape,
            );
            assert!(
                matches!(got, Err(TimedFailure::Failed(FailReason::Key))),
                "{shape:?} {status}: {got:?}"
            );
            only_request(&server).await;
        }
    }
}

#[tokio::test]
async fn an_unusable_stored_key_is_key_and_sends_nothing() {
    // The key rule is the shared one (http::authorization): a key that cannot be a
    // header is `key`, no request. Bite: the key dropped and the request sent.
    let server = server_with(verbose("hello", "english", one_segment())).await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some("sk-test-a\nb")),
        req(None),
        ResponseShape::Segments,
    );
    assert!(
        matches!(got, Err(TimedFailure::Failed(FailReason::Key))),
        "{got:?}"
    );
    let sent = server.received_requests().await.expect("recording is on");
    assert_eq!(sent.len(), 0, "a request reached the server");
}

#[test]
fn a_refused_connect_is_network() {
    // Acceptance 3: a connect error maps to `network` (CannotReach -> Network), not
    // Timeless and not Provider. Bite: the transport error mapped to Provider, or
    // classified as Timeless.
    let case = OsAnswer::refused();
    for shape in [ResponseShape::Segments, ResponseShape::Plain] {
        let got = timed(
            api_engine(&format!("http://{}/v1", case.host), Some(KEY)),
            req_os_answer(&case),
            shape,
        );
        assert!(
            matches!(got, Err(TimedFailure::Failed(FailReason::Network))),
            "{shape:?}: {got:?}"
        );
    }
}

#[tokio::test]
async fn a_late_answer_is_timeout() {
    // Acceptance 3: an answer past the FR-24 whole-request limit maps to `timeout`.
    // Bite: req.timeouts not used (the late answer arrives as Ok), a timeout mapped
    // to Network or Provider.
    for shape in [ResponseShape::Segments, ResponseShape::Plain] {
        let server =
            server_with(verbose("late", "english", one_segment()).set_delay(SHORT_LATE_ANSWER))
                .await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req_with(short_api_total()),
            shape,
        );
        assert!(
            matches!(got, Err(TimedFailure::Failed(FailReason::Timeout))),
            "{shape:?}: {got:?}"
        );
    }
}

#[tokio::test]
async fn other_statuses_are_provider_never_timeless() {
    // Acceptance 3: 429, 404 and other 4xx/5xx map to `provider`, one request, no
    // retry; only 400/422 on Segments are time-less. Bite: the whole 4xx range
    // Timeless, a retry on 429/5xx, a status mapped to Network.
    for shape in [ResponseShape::Segments, ResponseShape::Plain] {
        for status in [404u16, 413, 429, 500, 503] {
            let server = server_with(ResponseTemplate::new(status)).await;
            let got = timed(
                api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
                req(None),
                shape,
            );
            assert!(
                matches!(got, Err(TimedFailure::Failed(FailReason::Provider))),
                "{shape:?} {status}: {got:?}"
            );
            only_request(&server).await;
        }
    }
}

#[tokio::test]
async fn malformed_bodies_are_provider() {
    // Acceptance 3: a malformed 2xx body maps to `provider`, never Ok and never
    // Timeless: not JSON, not an object, a segments value that is not an array of
    // objects with finite non-negative numeric start <= end and string text. Bite:
    // a lenient parse (start defaulting to 0, a string start coerced, end < start
    // accepted), the parse error turned into Timeless.
    let bad_segments: Vec<(&str, serde_json::Value)> = vec![
        (
            "start a string",
            json!([{ "start": "0.0", "end": 1.0, "text": "a" }]),
        ),
        ("start missing", json!([{ "end": 1.0, "text": "a" }])),
        (
            "end null",
            json!([{ "start": 0.0, "end": null, "text": "a" }]),
        ),
        (
            "text a number",
            json!([{ "start": 0.0, "end": 1.0, "text": 5 }]),
        ),
        ("text missing", json!([{ "start": 0.0, "end": 1.0 }])),
        (
            "negative start",
            json!([{ "start": -1.0, "end": 1.0, "text": "a" }]),
        ),
        (
            "end before start",
            json!([{ "start": 2.0, "end": 1.0, "text": "a" }]),
        ),
        ("segment not an object", json!(["a"])),
        ("segments an object", json!({ "start": 0.0 })),
        ("segments a string", json!("a")),
    ];
    let mut wrong = Vec::new();
    for (name, segments) in bad_segments {
        let server = server_with(verbose("a", "english", segments)).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            ResponseShape::Segments,
        );
        if !matches!(got, Err(TimedFailure::Failed(FailReason::Provider))) {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    let raw: Vec<(&str, ResponseTemplate, ResponseShape)> = vec![
        (
            "not JSON",
            ResponseTemplate::new(200).set_body_string(format!("hello {TRANSCRIPT}")),
            ResponseShape::Segments,
        ),
        (
            "JSON array",
            ResponseTemplate::new(200).set_body_json(json!([TRANSCRIPT])),
            ResponseShape::Segments,
        ),
        (
            "empty body",
            ResponseTemplate::new(200),
            ResponseShape::Segments,
        ),
        (
            "text missing",
            ResponseTemplate::new(200).set_body_json(json!({ "segments": one_segment() })),
            ResponseShape::Segments,
        ),
        (
            "plain not JSON",
            ResponseTemplate::new(200).set_body_string("hello"),
            ResponseShape::Plain,
        ),
        (
            "plain text missing",
            ResponseTemplate::new(200).set_body_json(json!({ "transcript": "x" })),
            ResponseShape::Plain,
        ),
    ];
    for (name, template, shape) in raw {
        let server = server_with(template).await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            shape,
        );
        if !matches!(got, Err(TimedFailure::Failed(FailReason::Provider))) {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn a_body_over_one_mib_is_provider_and_the_cap_is_unchanged() {
    // Acceptance 4: the response cap stays 1 MiB. A valid verbose_json body of
    // MAX_BODY + 1 bytes is `provider` for both shapes, one of exactly 1 MiB is
    // read. Bite: the cap removed or raised (the over-size body parses to Ok), an
    // off-by-one cap refusing exactly 1 MiB.
    fn body_of_len(total: usize) -> Vec<u8> {
        let head = b"{\"segments\":[{\"start\":0.0,\"end\":1.0,\"text\":\"a\"}],\"text\":\"";
        let tail = b"\"}";
        let filler = "a".repeat(total - head.len() - tail.len());
        let body = [head.as_slice(), filler.as_bytes(), tail.as_slice()].concat();
        assert_eq!(body.len(), total);
        body
    }
    for shape in [ResponseShape::Segments, ResponseShape::Plain] {
        let server = server_with(
            ResponseTemplate::new(200).set_body_raw(body_of_len(MIB + 1), "application/json"),
        )
        .await;
        let got = timed(
            api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
            req(None),
            shape,
        );
        assert!(
            matches!(got, Err(TimedFailure::Failed(FailReason::Provider))),
            "{shape:?} 1 MiB + 1: {:?}",
            got.map(|t| t.text.len())
        );
    }
    let server =
        server_with(ResponseTemplate::new(200).set_body_raw(body_of_len(MIB), "application/json"))
            .await;
    let got = timed(
        api_engine(&format!("{}/v1", server.uri()), Some(KEY)),
        req(None),
        ResponseShape::Segments,
    );
    assert!(
        got.is_ok(),
        "exactly 1 MiB must be read: {:?}",
        got.map(|t| t.text.len())
    );
}
