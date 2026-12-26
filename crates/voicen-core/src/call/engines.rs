//! The engine of each call role (spec 008, contracts/core-subtitles.md "Engines"; T-307):
//! the role layer that turns a `CallRole` into its engine, its usability and the hosts to
//! announce, decided nowhere else (the task's invariant).
//!
//! The engine itself is built by the dictation factory's constructor
//! ([`crate::engine::http_engine_for`]), so the URL, key-slot and model rules have one
//! copy. This layer adds the role (each role reads its own `calls.subtitle_engine` or
//! `calls.final_engine`; `settings.engine` has no effect), the API key and model rules
//! and the "diarize" refusal for subtitles. The returned engine is both an
//! [`crate::engine::Engine`] and a [`crate::call::final_pass::TimedTranscriber`].
//!
//! The one announce step of a provider host (`announce_host`, crate-private) lives here
//! too: the call start and the final pass's gate go through it, so a host is checked,
//! shown and remembered once (T-308).

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::call::events::FailReason;
use crate::call::session::CallSettingsPort;
use crate::engine::openai::OpenAiCompatibleEngine;
use crate::engine::{http_engine_for, Engine};
use crate::failure::FailureReason;
use crate::secrets::CredentialStore; // the crate's secrets module, not a value: gitleaks:allow
use crate::settings::url::{provider_host_of, ProviderHost};
use crate::settings::{CallEngine, Settings};

/// A call role with an engine of its own (spec 008 data-model "Settings":
/// `subtitle_engine`, `final_engine`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallRole {
    /// Live subtitles (`calls.subtitle_engine`).
    Subtitles,
    /// The final pass (`calls.final_engine`).
    Final,
}

impl CallRole {
    /// The engine stored for the role.
    fn engine(self, settings: &Settings) -> CallEngine {
        match self {
            CallRole::Subtitles => settings.calls.subtitle_engine,
            CallRole::Final => settings.calls.final_engine,
        }
    }

    /// The stored base URL of the role's engine.
    fn base_url(self, settings: &Settings) -> &str {
        match self.engine(settings) {
            CallEngine::Api => &settings.api.base_url,
            CallEngine::LocalServer => &settings.local_server.base_url,
        }
    }
}

/// Whether the role's engine can be built: [`call_engine_for`] with the engine
/// dropped, so the two answer the same for every state (usable means exactly that an
/// engine is built). One key read.
pub fn call_engine_usable(
    settings: &Settings,
    creds: &dyn CredentialStore,
    role: CallRole,
) -> Result<(), FailReason> {
    call_engine_for(settings, creds, role).map(|_| ())
}

/// The role's engine, or why there is none.
///
/// Built through [`http_engine_for`] over the role's own engine: the address check
/// first (`EngineNotSetUp` for an empty, malformed, wrong-scheme or userinfo address,
/// no key read), then one key read on the engine's slot (a read error is the
/// retryable `Key`). On the built engine:
/// - the API engine needs a key and a model: no key, a blank key or a model blank
///   after trim is `EngineNotSetUp` (dictation's factory builds a keyless API engine
///   and sends no header; the call roles do not);
/// - a model whose name contains "diarize", in any case, is `EngineNotSetUp` for
///   [`CallRole::Subtitles`] with either engine; [`CallRole::Final`] keeps it;
/// - a local server needs neither a key nor a model (decisions #540).
pub fn call_engine_for(
    settings: &Settings,
    creds: &dyn CredentialStore,
    role: CallRole,
) -> Result<OpenAiCompatibleEngine, FailReason> {
    let engine = role.engine(settings);
    let built = http_engine_for(settings, creds, engine).map_err(build_reason)?;
    if engine == CallEngine::Api && (!built.has_key() || built.model().is_none()) {
        return Err(FailReason::EngineNotSetUp);
    }
    if role == CallRole::Subtitles
        && built
            .model()
            .is_some_and(|model| model.to_ascii_lowercase().contains("diarize"))
    {
        return Err(FailReason::EngineNotSetUp);
    }
    Ok(built)
}

/// Whether the engine [`call_engine_for`] built for a role is a local server (its
/// `kind()` is `"local_server"`). The final pass asks its pause port only for one (T-308:
/// Subtitles can share a local server, never the API engine). Answered from the engine
/// built, never from the role's settings field read again, so it cannot disagree with the
/// engine a pass sends to.
pub(crate) fn is_local_server(engine: &OpenAiCompatibleEngine) -> bool {
    engine.kind() == "local_server"
}

/// Why [`http_engine_for`] built nothing, as the call's reason (D5): no engine
/// (`EngineNotConfigured`) is `EngineNotSetUp`, a failed key read (`KeyStoreUnavailable`)
/// is the retryable `Key`. The constructor has no other reason; a later one would mean
/// no engine was set up all the same.
fn build_reason(reason: FailureReason) -> FailReason {
    match reason {
        FailureReason::EngineNotConfigured => FailReason::EngineNotSetUp,
        FailureReason::KeyStoreUnavailable => FailReason::Key,
        _ => FailReason::EngineNotSetUp,
    }
}

/// The hosts to announce for `roles`, in their order: [`provider_host_of`] of each
/// role's own stored address (the one rule: never a loopback host, never the text of an
/// invalid address), a host in `calls.warned_hosts` skipped, each host once. Takes no
/// credential store: a role whose engine is not usable still gives its host, as in 1a
/// (the notice is about where the audio would go).
pub fn hosts_to_announce(settings: &Settings, roles: &[CallRole]) -> Vec<ProviderHost> {
    let mut hosts: Vec<ProviderHost> = Vec::new();
    for role in roles {
        let Some(host) = provider_host_of(role.base_url(settings)) else {
            continue;
        };
        let known = settings
            .calls
            .warned_hosts
            .iter()
            .any(|h| h == host.as_str());
        if !known && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts
}

/// The process-wide lock of the announce step: one host is checked, shown and remembered
/// at a time, whoever asks. Lock order: the call session's lock, then this one, then the
/// settings service's save lock; the final pass takes no session lock, and a caller
/// holding this one takes neither of the others. The `meta_lock()` pattern of
/// [`crate::call::storage`].
static HOSTS_LOCK: Mutex<()> = Mutex::new(());

fn hosts_lock() -> MutexGuard<'static, ()> {
    HOSTS_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one announce step of a provider host (T-308; FR-030, FR-031), for the call start
/// ([`crate::call::session::CallSession::begin_call`]) and the final pass's gate alike.
///
/// Under [`hosts_lock`], over a **fresh** snapshot of `port` (not the caller's, which may
/// be older than a call start that announced the host meanwhile): a host already in
/// `calls.warned_hosts` gives nothing; otherwise `show` raises the notice, then the port
/// is asked to remember the host. A failed remember stops nothing: the caller's send or
/// call goes on, and the next pass or call announces the host again (FR-031). The lock
/// is held around a snapshot, a notice and one settings write only, never across a wait
/// on anything else.
pub(crate) fn announce_host(
    port: &dyn CallSettingsPort,
    host: &ProviderHost,
    show: impl FnOnce(&ProviderHost),
) {
    let _hosts = hosts_lock();
    let fresh = port.snapshot();
    if fresh.calls.warned_hosts.iter().any(|h| h == host.as_str()) {
        return;
    }
    show(host);
    let _ = port.remember_warned_host(host);
}

#[cfg(test)]
mod tests {
    use super::{call_engine_for, call_engine_usable, hosts_to_announce, CallRole};
    use crate::call::events::FailReason;
    use crate::engine::Engine;
    use crate::secrets::{
        CredentialCall, CredentialError, CredentialOp, FakeCredentialStore, KeySlot,
    };
    use crate::settings::url::provider_host_of;
    use crate::settings::{defaults, CallEngine, EngineKind, Settings};

    const KEY: &str = "sk-test-SECRET";
    const API_HOST: &str = "api.example.com";
    const LAN_HOST: &str = "192.168.1.5";
    const ROLES: [CallRole; 2] = [CallRole::Subtitles, CallRole::Final];
    const ENGINES: [CallEngine; 2] = [CallEngine::Api, CallEngine::LocalServer];

    /// Settings with every engine field set to a value of its own, so that a role that
    /// reads the wrong field shows: the API on `api.example.com` with `whisper-1`, the
    /// local server on `192.168.1.5` with `local-model`, the dictation engine unset.
    fn settings() -> Settings {
        let mut s = defaults(None);
        s.api.base_url = "https://api.example.com/v1".to_string();
        s.api.model = "whisper-1".to_string();
        s.local_server.base_url = "http://192.168.1.5:8000/v1".to_string();
        s.local_server.model = "local-model".to_string();
        s
    }

    /// Both roles set to `engine`.
    fn both_roles(mut s: Settings, engine: CallEngine) -> Settings {
        s.calls.subtitle_engine = engine;
        s.calls.final_engine = engine;
        s
    }

    fn address(s: &mut Settings, engine: CallEngine, text: &str) {
        match engine {
            CallEngine::Api => s.api.base_url = text.to_string(),
            CallEngine::LocalServer => s.local_server.base_url = text.to_string(),
        }
    }

    fn model(s: &mut Settings, engine: CallEngine, name: &str) {
        match engine {
            CallEngine::Api => s.api.model = name.to_string(),
            CallEngine::LocalServer => s.local_server.model = name.to_string(),
        }
    }

    fn slot(engine: CallEngine) -> KeySlot {
        match engine {
            CallEngine::Api => KeySlot::TranscriptionApi,
            CallEngine::LocalServer => KeySlot::LocalServer,
        }
    }

    fn read(slot: KeySlot) -> CredentialCall {
        CredentialCall {
            op: CredentialOp::Read,
            slot,
        }
    }

    fn kind_of(engine: CallEngine) -> &'static str {
        match engine {
            CallEngine::Api => "api",
            CallEngine::LocalServer => "local_server",
        }
    }

    fn model_of(s: &Settings, engine: CallEngine) -> &str {
        match engine {
            CallEngine::Api => &s.api.model,
            CallEngine::LocalServer => &s.local_server.model,
        }
    }

    /// [`hosts_to_announce`] as host texts, in its order.
    fn hosts(s: &Settings, roles: &[CallRole]) -> Vec<String> {
        hosts_to_announce(s, roles)
            .iter()
            .map(|host| host.as_str().to_string())
            .collect()
    }

    /// The text 1a writes into `calls.warned_hosts` for a base URL: [`provider_host_of`]
    /// of the stored address, as it is.
    fn remembered_by_1a(raw: &str) -> String {
        match provider_host_of(raw) {
            Some(host) => host.as_str().to_string(),
            None => panic!("no provider host in {raw}"),
        }
    }

    /// One usability case, both ways: `call_engine_usable` answers `expected`, and
    /// `call_engine_for` builds an engine exactly when it does (the invariant: usable
    /// means exactly that an engine is built), never two different answers.
    fn check(
        s: &Settings,
        creds: &FakeCredentialStore,
        role: CallRole,
        expected: Result<(), FailReason>,
    ) {
        assert_eq!(
            call_engine_usable(s, creds, role),
            expected,
            "usable, {role:?}"
        );
        assert_eq!(
            call_engine_for(s, creds, role).map(|_| ()),
            expected,
            "engine, {role:?}"
        );
    }

    // ---- Red test 1: each role follows its own field ----------------------------------

    #[test]
    fn each_role_follows_its_own_engine_field_and_the_dictation_engine_has_no_effect() {
        // T011, FR-003: the engine, its model and the key slot read come from the role's
        // own field (`calls.subtitle_engine`, `calls.final_engine`), whichever way the two
        // are set, and one key is read per build; `settings.engine`, the dictation choice,
        // changes nothing. Bite: a role served from `settings.engine` (Option C), the two
        // roles swapped, the key read from the other slot, two reads.
        for (subtitles, final_) in [
            (CallEngine::Api, CallEngine::LocalServer),
            (CallEngine::LocalServer, CallEngine::Api),
        ] {
            for dictation in [
                EngineKind::None,
                EngineKind::Api,
                EngineKind::LocalServer,
                EngineKind::BuiltinLocal,
            ] {
                let mut s = settings();
                s.engine = dictation;
                s.calls.subtitle_engine = subtitles;
                s.calls.final_engine = final_;
                for (role, engine) in [(CallRole::Subtitles, subtitles), (CallRole::Final, final_)]
                {
                    let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
                    let built = call_engine_for(&s, &creds, role);
                    assert_eq!(
                        built.as_ref().map(|e| e.kind()),
                        Ok(kind_of(engine)),
                        "{role:?}, dictation {dictation:?}"
                    );
                    assert_eq!(
                        built.as_ref().map(|e| e.model()),
                        Ok(Some(model_of(&s, engine))),
                        "{role:?}, dictation {dictation:?}"
                    );
                    assert_eq!(
                        creds.calls(),
                        vec![read(slot(engine))],
                        "{role:?}: one read, the role's slot"
                    );
                }
            }
        }
    }

    // ---- Red test 2: not usable -------------------------------------------------------

    #[test]
    fn an_engine_without_an_address_is_not_usable_for_either_role() {
        // Failure branch (T011): an empty or malformed address, or one with a password,
        // gives `EngineNotSetUp` for both roles and both engines, from `call_engine_usable`
        // and `call_engine_for` alike. Bite: a usable answer for a blank address, a
        // different reason for a malformed one.
        for engine in ENGINES {
            for raw in [
                "",
                "   ",
                "not a url",
                "ftp://192.168.1.5/v1",
                "https://u:p@example.com/v1",
            ] {
                let mut s = both_roles(settings(), engine);
                address(&mut s, engine, raw);
                let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
                for role in ROLES {
                    check(&s, &creds, role, Err(FailReason::EngineNotSetUp));
                }
            }
        }
    }

    #[test]
    fn the_api_engine_without_a_key_or_with_a_blank_key_is_not_usable_for_either_role() {
        // Failure branch (T011, D2): the API engine needs a key; `Ok(None)` and a blank
        // key are both `EngineNotSetUp`, for both roles. Bite: a keyless API engine built
        // as `engine_for` does for dictation; a blank key taken for a key.
        for key in [None, Some("   ")] {
            let s = both_roles(settings(), CallEngine::Api);
            let creds = match key {
                Some(blank) => {
                    FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, blank)
                }
                None => FakeCredentialStore::new(),
            };
            for role in ROLES {
                check(&s, &creds, role, Err(FailReason::EngineNotSetUp));
            }
        }
    }

    #[test]
    fn a_blank_api_model_is_not_usable_for_either_role() {
        // Failure branch (T011): the API engine needs a model name; empty and whitespace
        // are `EngineNotSetUp` for both roles.
        for name in ["", "  \t "] {
            let mut s = both_roles(settings(), CallEngine::Api);
            model(&mut s, CallEngine::Api, name);
            let creds = FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY);
            for role in ROLES {
                check(&s, &creds, role, Err(FailReason::EngineNotSetUp));
            }
        }
    }

    #[test]
    fn a_local_server_needs_neither_a_key_nor_a_model() {
        // T011, decisions #540: a local server with no key and no model name is usable for
        // both roles, reads its slot once and holds no model. Bite: the API model rule
        // applied to the local server, a key demanded.
        let mut s = both_roles(settings(), CallEngine::LocalServer);
        model(&mut s, CallEngine::LocalServer, "");
        let creds = FakeCredentialStore::new();
        for role in ROLES {
            check(&s, &creds, role, Ok(()));
            assert_eq!(
                call_engine_for(&s, &creds, role)
                    .as_ref()
                    .map(|e| e.model()),
                Ok(None),
                "{role:?}"
            );
        }
        // Every read was the local server's slot, never the API's (one per build: the
        // first test pins the count).
        assert!(!creds.calls().is_empty());
        assert!(
            creds
                .calls()
                .iter()
                .all(|c| *c == read(KeySlot::LocalServer)),
            "{:?}",
            creds.calls()
        );
    }

    #[test]
    fn a_key_store_error_is_key_for_either_role() {
        // Failure branch (T011, D5): a failing credential read is `FailReason::Key`, the
        // retryable reason, for both roles and both engines; no engine. Bite: the read
        // error taken for a missing key (`EngineNotSetUp`), or for no key (usable).
        for engine in ENGINES {
            let s = both_roles(settings(), engine);
            let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
            creds.fail(
                CredentialOp::Read,
                slot(engine),
                CredentialError { os_code: 1312 },
            );
            for role in ROLES {
                check(&s, &creds, role, Err(FailReason::Key));
            }
        }
    }

    // ---- Red test 3: "diarize" --------------------------------------------------------

    #[test]
    fn diarize_is_refused_for_subtitles_with_either_engine_and_kept_for_the_final() {
        // T011, R7: a model whose name contains "diarize", in any case and after trim, is
        // `EngineNotSetUp` for Subtitles with the API engine and with the local server; the
        // Final role keeps it. Bite: the test on the raw name, one case only, the refusal
        // for one engine, the refusal for the Final role.
        for engine in ENGINES {
            for name in [
                "gpt-4o-transcribe-diarize",
                "Whisper-DIARIZE-tiny",
                "  whisper-diarize  ",
            ] {
                let mut s = both_roles(settings(), engine);
                model(&mut s, engine, name);
                let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
                check(
                    &s,
                    &creds,
                    CallRole::Subtitles,
                    Err(FailReason::EngineNotSetUp),
                );
                check(&s, &creds, CallRole::Final, Ok(()));
            }
            // Control: the same engines without "diarize" are usable for Subtitles.
            let s = both_roles(settings(), engine);
            let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
            check(&s, &creds, CallRole::Subtitles, Ok(()));
        }
    }

    // ---- Red test 4: the trimmed model ------------------------------------------------

    #[test]
    fn a_model_with_spaces_around_it_is_held_trimmed() {
        // T011, T-169: the model rule is the settings layer's: spaces around a name are
        // not part of it, for both engines and both roles. Bite: the raw name sent.
        for engine in ENGINES {
            let mut s = both_roles(settings(), engine);
            model(&mut s, engine, "  the-model \t");
            let creds = FakeCredentialStore::new().with_key(slot(engine), KEY);
            for role in ROLES {
                assert_eq!(
                    call_engine_for(&s, &creds, role)
                        .as_ref()
                        .map(|e| e.model()),
                    Ok(Some("the-model")),
                    "{role:?}, {engine:?}"
                );
            }
        }
    }

    // ---- The invariant ----------------------------------------------------------------

    #[test]
    fn usable_means_exactly_that_an_engine_is_built() {
        // The task's invariant, over every state the other tests name: `call_engine_usable`
        // and `call_engine_for` never disagree, whichever role, engine, address, key,
        // model or key-store state. Bite: `call_engine_usable` with a rule of its own.
        let mut cases: Vec<(Settings, FakeCredentialStore)> = vec![
            (
                both_roles(settings(), CallEngine::Api),
                FakeCredentialStore::new(),
            ),
            (
                both_roles(settings(), CallEngine::Api),
                FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY),
            ),
            (
                both_roles(settings(), CallEngine::LocalServer),
                FakeCredentialStore::new(),
            ),
        ];
        let mut blank = both_roles(settings(), CallEngine::Api);
        address(&mut blank, CallEngine::Api, "");
        cases.push((
            blank,
            FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY),
        ));
        let mut no_model = both_roles(settings(), CallEngine::Api);
        model(&mut no_model, CallEngine::Api, "");
        cases.push((
            no_model,
            FakeCredentialStore::new().with_key(KeySlot::TranscriptionApi, KEY),
        ));
        let mut diarize = both_roles(settings(), CallEngine::LocalServer);
        model(&mut diarize, CallEngine::LocalServer, "X-Diarize");
        cases.push((diarize, FakeCredentialStore::new()));
        let failing = FakeCredentialStore::new();
        failing.fail(
            CredentialOp::Read,
            KeySlot::TranscriptionApi,
            CredentialError { os_code: 1312 },
        );
        cases.push((both_roles(settings(), CallEngine::Api), failing));
        for (s, creds) in &cases {
            for role in ROLES {
                assert_eq!(
                    call_engine_usable(s, creds, role),
                    call_engine_for(s, creds, role).map(|_| ()),
                    "{role:?}"
                );
            }
        }
    }

    // ---- Red test 5: hosts ------------------------------------------------------------

    #[test]
    fn a_loopback_host_is_announced_by_neither_role() {
        // T011, R8, #465: a host on this computer is never announced, for both roles and
        // both engines, whatever its form. Bite: the loopback rule missing or kept for
        // one form only.
        for engine in ENGINES {
            for raw in [
                "http://localhost:8000/v1",
                "http://127.0.0.1:8000/v1",
                "http://127.5.4.3:8000/v1",
                "http://[::1]:8000/v1",
            ] {
                let mut s = both_roles(settings(), engine);
                address(&mut s, engine, raw);
                assert_eq!(hosts(&s, &ROLES), Vec::<String>::new(), "{raw}");
            }
        }
    }

    #[test]
    fn a_lan_host_is_announced() {
        // T011: `192.168.1.5` is a provider: announced for a role whose engine is there,
        // with neither port nor path.
        for engine in ENGINES {
            let mut s = both_roles(settings(), engine);
            address(&mut s, engine, "http://192.168.1.5:8000/v1");
            for role in ROLES {
                assert_eq!(hosts(&s, &[role]), vec![LAN_HOST.to_string()], "{role:?}");
            }
        }
        let s = both_roles(settings(), CallEngine::Api);
        assert_eq!(hosts(&s, &[CallRole::Final]), vec![API_HOST.to_string()]);
        // No role asked, no host.
        assert_eq!(hosts(&s, &[]), Vec::<String>::new());
    }

    #[test]
    fn one_host_used_by_both_roles_is_announced_once() {
        // T011, #465: once per host, not per engine or model: both roles on the same host,
        // by different addresses (port, scheme, path) and with different models, give one
        // entry, whichever order the roles come in. Bite: one entry per role.
        let mut s = settings();
        s.calls.subtitle_engine = CallEngine::Api;
        s.calls.final_engine = CallEngine::LocalServer;
        s.api.base_url = "https://192.168.1.5:8443/v1".to_string();
        s.local_server.base_url = "http://192.168.1.5:8000/v1".to_string();
        assert_eq!(
            hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
            vec![LAN_HOST.to_string()]
        );
        assert_eq!(
            hosts(&s, &[CallRole::Final, CallRole::Subtitles]),
            vec![LAN_HOST.to_string()]
        );
        // Both roles on the API engine at the same host: still one.
        let s = both_roles(settings(), CallEngine::Api);
        assert_eq!(hosts(&s, &ROLES), vec![API_HOST.to_string()]);
    }

    #[test]
    fn two_hosts_are_announced_in_the_order_of_the_roles() {
        // T011: two roles on two hosts give two entries, in the order the roles are
        // passed; the final pass alone gives the final engine's host.
        let mut s = settings();
        s.calls.subtitle_engine = CallEngine::Api;
        s.calls.final_engine = CallEngine::LocalServer;
        assert_eq!(
            hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
            vec![API_HOST.to_string(), LAN_HOST.to_string()]
        );
        assert_eq!(
            hosts(&s, &[CallRole::Final, CallRole::Subtitles]),
            vec![LAN_HOST.to_string(), API_HOST.to_string()]
        );
        assert_eq!(hosts(&s, &[CallRole::Final]), vec![LAN_HOST.to_string()]);
    }

    #[test]
    fn another_model_on_a_warned_host_is_not_announced_again() {
        // T011, #465: a host in `calls.warned_hosts` is announced again by neither role,
        // whatever model is set on it; an entry for another host silences nothing.
        let mut s = settings();
        s.calls.subtitle_engine = CallEngine::Api;
        s.calls.final_engine = CallEngine::LocalServer;
        s.api.base_url = "http://192.168.1.5:8000/v1".to_string();
        s.calls.warned_hosts = vec![LAN_HOST.to_string()];
        model(&mut s, CallEngine::Api, "another-model");
        model(&mut s, CallEngine::LocalServer, "yet-another");
        assert_eq!(
            hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
            Vec::<String>::new()
        );
        s.calls.warned_hosts = vec!["10.0.0.9".to_string()];
        assert_eq!(
            hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
            vec![LAN_HOST.to_string()]
        );
    }

    #[test]
    fn a_warned_hosts_entry_written_by_1a_silences_its_host() {
        // T011: hosts announced in 1a stay announced: the entry 1a writes for the API
        // address (`provider_host_of` of it, as it is) silences that host for both roles,
        // also when the address changes its port, path or scheme.
        let mut s = both_roles(settings(), CallEngine::Api);
        s.calls.warned_hosts = vec![remembered_by_1a("https://api.example.com/v1")];
        assert_eq!(hosts(&s, &ROLES), Vec::<String>::new());
        s.api.base_url = "http://api.example.com:8080/other".to_string();
        assert_eq!(hosts(&s, &ROLES), Vec::<String>::new());
    }

    #[test]
    fn an_invalid_address_gives_no_host() {
        // T011: a role whose address is empty, malformed or carries a password gives no
        // host, while the other role's host is still announced.
        for raw in [
            "",
            "   ",
            "not a url",
            "ftp://192.168.1.5/v1",
            "https://u:p@example.com/v1",
        ] {
            let mut s = settings();
            s.calls.subtitle_engine = CallEngine::Api;
            s.calls.final_engine = CallEngine::LocalServer;
            address(&mut s, CallEngine::LocalServer, raw);
            assert_eq!(hosts(&s, &[CallRole::Final]), Vec::<String>::new(), "{raw}");
            assert_eq!(
                hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
                vec![API_HOST.to_string()],
                "{raw}"
            );
            let mut s = settings();
            s.calls.subtitle_engine = CallEngine::Api;
            s.calls.final_engine = CallEngine::LocalServer;
            address(&mut s, CallEngine::Api, raw);
            assert_eq!(
                hosts(&s, &[CallRole::Subtitles, CallRole::Final]),
                vec![LAN_HOST.to_string()],
                "{raw}"
            );
        }
    }
}
