//! Why a transcription failed, as the user and the log see it (spec 001 T038,
//! data-model "FailureReason", decision #44).
//!
//! A [`FailureReason`] is built only from an HTTP status, the transport
//! classification flags ([`TransportError`]) and the base URL's `host[:port]`, or
//! from the closed microphone cause ([`MicCause`]); never from a `reqwest::Error`,
//! a URL, a response body, a key or OS error text (P-009). So neither its
//! `Display` nor its `Debug` can carry a URL query, a key or a transcript.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::io::ErrorKind;

use crate::i18n::{self, MessageId};
use crate::platform::{PendingId, ToastAction};
use crate::recording::MicCause;
use crate::settings::gate::SettingsTab;

/// One failure of a transcription job. T-001 adds the delivery reasons.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FailureReason {
    /// HTTP 401 / 403; or a stored key that cannot be sent (`Bearer <key>` fails
    /// HTTP header value validation), in which case no request is sent.
    #[error("invalid API key")]
    InvalidApiKey,
    /// DNS failure; OS "network unreachable" / "host unreachable".
    #[error("network unavailable")]
    NetworkUnavailable,
    /// Connection refused, connect timeout, TLS handshake failure, client setup.
    /// `host` is the base URL's `host[:port]` (explicit port only).
    #[error("cannot reach {host}")]
    CannotReach { host: String },
    /// The job ran past its time limit: an HTTP request past its `Timeouts`
    /// duration ([`TimeoutOrigin::Server`], built only by [`classify`]), or the
    /// built-in engine past `timeouts.builtin` ([`TimeoutOrigin::Builtin`], T-098).
    /// One code (`"Timeout"`) for both; the message follows the origin (T-106,
    /// decision #147). The field is not named `source`: thiserror would take it
    /// as the error's `source()`.
    #[error("did not finish in time")]
    Timeout { origin: TimeoutOrigin },
    /// Any other non-2xx status.
    #[error("server error (HTTP {status})")]
    ServerError { status: u16 },
    /// A 2xx body that is not `{"text": "<string>"}`, larger than 1 MiB, not
    /// UTF-8, or cut off while reading.
    #[error("unexpected response from the server")]
    UnexpectedResponse,
    /// The key could not be read from the credential store (decision #44).
    #[error("the API key could not be read")]
    KeyStoreUnavailable,
    /// The selected engine cannot be built from the current settings (decision #44).
    #[error("the transcription engine is not set up")]
    EngineNotConfigured,
    /// The clipboard could not be written (T-001). Retryable: the recording is kept.
    #[error("clipboard unavailable")]
    ClipboardUnavailable,
    /// The microphone could not be opened or failed (T-042). Not retryable.
    /// Carries only the closed cause, never the OS error text.
    #[error("microphone unavailable")]
    MicrophoneUnavailable { cause: MicCause },
    /// The built-in engine has no model to run (T-098, spec 002 FR-011): no
    /// model selected, the selected one not downloaded, or being deleted. Nothing
    /// is loaded; retryable, the audio is kept.
    #[error("no local model is downloaded")]
    NoLocalModel,
    /// The built-in engine failed to load its model or to transcribe (T-098).
    /// Retryable; the next job loads the model again.
    #[error("the built-in engine failed")]
    LocalEngineFailed,
}

/// Which limit a [`FailureReason::Timeout`] hit. Closed: it decides the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutOrigin {
    /// An HTTP engine (API, local server, post-processing chat, connection test):
    /// the server did not answer within the request's duration.
    Server,
    /// The built-in engine's transcription ran past `timeouts.builtin`.
    Builtin,
}

impl FailureReason {
    /// Stable code for events and logs (data-model "Code" column).
    pub fn code(&self) -> &'static str {
        match self {
            FailureReason::InvalidApiKey => "InvalidApiKey",
            FailureReason::NetworkUnavailable => "NetworkUnavailable",
            FailureReason::CannotReach { .. } => "CannotReach",
            FailureReason::Timeout { .. } => "Timeout",
            FailureReason::ServerError { .. } => "ServerError",
            FailureReason::UnexpectedResponse => "UnexpectedResponse",
            FailureReason::KeyStoreUnavailable => "KeyStoreUnavailable",
            FailureReason::EngineNotConfigured => "EngineNotConfigured",
            FailureReason::ClipboardUnavailable => "ClipboardUnavailable",
            FailureReason::MicrophoneUnavailable { .. } => "MicrophoneUnavailable",
            FailureReason::NoLocalModel => "NoLocalModel",
            FailureReason::LocalEngineFailed => "LocalEngineFailed",
        }
    }

    /// The catalog message (`failure.*`).
    pub fn message_id(&self) -> MessageId {
        match self {
            FailureReason::InvalidApiKey => i18n::FAILURE_INVALID_API_KEY,
            FailureReason::NetworkUnavailable => i18n::FAILURE_NETWORK_UNAVAILABLE,
            FailureReason::CannotReach { .. } => i18n::FAILURE_CANNOT_REACH,
            FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            } => i18n::FAILURE_TIMEOUT,
            FailureReason::Timeout {
                origin: TimeoutOrigin::Builtin,
            } => i18n::FAILURE_LOCAL_TIMEOUT,
            FailureReason::ServerError { .. } => i18n::FAILURE_SERVER_ERROR,
            FailureReason::UnexpectedResponse => i18n::FAILURE_UNEXPECTED_RESPONSE,
            FailureReason::KeyStoreUnavailable => i18n::FAILURE_KEY_STORE_UNAVAILABLE,
            FailureReason::EngineNotConfigured => i18n::FAILURE_ENGINE_NOT_CONFIGURED,
            FailureReason::ClipboardUnavailable => i18n::FAILURE_CLIPBOARD_UNAVAILABLE,
            FailureReason::MicrophoneUnavailable { .. } => i18n::FAILURE_MICROPHONE_UNAVAILABLE,
            FailureReason::NoLocalModel => i18n::FAILURE_NO_LOCAL_MODEL,
            FailureReason::LocalEngineFailed => i18n::FAILURE_LOCAL_ENGINE,
        }
    }

    /// Placeholder values for [`message_id`](Self::message_id): `host` for
    /// `CannotReach`, `status` for `ServerError`, `reason` for
    /// `MicrophoneUnavailable` (the cause's `mic_reason.*` id, which
    /// [`i18n::text`] renders in the same language), none otherwise.
    pub fn message_params(&self) -> Vec<(&'static str, String)> {
        match self {
            FailureReason::CannotReach { host } => vec![("host", host.clone())],
            FailureReason::ServerError { status } => vec![("status", status.to_string())],
            FailureReason::MicrophoneUnavailable { cause } => {
                vec![("reason", cause.message_id().nested_arg())]
            }
            FailureReason::InvalidApiKey
            | FailureReason::NetworkUnavailable
            | FailureReason::Timeout { .. }
            | FailureReason::UnexpectedResponse
            | FailureReason::KeyStoreUnavailable
            | FailureReason::EngineNotConfigured
            | FailureReason::ClipboardUnavailable
            | FailureReason::NoLocalModel
            | FailureReason::LocalEngineFailed => Vec::new(),
        }
    }

    /// Whether the failed recording is kept as the pending recording (data-model
    /// "Retryable": every reason from `InvalidApiKey` through
    /// `ClipboardUnavailable`, and the built-in engine's `NoLocalModel` and
    /// `LocalEngineFailed`; not `MicrophoneUnavailable`).
    pub fn retryable(&self) -> bool {
        match self {
            FailureReason::InvalidApiKey
            | FailureReason::NetworkUnavailable
            | FailureReason::CannotReach { .. }
            | FailureReason::Timeout { .. }
            | FailureReason::ServerError { .. }
            | FailureReason::UnexpectedResponse
            | FailureReason::KeyStoreUnavailable
            | FailureReason::EngineNotConfigured
            | FailureReason::ClipboardUnavailable
            | FailureReason::NoLocalModel
            | FailureReason::LocalEngineFailed => true,
            FailureReason::MicrophoneUnavailable { .. } => false,
        }
    }

    /// The one button this failure's toast carries (T-246; decisions #383 Q1, Q7):
    /// `NoLocalModel` opens the settings on the Engine tab whatever `pending` is (a
    /// Retry right away would fail the same way; the tray Retry still reads the pending
    /// slot); every other retryable reason offers Retry of `pending` (none without one);
    /// a reason that is not retryable carries no button.
    pub fn toast_action(&self, pending: Option<PendingId>) -> Option<ToastAction> {
        match self {
            FailureReason::NoLocalModel => Some(ToastAction::OpenSettings(SettingsTab::Engine)),
            _ if self.retryable() => pending.map(ToastAction::Retry),
            _ => None,
        }
    }
}

/// What went wrong in the transport, reduced to the facts the classification uses
/// (the reqwest adapter in `engine::openai` fills it; no URL, no body, no message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// The HTTP client could not be built.
    Setup,
    /// The stored key cannot be an `Authorization` header value (`Bearer <key>`
    /// fails `HeaderValue` validation: a control byte other than tab, or DEL).
    /// Detected before the client or the request is built; nothing is sent.
    UnusableKey,
    /// A non-2xx status.
    Status(u16),
    /// The request failed before a response: reqwest's `is_dns` / `is_connect` /
    /// `is_timeout` flags, and the first `std::io::ErrorKind` in the source chain.
    Send {
        dns: bool,
        connect: bool,
        timeout: bool,
        io: Option<std::io::ErrorKind>,
    },
    /// Reading a 2xx body failed (stall past the timeout, or a reset / early close).
    BodyRead { timeout: bool },
    /// A 2xx body that is not the expected JSON, over 1 MiB, or not UTF-8.
    BadBody,
}

/// The one mapping from a transport failure to a reason. `host` is the base URL's
/// `host[:port]`.
///
/// Order (T-040 Investigation): status, or an unusable key -> `InvalidApiKey`; DNS or OS network/host unreachable ->
/// `NetworkUnavailable`; connect (refused, connect timeout, TLS) -> `CannotReach`;
/// timeout -> `Timeout`; body errors -> `UnexpectedResponse`. A DNS failure is
/// also `is_connect`, so DNS is checked first.
///
/// A send error with none of the flags (the connection closed before a response,
/// a protocol error) is `UnexpectedResponse`.
pub fn classify(err: &TransportError, host: &str) -> FailureReason {
    let cannot_reach = || FailureReason::CannotReach {
        host: host.to_string(),
    };
    match *err {
        TransportError::Status(401 | 403) | TransportError::UnusableKey => {
            FailureReason::InvalidApiKey
        }
        TransportError::Status(status) => FailureReason::ServerError { status },
        TransportError::Send { dns, io, .. }
            if dns
                || matches!(
                    io,
                    Some(ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable)
                ) =>
        {
            FailureReason::NetworkUnavailable
        }
        TransportError::Send { connect: true, .. } | TransportError::Setup => cannot_reach(),
        TransportError::Send { timeout: true, .. } | TransportError::BodyRead { timeout: true } => {
            FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }
        }
        TransportError::Send { .. }
        | TransportError::BodyRead { timeout: false }
        | TransportError::BadBody => FailureReason::UnexpectedResponse,
    }
}

/// The fake provider host of `every_reason` and the tests below (one spelling, T-250).
#[cfg(test)]
const TEST_HOST: &str = "api.example.com:8443";

/// Every variant once, `Timeout` once per [`TimeoutOrigin`] (each origin has
/// its own message). The exhaustive matches make a new variant or origin a
/// compile error here until it is added to this list (and so to
/// `message_ids_per_reason`). Also the one every-variant list of the
/// `SkipReason` table test (T-168).
#[cfg(test)]
pub(crate) fn every_reason() -> Vec<FailureReason> {
    let all = vec![
        FailureReason::InvalidApiKey,
        FailureReason::NetworkUnavailable,
        FailureReason::CannotReach {
            host: TEST_HOST.to_string(),
        },
        FailureReason::Timeout {
            origin: TimeoutOrigin::Server,
        },
        FailureReason::Timeout {
            origin: TimeoutOrigin::Builtin,
        },
        FailureReason::ServerError { status: 503 },
        FailureReason::UnexpectedResponse,
        FailureReason::KeyStoreUnavailable,
        FailureReason::EngineNotConfigured,
        FailureReason::ClipboardUnavailable,
        FailureReason::MicrophoneUnavailable {
            cause: MicCause::NoDevice,
        },
        FailureReason::NoLocalModel,
        FailureReason::LocalEngineFailed,
    ];
    for r in &all {
        match r {
            FailureReason::InvalidApiKey
            | FailureReason::NetworkUnavailable
            | FailureReason::CannotReach { .. }
            | FailureReason::Timeout {
                origin: TimeoutOrigin::Server | TimeoutOrigin::Builtin,
            }
            | FailureReason::ServerError { .. }
            | FailureReason::UnexpectedResponse
            | FailureReason::KeyStoreUnavailable
            | FailureReason::EngineNotConfigured
            | FailureReason::ClipboardUnavailable
            | FailureReason::MicrophoneUnavailable { .. }
            | FailureReason::NoLocalModel
            | FailureReason::LocalEngineFailed => {}
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{text, UiLanguage, MESSAGE_IDS};
    use std::io::ErrorKind;

    const HOST: &str = TEST_HOST;

    fn send(dns: bool, connect: bool, timeout: bool, io: Option<ErrorKind>) -> TransportError {
        TransportError::Send {
            dns,
            connect,
            timeout,
            io,
        }
    }

    fn server_timeout() -> FailureReason {
        FailureReason::Timeout {
            origin: TimeoutOrigin::Server,
        }
    }

    fn cannot_reach() -> FailureReason {
        FailureReason::CannotReach {
            host: HOST.to_string(),
        }
    }

    #[test]
    fn timeout_display_names_no_stage() {
        // T-168: Timeout is built for transcription, post-processing chat and the
        // connection test, so its text names no stage. Bite: a Display text that
        // keeps "the transcription" for either origin.
        for origin in [TimeoutOrigin::Server, TimeoutOrigin::Builtin] {
            let r = FailureReason::Timeout { origin };
            assert_eq!(r.to_string(), "did not finish in time", "{r:?}");
        }
    }

    #[test]
    fn classify_table() {
        // Rows from the T-040 Investigation probe (reqwest 0.13.5 flags) and
        // contracts/openai-transcription.md. Bite: checking is_connect before
        // is_dns turns the `.invalid` row (dns AND connect) into CannotReach;
        // checking is_timeout before is_connect turns the connect-timeout row into
        // Timeout; a body-read timeout mapped to UnexpectedResponse breaks FR-24.
        let rows: Vec<(&str, TransportError, FailureReason)> = vec![
            (
                "401",
                TransportError::Status(401),
                FailureReason::InvalidApiKey,
            ),
            (
                "403",
                TransportError::Status(403),
                FailureReason::InvalidApiKey,
            ),
            (
                "key fails header value validation",
                TransportError::UnusableKey,
                FailureReason::InvalidApiKey,
            ),
            (
                "400",
                TransportError::Status(400),
                FailureReason::ServerError { status: 400 },
            ),
            (
                "404",
                TransportError::Status(404),
                FailureReason::ServerError { status: 404 },
            ),
            (
                "413",
                TransportError::Status(413),
                FailureReason::ServerError { status: 413 },
            ),
            (
                "429",
                TransportError::Status(429),
                FailureReason::ServerError { status: 429 },
            ),
            (
                "500",
                TransportError::Status(500),
                FailureReason::ServerError { status: 500 },
            ),
            (
                "503",
                TransportError::Status(503),
                FailureReason::ServerError { status: 503 },
            ),
            (
                "nohost.invalid: dns + connect",
                send(true, true, false, None),
                FailureReason::NetworkUnavailable,
            ),
            (
                "dns only",
                send(true, false, false, None),
                FailureReason::NetworkUnavailable,
            ),
            (
                "connect + io NetworkUnreachable",
                send(false, true, false, Some(ErrorKind::NetworkUnreachable)),
                FailureReason::NetworkUnavailable,
            ),
            (
                "connect + io HostUnreachable",
                send(false, true, false, Some(ErrorKind::HostUnreachable)),
                FailureReason::NetworkUnavailable,
            ),
            (
                "refused 127.0.0.1:9: connect + io ConnectionRefused",
                send(false, true, false, Some(ErrorKind::ConnectionRefused)),
                cannot_reach(),
            ),
            (
                "192.0.2.1 connect_timeout: connect + timeout",
                send(false, true, true, None),
                cannot_reach(),
            ),
            (
                "lookup unanswered at the connect deadline (T-079, #106): dns (resolver record) + connect + timeout",
                send(true, true, true, None),
                FailureReason::NetworkUnavailable,
            ),
            (
                "lookup unanswered at a whole-request deadline below connect (T-079, #113): dns (resolver record) + timeout",
                send(true, false, true, None),
                FailureReason::NetworkUnavailable,
            ),
            (
                "connect, no io kind (TLS handshake)",
                send(false, true, false, None),
                cannot_reach(),
            ),
            (
                "silent listener: timeout only",
                send(false, false, true, None),
                server_timeout(),
            ),
            // Contract openai-transcription.md › Classification 5: a send error with
            // none of the flags (closed before a response, protocol error) is
            // UnexpectedResponse, also with an io kind that is not a network one.
            // Bite: the flagless Send arm mapped to Timeout or CannotReach, or
            // ConnectionReset treated as a network/connect kind.
            (
                "send, no flags, no io kind",
                send(false, false, false, None),
                FailureReason::UnexpectedResponse,
            ),
            (
                "send, no flags, io ConnectionReset",
                send(false, false, false, Some(ErrorKind::ConnectionReset)),
                FailureReason::UnexpectedResponse,
            ),
            (
                "stall mid-body",
                TransportError::BodyRead { timeout: true },
                server_timeout(),
            ),
            (
                "reset mid-body",
                TransportError::BodyRead { timeout: false },
                FailureReason::UnexpectedResponse,
            ),
            (
                "bad body",
                TransportError::BadBody,
                FailureReason::UnexpectedResponse,
            ),
            ("client setup", TransportError::Setup, cannot_reach()),
        ];
        let mut wrong = Vec::new();
        for (name, err, expected) in rows {
            let got = classify(&err, HOST);
            if got != expected {
                wrong.push(format!("{name}: {err:?} -> {got:?}, expected {expected:?}"));
            }
        }
        assert!(wrong.is_empty(), "misclassified:\n{}", wrong.join("\n"));
    }

    /// (code, message id, en text, ru text) per reason: data-model "FailureReason",
    /// contracts/messages.md, and the T-040 Investigation texts for the two
    /// decision-#44 reasons. Params as in `every_reason`.
    fn expected(r: &FailureReason) -> (&'static str, &'static str, &'static str, &'static str) {
        match r {
            FailureReason::InvalidApiKey => (
                "InvalidApiKey",
                "failure.invalid_api_key",
                "Invalid API key",
                "Неверный API-ключ",
            ),
            FailureReason::NetworkUnavailable => (
                "NetworkUnavailable",
                "failure.network_unavailable",
                "Network unavailable",
                "Сеть недоступна",
            ),
            FailureReason::CannotReach { .. } => (
                "CannotReach",
                "failure.cannot_reach",
                "Cannot reach api.example.com:8443",
                "Не удаётся подключиться к api.example.com:8443",
            ),
            FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            } => (
                "Timeout",
                "failure.timeout",
                "The server did not answer in time",
                "Сервер не ответил вовремя",
            ),
            // contracts/messages.md, decision #147 (T-106): the built-in engine's
            // timeout has its own text; the code stays "Timeout".
            FailureReason::Timeout {
                origin: TimeoutOrigin::Builtin,
            } => (
                "Timeout",
                "failure.local_timeout",
                "Transcription took too long",
                "Распознавание заняло слишком много времени",
            ),
            FailureReason::ServerError { .. } => (
                "ServerError",
                "failure.server_error",
                "Server error (HTTP 503)",
                "Ошибка сервера (HTTP 503)",
            ),
            FailureReason::UnexpectedResponse => (
                "UnexpectedResponse",
                "failure.unexpected_response",
                "Unexpected response from the server",
                "Неожиданный ответ сервера",
            ),
            FailureReason::KeyStoreUnavailable => (
                "KeyStoreUnavailable",
                "failure.key_store_unavailable",
                "The API key could not be read from Windows Credential Manager.",
                "Не удалось прочитать API-ключ из диспетчера учётных данных Windows.",
            ),
            FailureReason::EngineNotConfigured => (
                "EngineNotConfigured",
                "failure.engine_not_configured",
                "The transcription engine is not set up. Check the Engine settings.",
                "Движок распознавания не настроен. Проверьте настройки движка.",
            ),
            // contracts/messages.md (T-001).
            FailureReason::ClipboardUnavailable => (
                "ClipboardUnavailable",
                "failure.clipboard_unavailable",
                "Clipboard unavailable",
                "Буфер обмена недоступен",
            ),
            // contracts/messages.md: `failure.microphone_unavailable` with
            // `{reason}` = the `mic_reason.*` text of the cause (NoDevice here).
            FailureReason::MicrophoneUnavailable { .. } => (
                "MicrophoneUnavailable",
                "failure.microphone_unavailable",
                "Microphone unavailable: no input device",
                "Микрофон недоступен: нет устройства ввода",
            ),
            // spec 002 FR-011 (T-098).
            FailureReason::NoLocalModel => (
                "NoLocalModel",
                "failure.no_local_model",
                "No local model is downloaded. Choose a model in the Engine settings.",
                "Локальная модель не скачана. Выберите модель в настройках движка.",
            ),
            FailureReason::LocalEngineFailed => (
                "LocalEngineFailed",
                "failure.local_engine",
                "The built-in engine failed",
                "Ошибка встроенного движка",
            ),
        }
    }

    #[test]
    fn message_ids_per_reason() {
        // Each reason has its stable code, its own `failure.*` id declared with
        // messages! (so `message_ids_exist_in_both_catalogs` covers it), and that
        // id renders the contract text in en and ru with the reason's params.
        // Bite: a shared/wrong id, an id not in MESSAGE_IDS, a missing catalog
        // entry (text() falls back to the id), `host`/`status` not passed.
        let mut wrong = Vec::new();
        for r in every_reason() {
            let (code, id, en, ru) = expected(&r);
            if r.code() != code {
                wrong.push(format!("{r:?}: code {:?}, expected {code:?}", r.code()));
            }
            let got_id = serde_json::to_value(r.message_id()).unwrap_or_default();
            if got_id != serde_json::Value::String(id.to_string()) {
                wrong.push(format!("{r:?}: message id {got_id}, expected {id:?}"));
            }
            if !MESSAGE_IDS.contains(&r.message_id()) {
                wrong.push(format!("{r:?}: message id not declared with messages!"));
            }
            let params = r.message_params();
            let args: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            for (lang, want) in [(UiLanguage::En, en), (UiLanguage::Ru, ru)] {
                let got = text(lang, r.message_id(), &args);
                if got != want {
                    wrong.push(format!("{r:?} {lang:?}: {got:?}, expected {want:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn every_reason_covers_every_failure_message_id() {
        // T-168 r1#2: the exhaustive match in `every_reason` catches a new variant, not
        // a deleted entry. The ids the list reaches must be exactly the `failure.*`
        // catalog ids, less `failure.internal` (no reason maps to it).
        // Bite: a value deleted from `every_reason` (T-168 mutant 11).
        let name = |id: &crate::i18n::MessageId| -> String {
            serde_json::to_value(id)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let reached: std::collections::BTreeSet<String> = every_reason()
            .iter()
            .map(|r| name(&r.message_id()))
            .collect();
        let declared: std::collections::BTreeSet<String> = MESSAGE_IDS
            .iter()
            .map(name)
            .filter(|n| n.starts_with("failure.") && n != "failure.internal")
            .collect();
        assert!(!declared.is_empty(), "the catalog declares failure ids");
        assert_eq!(reached, declared);
    }

    #[test]
    fn retryable_table() {
        // data-model "FailureReason": every code from InvalidApiKey through
        // ClipboardUnavailable creates a pending recording; MicrophoneUnavailable
        // does not (no audio to retry). Written against every_reason, so a new
        // variant needs a row here. Bite: a constant answer, ClipboardUnavailable
        // or the decision-#44 reasons left out, MicrophoneUnavailable kept.
        let mut wrong = Vec::new();
        for r in every_reason() {
            let want = match r {
                FailureReason::InvalidApiKey
                | FailureReason::NetworkUnavailable
                | FailureReason::CannotReach { .. }
                | FailureReason::Timeout { .. }
                | FailureReason::ServerError { .. }
                | FailureReason::UnexpectedResponse
                | FailureReason::KeyStoreUnavailable
                | FailureReason::EngineNotConfigured
                | FailureReason::ClipboardUnavailable
                | FailureReason::NoLocalModel
                | FailureReason::LocalEngineFailed => true,
                FailureReason::MicrophoneUnavailable { .. } => false,
            };
            if r.retryable() != want {
                wrong.push(format!(
                    "{r:?}: retryable {}, expected {want}",
                    r.retryable()
                ));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn toast_action_table() {
        // T-246 (decisions #383 Q1/Q7): the one button a failure's toast carries. Only
        // NoLocalModel offers Open settings (Engine), whatever the pending audio; every
        // other retryable reason keeps Retry of its pending id (none without one);
        // MicrophoneUnavailable has no button. Written against every_reason, so a new
        // variant needs a row. Bite: NoLocalModel left on Retry, OpenSettings for
        // EngineNotConfigured or InvalidApiKey, Retry dropped for the others, a button
        // for MicrophoneUnavailable, the pending id ignored.
        use crate::platform::{PendingId, ToastAction};
        use crate::settings::gate::SettingsTab;
        let Some(id) = PendingId::from_toast_arg("retry:7") else {
            panic!("premise: parses")
        };
        let mut wrong = Vec::new();
        for r in every_reason() {
            for pending in [Some(id), None] {
                let want = match r {
                    FailureReason::NoLocalModel => {
                        Some(ToastAction::OpenSettings(SettingsTab::Engine))
                    }
                    FailureReason::MicrophoneUnavailable { .. } => None,
                    FailureReason::InvalidApiKey
                    | FailureReason::NetworkUnavailable
                    | FailureReason::CannotReach { .. }
                    | FailureReason::Timeout { .. }
                    | FailureReason::ServerError { .. }
                    | FailureReason::UnexpectedResponse
                    | FailureReason::KeyStoreUnavailable
                    | FailureReason::EngineNotConfigured
                    | FailureReason::ClipboardUnavailable
                    | FailureReason::LocalEngineFailed => pending.map(ToastAction::Retry),
                };
                let got = r.toast_action(pending);
                if got != want {
                    wrong.push(format!(
                        "{r:?} pending {pending:?}: {got:?}, expected {want:?}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn classify_timeouts_render_the_server_text() {
        // T-106 failure branch (decision #147): every timeout `classify` builds
        // (the HTTP engines: API, local server, post-processing chat, connection
        // test) keeps code "Timeout" and `failure.timeout`, "The server did not
        // answer in time" / "Сервер не ответил вовремя"; only the built-in
        // engine's abort renders `failure.local_timeout`. Bite: `classify`
        // building the built-in timeout, or `message_id` giving every Timeout the
        // new local text.
        for err in [
            send(false, false, true, None),
            TransportError::BodyRead { timeout: true },
        ] {
            let r = classify(&err, HOST);
            assert_eq!(r.code(), "Timeout", "{err:?}");
            assert_eq!(
                serde_json::to_value(r.message_id()).unwrap_or_default(),
                serde_json::Value::String("failure.timeout".to_string()),
                "{err:?}"
            );
            assert_eq!(
                text(UiLanguage::En, r.message_id(), &[]),
                "The server did not answer in time",
                "{err:?}"
            );
            assert_eq!(
                text(UiLanguage::Ru, r.message_id(), &[]),
                "Сервер не ответил вовремя",
                "{err:?}"
            );
        }
    }

    #[test]
    fn codes_are_distinct() {
        // Codes are what T-001's JobFinished event carries; two reasons with one
        // code cannot be told apart in the log. A code names a variant, not a
        // field value: the two `Timeout` origins share "Timeout" on purpose (the
        // log reason stays `Timeout`, spec 002 FR-019a, decision #147; the log
        // line has `engine=` beside it). So: one code per variant, and different
        // variants never share one. Bite: a shared fallback code; a per-origin
        // code ("LocalTimeout").
        let mut per_variant: Vec<(std::mem::Discriminant<FailureReason>, &str)> = Vec::new();
        for r in every_reason() {
            let (d, code) = (std::mem::discriminant(&r), r.code());
            assert!(!code.is_empty(), "{r:?}: empty code");
            match per_variant.iter().find(|(seen, _)| *seen == d) {
                Some((_, first)) => {
                    assert_eq!(*first, code, "{r:?}: code differs within its variant")
                }
                None => per_variant.push((d, code)),
            }
        }
        let codes: Vec<&str> = per_variant.iter().map(|(_, c)| *c).collect();
        let mut unique = codes.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), codes.len(), "codes not distinct: {codes:?}");
    }

    #[test]
    fn microphone_unavailable_renders_each_cause() {
        // contracts/messages.md: "Microphone unavailable: {reason}" with the
        // closed `mic_reason.*` set, in en and ru, one text per cause. Bite: one
        // reason text for every cause, the reason left as a raw placeholder or an
        // id, a cause rendered in the wrong language.
        let rows = [
            (
                MicCause::NoDevice,
                "no input device",
                "нет устройства ввода",
            ),
            (
                MicCause::AccessDenied,
                "access denied in Windows privacy settings",
                "доступ запрещён в настройках конфиденциальности Windows",
            ),
            (MicCause::Busy, "the device is busy", "устройство занято"),
            (
                MicCause::Other,
                "the device could not be opened",
                "не удалось открыть устройство",
            ),
        ];
        let mut wrong = Vec::new();
        for (cause, en, ru) in rows {
            let r = FailureReason::MicrophoneUnavailable { cause };
            let params = r.message_params();
            let args: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            for (lang, want) in [
                (UiLanguage::En, format!("Microphone unavailable: {en}")),
                (UiLanguage::Ru, format!("Микрофон недоступен: {ru}")),
            ] {
                let got = text(lang, r.message_id(), &args);
                if got != want {
                    wrong.push(format!("{cause:?} {lang:?}: {got:?}, expected {want:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }
}
