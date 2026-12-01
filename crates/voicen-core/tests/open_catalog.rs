//! T-187 (decisions #323 Q2): the catalog ids of the About open commands.
//!
//! Names (the Investigation's proposal, pinned here so the developer follows them):
//!
//! ```text
//! error.open_notices            UI-only id   EN "Cannot open the license list: {reason}"
//! error.open_url                UI-only id   EN "Cannot open the web page: {reason}"
//! open_reason.not_found | no_app | access_denied | other
//!                               Rust ids (declared with `messages!`, nested group), EN+RU,
//!                               no placeholder
//! ```
//!
//! Every lookup is by string over the catalog files and `MESSAGE_IDS`, so each test fails
//! by its own assertion while the ids are missing.

use voicen_core::i18n::{text, MessageId, UiLanguage, MESSAGE_IDS};

const EN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i18n/en.json"));
const RU: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i18n/ru.json"));

const ERROR_IDS: [&str; 2] = ["error.open_notices", "error.open_url"];
const REASON_IDS: [&str; 4] = [
    "open_reason.not_found",
    "open_reason.no_app",
    "open_reason.access_denied",
    "open_reason.other",
];

fn catalog(json: &str) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_str(json) {
        Ok(serde_json::Value::Object(map)) => map,
        other => panic!("catalog is not a JSON object: {other:?}"),
    }
}

fn own(json: &str, id: &str) -> Option<String> {
    catalog(json)
        .get(id)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn placeholders(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
        .collect();
    found.sort();
    found
}

fn declared(id: &str) -> Option<MessageId> {
    MESSAGE_IDS.iter().copied().find(|m| {
        serde_json::to_value(m)
            .ok()
            .and_then(|v| v.as_str().map(|s| s == id))
            .unwrap_or(false)
    })
}

#[test]
fn the_open_ids_have_a_text_in_both_languages_and_ru_is_its_own() {
    // Guarantee: the URL failure id, `error.open_notices` and the four open-reason ids are in
    // en.json and ru.json, non-empty, and the ru text is translated (differs from en and has
    // Cyrillic), not a copy. Bite: an id missing from one catalog, ru = en, an empty text.
    let mut wrong = Vec::new();
    for id in ERROR_IDS.iter().chain(REASON_IDS.iter()) {
        let (en, ru) = (own(EN, id), own(RU, id));
        match (&en, &ru) {
            (Some(e), Some(r)) if !e.trim().is_empty() && !r.trim().is_empty() => {
                if e == r || !r.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
                    wrong.push(format!("{id}: ru is not its own text ({r:?})"));
                }
            }
            _ => wrong.push(format!("{id}: en {en:?}, ru {ru:?}")),
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn only_the_two_error_ids_take_the_reason_placeholder() {
    // Guarantee: `{reason}` (and nothing else) on the two error ids, in both languages; the
    // reasons are plain texts (they are inserted as the `{reason}` value, one level deep).
    // Bite: a placeholder dropped or renamed in one language, a placeholder on a reason id.
    let mut wrong = Vec::new();
    for json in [EN, RU] {
        for id in ERROR_IDS {
            match own(json, id) {
                Some(t) if placeholders(&t) == ["reason"] => {}
                other => wrong.push(format!("{id}: {other:?}")),
            }
        }
        for id in REASON_IDS {
            match own(json, id) {
                Some(t) if placeholders(&t).is_empty() => {}
                other => wrong.push(format!("{id}: {other:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_english_notices_text_is_the_contracts() {
    // spec 006 contracts/ipc.md (#323 Q2): the EN text of the notices failure and the URL
    // failure. Bite: another wording.
    assert_eq!(
        own(EN, "error.open_notices").as_deref(),
        Some("Cannot open the license list: {reason}")
    );
    assert_eq!(
        own(EN, "error.open_url").as_deref(),
        Some("Cannot open the web page: {reason}")
    );
}

#[test]
fn the_reason_ids_are_declared_with_messages_as_nested_ids() {
    // Rust-produced ids are declared with `messages!` (so parity and existence checks cover
    // them) and are in the nested group, so `{reason}` renders the reason's text in the same
    // language, never the id (as `logs_reason.*`). The two error ids are UI-only: they are
    // not declared. Bite: a reason missing from `messages!`, a reason outside the nested
    // group (the notice would show "open_reason.no_app"), an error id declared (a
    // Rust id the shell never raises).
    let mut wrong = Vec::new();
    for id in REASON_IDS {
        if declared(id).is_none() {
            wrong.push(format!("{id}: not declared with messages!"));
        }
    }
    for id in ERROR_IDS {
        if declared(id).is_some() {
            wrong.push(format!("{id}: UI-only, but declared with messages!"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));

    let host = text(
        UiLanguage::En,
        voicen_core::i18n::ERROR_OPEN_LOGS_FOLDER,
        &[("reason", "open_reason.no_app")],
    );
    let reason_text = own(EN, "open_reason.no_app").unwrap_or_default();
    assert!(
        !reason_text.is_empty() && host.contains(&reason_text) && !host.contains("open_reason."),
        "a nested reason is not rendered as its text: {host:?}"
    );
    let host_ru = text(
        UiLanguage::Ru,
        voicen_core::i18n::ERROR_OPEN_LOGS_FOLDER,
        &[("reason", "open_reason.not_found")],
    );
    let reason_ru = own(RU, "open_reason.not_found").unwrap_or_default();
    assert!(
        !reason_ru.is_empty() && host_ru.contains(&reason_ru),
        "ru: {host_ru:?}"
    );
}
