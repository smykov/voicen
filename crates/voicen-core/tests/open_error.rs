//! T-187 (decisions #323): `OpenError`, the wire error of the About open commands
//! (`open_logs_folder`, `open_third_party_notices`, `open_project_page`), and the
//! project-URL constant.
//!
//! The API these tests pin (the developer builds it; the skeleton in the tree has the
//! signatures and `todo!()` bodies, so each test is red by that panic or by its
//! assertion, not by a compile error):
//!
//! ```text
//! voicen_core::diag::OpenError { code, reason: MessageId }   // Serialize
//!     ::logs(dir: &Path, err: &io::Error) -> OpenError   // reason = LogsUnwritableReason::of(dir, err).message_id()
//!     ::target(err: &io::Error) -> OpenError             // reason = one of the four open_reason.* ids
//! voicen_core::build_info::PROJECT_URL: &str
//! ```
//!
//! Wire: `{"code":"cannot_open","reason":"<catalog id>"}` and nothing else. The
//! reasons come from closed maps: no path, URL or OS text is ever in the value (#45).

use std::io;

use serde_json::{json, Value};
use voicen_core::build_info::PROJECT_URL;
use voicen_core::diag::{LogsUnwritableReason, OpenError};
use voicen_core::i18n::MESSAGE_IDS;
use voicen_core::test_support::TempDir;

fn wire(error: &OpenError) -> Value {
    serde_json::to_value(error).unwrap_or_else(|e| panic!("OpenError serializes: {e}"))
}

fn reason_of(error: &OpenError) -> String {
    wire(error)
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no string reason in {:?}", wire(error)))
        .to_string()
}

fn declared_ids() -> Vec<String> {
    MESSAGE_IDS
        .iter()
        .map(|id| {
            serde_json::to_value(id)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        })
        .collect()
}

/// A cross-platform error whose kind is what the test says (never an OS answer).
fn kind(k: io::ErrorKind) -> io::Error {
    io::Error::from(k)
}

#[test]
fn the_logs_error_is_exactly_code_and_reason_on_the_wire() {
    // Guarantee: the contract's shape `{code:"cannot_open", reason}` and nothing else (no
    // `file`, no `message`, no path). Bite: `code` spelt `cannotOpen`/`CannotOpen`, a third
    // field (a path, the OS text), `reason` serialized as a struct.
    let dir = TempDir::new();
    let error = OpenError::logs(dir.path(), &kind(io::ErrorKind::PermissionDenied));
    assert_eq!(
        wire(&error),
        json!({"code": "cannot_open", "reason": "logs_reason.permission_denied"})
    );
}

#[test]
fn the_target_error_is_exactly_code_and_reason_on_the_wire() {
    // Same shape for the notices and the project page. Bite: as above, and a constructor
    // that gives another code.
    let error = OpenError::target(&kind(io::ErrorKind::NotFound));
    assert_eq!(
        wire(&error),
        json!({"code": "cannot_open", "reason": "open_reason.not_found"})
    );
}

#[test]
fn the_logs_constructor_uses_the_one_logs_reason_map() {
    // Invariant I1: the command's reason is the tray notice's reason, `LogsUnwritableReason::of`
    // (core's one io::Error -> logs_reason map), never a second map. Checked as a property over
    // kinds and over a path that is a file, with the literal pinned for the common ones.
    // Bite: a second map in `logs` (an `open_reason.*` id, `logs_reason.other` for everything),
    // the `dir` ignored (a file at the path is `not_a_directory`).
    let dir = TempDir::new();
    let file = dir.path().join("a-file");
    std::fs::write(&file, b"x").expect("write the file");
    let kinds = [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::StorageFull,
        io::ErrorKind::NotFound,
        io::ErrorKind::AlreadyExists,
        io::ErrorKind::TimedOut,
        io::ErrorKind::InvalidInput,
    ];
    for path in [dir.path(), file.as_path()] {
        for k in kinds {
            let err = kind(k);
            let want = serde_json::to_value(LogsUnwritableReason::of(path, &err).message_id())
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                wire(&OpenError::logs(path, &err)),
                json!({"code": "cannot_open", "reason": want}),
                "{k:?} at {path:?}"
            );
        }
    }
    assert_eq!(
        reason_of(&OpenError::logs(
            dir.path(),
            &kind(io::ErrorKind::PermissionDenied)
        )),
        "logs_reason.permission_denied"
    );
    assert_eq!(
        reason_of(&OpenError::logs(&file, &kind(io::ErrorKind::AlreadyExists))),
        "logs_reason.not_a_directory"
    );
    assert_eq!(
        reason_of(&OpenError::logs(
            dir.path(),
            &io::Error::from_raw_os_error(1234)
        )),
        "logs_reason.other"
    );
}

#[test]
fn the_target_constructor_maps_not_found_denied_no_association_and_the_rest() {
    // Residual proposal of the Investigation: four reasons for the notices file and the URL.
    // NotFound -> not_found, PermissionDenied -> access_denied, raw Win32 1155
    // (ERROR_NO_ASSOCIATION) -> no_app, anything else -> other (the code is not shown).
    // Bite: a constant, `logs_reason.*` ids reused, 1155 falling to `other`, any unknown kind
    // mapped to `not_found`, the raw code compared before the kind so a kind is lost.
    let cases: [(io::Error, &str); 7] = [
        (kind(io::ErrorKind::NotFound), "open_reason.not_found"),
        (
            kind(io::ErrorKind::PermissionDenied),
            "open_reason.access_denied",
        ),
        (io::Error::from_raw_os_error(1155), "open_reason.no_app"),
        (io::Error::from_raw_os_error(1234), "open_reason.other"),
        (kind(io::ErrorKind::InvalidInput), "open_reason.other"),
        (kind(io::ErrorKind::TimedOut), "open_reason.other"),
        (io::Error::other("anything"), "open_reason.other"),
    ];
    for (err, want) in cases {
        assert_eq!(reason_of(&OpenError::target(&err)), want, "{err:?}");
    }
}

#[test]
fn every_reason_is_a_declared_catalog_id_and_carries_no_path_or_os_text() {
    // Invariant I3 (the property): over every error the constructors can be given, the
    // wire value holds only the two fixed keys and a reason that is a `messages!`-declared id
    // (so the UI renders it; "declared in messages!" for Rust-produced ids), and no canary
    // from the path or from the error's own text. Bite: the error's Display or the path
    // formatted into the reason, an id outside MESSAGE_IDS (an undeclared open_reason.*).
    let canary = "canary-T187-secret";
    let dir = TempDir::new();
    let under = dir.path().join(canary);
    let declared = declared_ids();
    let errors = [
        io::Error::new(io::ErrorKind::PermissionDenied, canary),
        io::Error::new(io::ErrorKind::NotFound, canary),
        io::Error::other(format!("C:\\Users\\{canary}\\x")),
        io::Error::from_raw_os_error(1155),
        io::Error::from_raw_os_error(1234),
    ];
    let mut all = Vec::new();
    for err in &errors {
        all.push(OpenError::logs(&under, err));
        all.push(OpenError::target(err));
    }
    for error in &all {
        let value = wire(error);
        let object = value
            .as_object()
            .unwrap_or_else(|| panic!("not an object: {value}"));
        assert_eq!(object.len(), 2, "{value}");
        let reason = reason_of(error);
        assert!(declared.contains(&reason), "{reason} is not in MESSAGE_IDS");
        let text = value.to_string();
        assert!(
            !text.contains(canary) && !text.contains('\\') && !text.contains("C:"),
            "path or OS text in {text}"
        );
    }
}

#[test]
fn the_project_url_is_the_https_repository_page_without_a_query() {
    // Invariant I2/I3: one https project-URL constant is the only URL that reaches the
    // shell. Bite: an empty constant, `http://`, a query or fragment (tracking), a trailing
    // space, a URL with credentials.
    assert_eq!(PROJECT_URL, "https://github.com/smykov/voicen");
    assert!(PROJECT_URL.starts_with("https://"));
    assert!(!PROJECT_URL.contains('?') && !PROJECT_URL.contains('#'));
    assert!(!PROJECT_URL.contains('@') && !PROJECT_URL.contains(char::is_whitespace));
}
