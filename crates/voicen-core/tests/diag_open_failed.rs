//! T-187: the log lines of a failed `open_third_party_notices` / `open_project_page`.
//!
//! The shell writes one `LogEvent::Warning { kind, os_code }` per failed open
//! (`src-tauri/tests/open_commands.rs` pins the shell side). This file pins the closed tags,
//! the level and that the line carries the kind and the OS code only (no path, no URL).
//!
//! Pinned API (the developer builds it): `diag::WarningKind::NoticesOpenFailed` (literal
//! `notices_open_failed`) and `diag::WarningKind::ProjectPageOpenFailed` (literal
//! `project_page_open_failed`), WARN, formatted by the existing
//! `warning kind=<kind> [os_code=<n>]` arm. Adding the variants also makes the wildcard-free
//! tables of `diag_format.rs` (`all_warning_kinds`, count 22 -> 24) and `diag_support`
//! (`WARNING_KINDS`) list them; that extension is part of this task, not a weakening.
//!
//! Expected red today: `no variant NoticesOpenFailed in WarningKind` (the missing API).

mod diag_support;

use diag_support::{at, parsed, NOON_UTC, WARNING_KINDS};
use voicen_core::diag::{format_line, LogEvent, WarningKind};

/// `"<LEVEL> <message>"` of an event: what follows the 29-character timestamp.
fn level_and_body(event: &LogEvent) -> String {
    let raw = format_line(at(NOON_UTC, 0), 0, event);
    let line = parsed(&raw);
    assert_eq!(line.ts.len(), 29, "{raw}");
    raw.get(30..)
        .unwrap_or_else(|| panic!("short line {raw:?}"))
        .to_string()
}

#[test]
fn a_failed_notices_open_is_one_warn_line_with_the_closed_tag_and_the_os_code() {
    // Acceptance 4: `notices_open_failed`, WARN, with and without an OS code, nothing else.
    // Bite: a literal swapped with the project page's or the logs folder's, INFO instead of
    // WARN, the code dropped, a free-text field appended.
    assert_eq!(
        level_and_body(&LogEvent::Warning {
            kind: WarningKind::NoticesOpenFailed,
            os_code: None,
        }),
        "WARN warning kind=notices_open_failed"
    );
    assert_eq!(
        level_and_body(&LogEvent::Warning {
            kind: WarningKind::NoticesOpenFailed,
            os_code: Some(1155),
        }),
        "WARN warning kind=notices_open_failed os_code=1155"
    );
}

#[test]
fn a_failed_project_page_open_is_one_warn_line_with_the_closed_tag_and_the_os_code() {
    // Acceptance 4: `project_page_open_failed`; the line holds no URL or host.
    assert_eq!(
        level_and_body(&LogEvent::Warning {
            kind: WarningKind::ProjectPageOpenFailed,
            os_code: None,
        }),
        "WARN warning kind=project_page_open_failed"
    );
    assert_eq!(
        level_and_body(&LogEvent::Warning {
            kind: WarningKind::ProjectPageOpenFailed,
            os_code: Some(5),
        }),
        "WARN warning kind=project_page_open_failed os_code=5"
    );
}

#[test]
fn both_literals_are_in_the_closed_warning_set() {
    // The grammar check of every log line takes its closed values from
    // `diag_support::WARNING_KINDS` (and so the install smoke's validator). Bite: a literal
    // in the formatter that the closed set does not know.
    for literal in [
        "notices_open_failed",
        "project_page_open_failed",
        "indicator_page_late",
    ] {
        assert!(
            WARNING_KINDS.contains(&literal),
            "WARNING_KINDS lacks {literal}"
        );
    }
    assert_eq!(
        WARNING_KINDS.len(),
        27,
        "the closed set: 24 kinds after T-187, model_idle_failed (T-245) the 25th, toast_arg_rejected (T-246) the 26th, indicator_page_late (T-270) the 27th"
    );
}
