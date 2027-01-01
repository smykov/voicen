//! The tray icon's menu, tooltips and icons (T-052; spec 001 FR-001, FR-008 /
//! FR-028; spec 004 FR-013; spec 007 FR-003, FR-006; contracts/messages.md `tray.*`).
//!
//! The one table the shell's tray adapter (`src-tauri/src/tray.rs`) renders: which
//! rows the menu has and in which order (with their mark and enabled flag), the id
//! each item carries (its `MenuEvent` id), the catalog id of each row's text and of
//! each state's tooltip, and which of the four icons a state shows. The shell renders
//! the texts with [`i18n::text`](crate::i18n::text) in the settings' `ui_language` and
//! maps a clicked id back with [`TrayAction::from_id`]; it decides nothing itself
//! (P-010).
//!
//! The dictation side of the tray's state is the controller's ([`TrayState`], derived
//! by `RecordingController`, published by the dictation session together with
//! `retry_available`); [`shown`] combines it with the call side, one [`CallTray`] value:
//! the call session's recording flag, and the Subtitles state once the shell passes one
//! (`subtitles: None` until T-323: the menu is then exactly the one without Subtitles).
//! Nothing here keeps state.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use crate::i18n::{self, MessageId};
use crate::recording::TrayState;

/// An item of the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayAction {
    /// "Call" > "Record": the check item that starts or stops recording a call
    /// (spec 007 FR-003).
    CallRecord,
    /// "Call" > "Subtitles": the check item that turns the subtitles window on or off
    /// (spec 008 G07, T-309). A row only while a Subtitles state is passed.
    CallSubtitles,
    /// "Call" > "Let clicks through": the check item of the subtitles window's
    /// click-through flag (T-304, T-309). A row only while Subtitles is on.
    CallClickThrough,
    /// "Call" > "Stop": stops the call recording.
    CallStop,
    /// "Calls": opens the calls list.
    OpenCalls,
    /// "Settings": the settings window to the front on the tab it shows, or opened
    /// on Engine when none is open (OQ-11 Q2 default).
    OpenSettings,
    /// "History": opens the transcript history window (spec 005 FR-005, FR-013;
    /// T-022). The shell builds it on its own opener thread.
    OpenHistory,
    /// "Open logs folder": the logs folder in Explorer, created when missing
    /// (T-071; spec 006 FR-017). The shell opens it off the main thread.
    OpenLogs,
    /// "Retry last failed dictation" (T-007, FR-11): shown only while
    /// `retry_available`; the shell routes it to `DictationSession::retry(at, None)`
    /// off the main thread (T-210).
    Retry,
    /// "Exit": ends the process (the only user exit, T-052 invariant 4).
    Exit,
}

impl TrayAction {
    /// The menu item id (`MenuEvent.id`): a closed set of `[a-z_]+` words, one per
    /// action.
    pub fn as_str(self) -> &'static str {
        match self {
            TrayAction::CallRecord => "call_record",
            TrayAction::CallSubtitles => "call_subtitles",
            TrayAction::CallClickThrough => "call_click_through",
            TrayAction::CallStop => "call_stop",
            TrayAction::OpenCalls => "calls",
            TrayAction::OpenSettings => "settings",
            TrayAction::OpenHistory => "history",
            TrayAction::OpenLogs => "open_logs",
            TrayAction::Retry => "retry",
            TrayAction::Exit => "exit",
        }
    }

    /// The action whose [`as_str`](Self::as_str) is `id`; `None` for any other id.
    pub fn from_id(id: &str) -> Option<TrayAction> {
        ALL.into_iter().find(|action| action.as_str() == id)
    }

    /// The catalog id of the item's text (contracts/messages.md).
    pub fn label(self) -> MessageId {
        match self {
            TrayAction::CallRecord => i18n::TRAY_CALL_RECORD,
            TrayAction::CallSubtitles => i18n::TRAY_CALL_SUBTITLES,
            TrayAction::CallClickThrough => i18n::TRAY_CALL_CLICK_THROUGH,
            TrayAction::CallStop => i18n::TRAY_CALL_STOP,
            TrayAction::OpenCalls => i18n::TRAY_CALLS,
            TrayAction::OpenSettings => i18n::TRAY_SETTINGS,
            TrayAction::OpenHistory => i18n::TRAY_HISTORY,
            TrayAction::OpenLogs => i18n::TRAY_OPEN_LOGS,
            TrayAction::Retry => i18n::TRAY_RETRY_LAST,
            TrayAction::Exit => i18n::TRAY_EXIT,
        }
    }
}

/// Every action, so [`TrayAction::from_id`] maps back exactly the ids
/// [`TrayAction::as_str`] gives (a new variant is added here and to `as_str`).
const ALL: [TrayAction; 10] = [
    TrayAction::CallRecord,
    TrayAction::CallSubtitles,
    TrayAction::CallClickThrough,
    TrayAction::CallStop,
    TrayAction::OpenCalls,
    TrayAction::OpenSettings,
    TrayAction::OpenHistory,
    TrayAction::OpenLogs,
    TrayAction::Retry,
    TrayAction::Exit,
];

/// The four tray icons (OQ-11 Q1 default: the app icon plain, with a red dot, with
/// an amber "!", with an amber "!" and a key mark). The shell embeds one image per
/// kind. `TrayState::CallRecording` shares the red dot (decision #197 D4);
/// `TrayState::Subtitles` the plain one (decision #469).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayIconKind {
    Idle,
    Recording,
    Error,
    HotkeyError,
}

/// A row of the tray menu.
#[derive(Debug, Clone, PartialEq)]
pub enum TrayRow {
    /// A plain item.
    Item { action: TrayAction, enabled: bool },
    /// An item with a check mark.
    Check {
        action: TrayAction,
        checked: bool,
        enabled: bool,
    },
    /// A submenu; it carries no action, so no click maps to it.
    Submenu {
        label: MessageId,
        rows: Vec<TrayRow>,
    },
}

/// The call side of the tray's input (T-309, spec 008 G07): whether a call is being
/// recorded, and the Subtitles window's state once the shell passes one. `subtitles:
/// None` means "not offered": the menu is exactly the one without Subtitles (tasks.md:
/// the row is not in the tray before G21), which is every build's until T-323.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallTray {
    pub recording: bool,
    pub subtitles: Option<SubtitlesTray>,
}

/// The subtitles window's state as the tray needs it: `on` is the Subtitles row's
/// mark, half of Stop's enabled flag and the `Subtitles` tooltip state; `click_through`
/// is the "Let clicks through" row's mark, a row only while `on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubtitlesTray {
    pub on: bool,
    pub click_through: bool,
}

/// The menu rows, top to bottom (decision #197 D2, D3; T-309 for the Subtitles rows):
/// "Call" > {"Record", checked iff `call.recording`; with a Subtitles state
/// (`call.subtitles = Some`): "Subtitles", checked iff `on`, and while `on` also "Let
/// clicks through", checked iff `click_through`; "Stop", enabled iff `recording` or
/// `on`}, "Calls", Settings, History (spec 005, T-022), Open logs folder, Retry
/// (enabled, only while `retry_available`; T-007), Exit last. Without a Subtitles
/// state the submenu is today's: Record and Stop by `recording` alone. The table can
/// only enable the Stop row; what a click ends is the session's (T-323).
/// `retry_available` is the session's (the pending slot, dictation-session.md). Pure.
pub fn menu(retry_available: bool, call: CallTray) -> Vec<TrayRow> {
    let item = |action| TrayRow::Item {
        action,
        enabled: true,
    };
    let on = call.subtitles.is_some_and(|s| s.on);
    let mut call_rows = vec![TrayRow::Check {
        action: TrayAction::CallRecord,
        checked: call.recording,
        enabled: true,
    }];
    if let Some(SubtitlesTray { click_through, .. }) = call.subtitles {
        call_rows.push(TrayRow::Check {
            action: TrayAction::CallSubtitles,
            checked: on,
            enabled: true,
        });
        if on {
            call_rows.push(TrayRow::Check {
                action: TrayAction::CallClickThrough,
                checked: click_through,
                enabled: true,
            });
        }
    }
    call_rows.push(TrayRow::Item {
        action: TrayAction::CallStop,
        enabled: call.recording || on,
    });
    let mut rows = vec![
        TrayRow::Submenu {
            label: i18n::TRAY_CALL,
            rows: call_rows,
        },
        item(TrayAction::OpenCalls),
        item(TrayAction::OpenSettings),
        item(TrayAction::OpenHistory),
        item(TrayAction::OpenLogs),
    ];
    if retry_available {
        rows.push(item(TrayAction::Retry));
    }
    rows.push(item(TrayAction::Exit));
    rows
}

/// The state the tray shows for the dictation session's state and the call side
/// (spec 007 FR-006; decision #553 for Subtitles): dictation `HotkeyError` > dictation
/// `Recording` > `CallRecording` while `call.recording` > dictation `Error` >
/// `Subtitles` while a Subtitles state says `on` > `Idle`. Error stays above Subtitles
/// because Subtitles shows the usual icon, which would hide a failed dictation.
/// `HotkeyError` is shown iff `dictation` is `HotkeyError`, so no call-side input can
/// produce it (FR-004). The dictation controller never produces `CallRecording` or
/// `Subtitles`; passed in with the call side off, they show `Idle`. Pure.
pub fn shown(dictation: TrayState, call: CallTray) -> TrayState {
    let on = call.subtitles.is_some_and(|s| s.on);
    match (dictation, call.recording) {
        (TrayState::HotkeyError, _) => TrayState::HotkeyError,
        (TrayState::Recording, _) => TrayState::Recording,
        (_, true) => TrayState::CallRecording,
        (TrayState::Error, false) => TrayState::Error,
        (TrayState::Idle | TrayState::CallRecording | TrayState::Subtitles, false) => {
            if on {
                TrayState::Subtitles
            } else {
                TrayState::Idle
            }
        }
    }
}

/// The catalog id of the tooltip `state` shows. Pure.
pub fn tooltip(state: TrayState) -> MessageId {
    match state {
        TrayState::Idle => i18n::TRAY_TOOLTIP_IDLE,
        TrayState::Recording => i18n::TRAY_TOOLTIP_RECORDING,
        TrayState::CallRecording => i18n::TRAY_TOOLTIP_CALL_RECORDING,
        TrayState::Subtitles => i18n::TRAY_TOOLTIP_SUBTITLES,
        TrayState::Error => i18n::TRAY_TOOLTIP_ERROR,
        TrayState::HotkeyError => i18n::TRAY_TOOLTIP_HOTKEY_ERROR,
    }
}

/// The icon `state` shows. Pure.
pub fn icon(state: TrayState) -> TrayIconKind {
    match state {
        TrayState::Idle | TrayState::Subtitles => TrayIconKind::Idle,
        TrayState::Recording | TrayState::CallRecording => TrayIconKind::Recording,
        TrayState::Error => TrayIconKind::Error,
        TrayState::HotkeyError => TrayIconKind::HotkeyError,
    }
}

#[cfg(test)]
mod tests {
    //! T-052 red-test table row 1 (core half; Linux gate). Expected ids and texts are
    //! spelled here from contracts/messages.md (lines 32-40), not derived from the
    //! code under test. The catalog side of every id is also checked by
    //! `i18n::tests::message_ids_exist_in_both_catalogs` through `MESSAGE_IDS`.

    use std::collections::BTreeSet;

    use serde_json::Value;

    use super::*;
    use crate::i18n::{self, UiLanguage, MESSAGE_IDS};

    /// Every tray state, by a wildcard-free match: a new variant fails to compile
    /// here until it is added to the tables below.
    fn all_states() -> [TrayState; 6] {
        let all = [
            TrayState::Idle,
            TrayState::Recording,
            TrayState::CallRecording,
            TrayState::Subtitles,
            TrayState::Error,
            TrayState::HotkeyError,
        ];
        for state in all {
            match state {
                TrayState::Idle
                | TrayState::Recording
                | TrayState::CallRecording
                | TrayState::Subtitles
                | TrayState::Error
                | TrayState::HotkeyError => {}
            }
        }
        all
    }

    /// Every menu action, by a wildcard-free match (as above).
    fn all_actions() -> [TrayAction; 10] {
        let all = [
            TrayAction::CallRecord,
            TrayAction::CallStop,
            TrayAction::CallSubtitles,
            TrayAction::CallClickThrough,
            TrayAction::OpenCalls,
            TrayAction::OpenSettings,
            TrayAction::OpenHistory,
            TrayAction::OpenLogs,
            TrayAction::Retry,
            TrayAction::Exit,
        ];
        for action in all {
            match action {
                TrayAction::CallRecord
                | TrayAction::CallStop
                | TrayAction::CallSubtitles
                | TrayAction::CallClickThrough
                | TrayAction::OpenCalls
                | TrayAction::OpenSettings
                | TrayAction::OpenHistory
                | TrayAction::OpenLogs
                | TrayAction::Retry
                | TrayAction::Exit => {}
            }
        }
        all
    }

    // ---- T-309 (spec 008 G07): the call side of the tray's input ----

    /// The call side as the shell passes it until T-323: no Subtitles state, so the
    /// Subtitles rows are not offered (tasks.md: Subtitles is not in the tray before
    /// G21) and the menu is today's.
    fn call(recording: bool) -> CallTray {
        CallTray {
            recording,
            subtitles: None,
        }
    }

    /// The call side with a Subtitles state.
    fn call_with(recording: bool, on: bool, click_through: bool) -> CallTray {
        CallTray {
            recording,
            subtitles: Some(SubtitlesTray { on, click_through }),
        }
    }

    /// Every call-side input: `recording` x {no state, off, on} x `click_through` (the
    /// flag only with a state). Ten values.
    fn all_calls() -> Vec<CallTray> {
        let mut all = vec![call(false), call(true)];
        for recording in [false, true] {
            for on in [false, true] {
                for click_through in [false, true] {
                    all.push(call_with(recording, on, click_through));
                }
            }
        }
        assert_eq!(all.len(), 10);
        all
    }

    /// The rows of the menu's one submenu; panics when the first row is not it.
    fn submenu_rows(rows: &[TrayRow]) -> &[TrayRow] {
        match rows.split_first() {
            Some((TrayRow::Submenu { rows, .. }, _)) => rows,
            Some((other, _)) => panic!("the first row is not the Call submenu: {other:?}"),
            None => panic!("an empty menu"),
        }
    }

    /// The enabled flag of the Call submenu's Stop row; `None` unless exactly one such
    /// row is in the submenu.
    fn stop_enabled(rows: &[TrayRow]) -> Option<bool> {
        let mut found = Vec::new();
        for row in submenu_rows(rows) {
            if let TrayRow::Item {
                action: TrayAction::CallStop,
                enabled,
            } = row
            {
                found.push(*enabled);
            }
        }
        match found.as_slice() {
            [enabled] => Some(*enabled),
            _ => None,
        }
    }

    /// The id string of `id` (its wire form; the field is private to `i18n`).
    fn id_str(id: MessageId) -> String {
        match serde_json::to_value(id) {
            Ok(Value::String(s)) => s,
            other => panic!("a MessageId serialized as {other:?}"),
        }
    }

    /// The expected menu, spelled out from the specs, not derived from the code under
    /// test: decision #197 D2/D3 for the rows, T-309 (decisions #541, #553) for the
    /// call side. "Call" > {Record, checked iff `recording`; [Subtitles, checked iff
    /// `on`, only with a Subtitles state; "Let clicks through", checked iff
    /// `click_through`, only while Subtitles is on]; Stop, enabled iff `recording` or
    /// `on`}, "Calls", Settings, History, Open logs folder, [Retry], Exit last. Without
    /// a Subtitles state the submenu is today's two rows.
    fn want_menu(retry_available: bool, call: CallTray) -> Vec<TrayRow> {
        let mut submenu = vec![TrayRow::Check {
            action: TrayAction::CallRecord,
            checked: call.recording,
            enabled: true,
        }];
        let on = match call.subtitles {
            Some(SubtitlesTray { on, click_through }) => {
                submenu.push(TrayRow::Check {
                    action: TrayAction::CallSubtitles,
                    checked: on,
                    enabled: true,
                });
                if on {
                    submenu.push(TrayRow::Check {
                        action: TrayAction::CallClickThrough,
                        checked: click_through,
                        enabled: true,
                    });
                }
                on
            }
            None => false,
        };
        submenu.push(TrayRow::Item {
            action: TrayAction::CallStop,
            enabled: call.recording || on,
        });
        // The closure is named `plain`, not as in `menu`: the T-122 catalog's Calls-row
        // mutant replaces that one line of `menu` and must find it exactly once.
        let plain = |action| TrayRow::Item {
            action,
            enabled: true,
        };
        let mut rows = vec![
            TrayRow::Submenu {
                label: i18n::TRAY_CALL,
                rows: submenu,
            },
            plain(TrayAction::OpenCalls),
            plain(TrayAction::OpenSettings),
            plain(TrayAction::OpenHistory),
            plain(TrayAction::OpenLogs),
        ];
        if retry_available {
            rows.push(plain(TrayAction::Retry));
        }
        rows.push(plain(TrayAction::Exit));
        rows
    }

    #[test]
    fn menu_is_call_submenu_calls_settings_history_open_logs_then_exit_for_every_input_pair() {
        // Spec 007 FR-003, decision #197 D2/D3: Submenu "Call" {Record = Check,
        // checked iff call_recording; Stop = Item, enabled iff call_recording},
        // "Calls", Settings, Open logs folder, Exit last; for both values of
        // retry_available (T-007 changes the `true` rows) and of every call-side
        // input (T-309: the recording flag x the Subtitles state).
        // Bite: Record's mark inverted or constant, Stop always enabled, the order
        // changed (Exit no longer last), a row missing, Record outside the submenu,
        // the call input ignored.
        for retry in [false, true] {
            for call in all_calls() {
                assert_eq!(
                    menu(retry, call),
                    want_menu(retry, call),
                    "retry_available = {retry}, {call:?}"
                );
            }
        }
    }

    #[test]
    fn without_a_subtitles_state_the_menu_offers_no_subtitles_row() {
        // T-309 Acceptance 2: "The shell passes no Subtitles state here, so today's
        // menu is unchanged" (tasks.md: Subtitles is not in the tray before G21).
        // Bite: the rows shown with `None` (a dead row in every build until T-323,
        // option B), Stop enabled by nothing.
        for retry in [false, true] {
            for recording in [false, true] {
                let rows = menu(retry, call(recording));
                let flat = format!("{rows:?}");
                assert!(!flat.contains("Subtitles"), "{rows:?}");
                assert!(!flat.contains("ClickThrough"), "{rows:?}");
                assert_eq!(
                    stop_enabled(&rows),
                    Some(recording),
                    "retry = {retry}, recording = {recording}"
                );
                assert_eq!(rows, want_menu(retry, call(recording)));
            }
        }
    }

    #[test]
    fn a_subtitles_state_adds_two_check_rows_and_the_click_through_row_only_while_subtitles_is_on()
    {
        // T-309 Acceptance 2: with a Subtitles state the Call submenu is Record,
        // Subtitles (check), "Let clicks through" (check, only while Subtitles is on),
        // Stop. Each new row has its own mark (Subtitles': `on`; click-through's:
        // `click_through`); Record's mark is `recording` whatever Subtitles does.
        // Spelled row by row, not through `want_menu`. Bite: the click-through row
        // shown while Subtitles is off, missing while on, its mark = `on` or
        // `recording`, Subtitles' mark = `recording`, Record's mark following
        // Subtitles, a new row disabled, after Stop or outside the submenu.
        for retry in [false, true] {
            for recording in [false, true] {
                for on in [false, true] {
                    for click_through in [false, true] {
                        let call = call_with(recording, on, click_through);
                        let rows = menu(retry, call);
                        let sub = submenu_rows(&rows);
                        let record = TrayRow::Check {
                            action: TrayAction::CallRecord,
                            checked: recording,
                            enabled: true,
                        };
                        let subtitles = TrayRow::Check {
                            action: TrayAction::CallSubtitles,
                            checked: on,
                            enabled: true,
                        };
                        let through = TrayRow::Check {
                            action: TrayAction::CallClickThrough,
                            checked: click_through,
                            enabled: true,
                        };
                        let stop = TrayRow::Item {
                            action: TrayAction::CallStop,
                            enabled: recording || on,
                        };
                        let want: Vec<TrayRow> = if on {
                            vec![record, subtitles, through, stop]
                        } else {
                            vec![record, subtitles, stop]
                        };
                        assert_eq!(sub, want.as_slice(), "retry = {retry}, {call:?}");
                        // The rows after the submenu are today's, Retry included.
                        assert_eq!(rows.len(), if retry { 7 } else { 6 }, "{call:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn stop_is_enabled_iff_record_or_subtitles_is_on() {
        // T-309 Acceptance 2: enabled in each of the three "something is on" cases,
        // disabled with both off; the click-through flag decides nothing; without a
        // Subtitles state, as today: iff recording. (That a click ends both is T-323.)
        // Bite: Stop enabled by `recording` only, by `on` only, by `click_through`,
        // always, never.
        for retry in [false, true] {
            for recording in [false, true] {
                assert_eq!(
                    stop_enabled(&menu(retry, call(recording))),
                    Some(recording),
                    "retry = {retry}, recording = {recording}"
                );
                for on in [false, true] {
                    for click_through in [false, true] {
                        let call = call_with(recording, on, click_through);
                        assert_eq!(
                            stop_enabled(&menu(retry, call)),
                            Some(recording || on),
                            "retry = {retry}, {call:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_new_items_have_their_ids_and_map_back() {
        // T-309: `call_subtitles` / `tray.call.subtitles` and `call_click_through` /
        // `tray.call.click_through` (the words the shell's `on_menu_event` maps back).
        // Bite: another spelling, the two swapped, an id missing from ALL (the click
        // does nothing), a near-miss mapped to an action.
        assert_eq!(TrayAction::CallSubtitles.as_str(), "call_subtitles");
        assert_eq!(
            TrayAction::from_id("call_subtitles"),
            Some(TrayAction::CallSubtitles)
        );
        assert_eq!(TrayAction::CallClickThrough.as_str(), "call_click_through");
        assert_eq!(
            TrayAction::from_id("call_click_through"),
            Some(TrayAction::CallClickThrough)
        );
        for unknown in [
            "subtitles",
            "click_through",
            "call_let_clicks_through",
            "CallSubtitles",
            "call_subtitles_off",
        ] {
            assert_eq!(TrayAction::from_id(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn menu_item_ids_are_distinct_words_that_map_back_to_their_action() {
        // The shell gives each item `as_str` as its MenuEvent id and maps a click
        // back with `from_id` (one table, P-010). Bite: an empty id or one with a
        // character outside [a-z_], two items sharing an id (a Settings click
        // exiting), `from_id` mapping an id to another action, or an unknown id
        // (another task's item, a stray event) mapped to an action.
        let ids: Vec<&str> = all_actions().iter().map(|a| a.as_str()).collect();
        for (action, id) in all_actions().iter().zip(&ids) {
            assert!(
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "{action:?}: {id:?} is not a [a-z_]+ id"
            );
            assert_eq!(TrayAction::from_id(id), Some(*action), "{action:?}: {id:?}");
        }
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "ids not distinct: {ids:?}");
        for unknown in [
            "",
            "Exit",
            "SETTINGS",
            "OPEN_LOGS",
            "open_logs_folder",
            "logs",
            "Retry",
            "retry_last",
            "History",
            "open_history",
            "call",
            "record",
            "stop",
            "CALLS",
            " exit",
        ] {
            assert_eq!(
                TrayAction::from_id(unknown),
                None,
                "{unknown:?} is not an item of the menu"
            );
        }
    }

    #[test]
    fn retry_is_an_enabled_item_directly_before_exit_only_while_a_retry_is_available() {
        // T-007 Acceptance (tray; FR-11: "Retry last failed dictation" in the tray menu,
        // dictation-session.md: `retry_available` is the pending slot): with the slot
        // full, Retry sits directly before Exit (after Open logs folder) and is enabled;
        // with it empty there is no Retry row anywhere, nested rows included. Every
        // call-side input (T-309: the recording flag x the Subtitles state). Bite:
        // Retry always present or never, after Exit, before Open logs, disabled
        // instead of absent, `retry_available` read inverted, Retry put inside the
        // Call submenu.
        for call in all_calls() {
            let with = menu(true, call);
            let n = with.len();
            let Some((exit, rest)) = with.split_last() else {
                panic!("{call:?}: empty menu");
            };
            let Some((retry, head)) = rest.split_last() else {
                panic!("{call:?}: no row before Exit: {with:?}");
            };
            assert_eq!(
                *retry,
                TrayRow::Item {
                    action: TrayAction::Retry,
                    enabled: true
                },
                "{call:?}: {with:?}"
            );
            assert_eq!(
                *exit,
                TrayRow::Item {
                    action: TrayAction::Exit,
                    enabled: true
                }
            );
            let plain = want_menu(false, call);
            assert_eq!(Some(head), plain.get(..n.saturating_sub(2)));
            let without = menu(false, call);
            let flat = format!("{without:?}");
            assert!(!flat.contains("Retry"), "{without:?}");
            assert_eq!(without.len(), n - 1);
        }
    }

    #[test]
    fn the_retry_item_has_id_retry_and_maps_back() {
        // T-007: the Retry item carries the MenuEvent id `retry` and `from_id` maps it
        // back (the shell routes the click to `DictationSession::retry(at, None)`).
        // Bite: another spelling (`retry_last`), `ALL` without Retry (the click does
        // nothing), Retry mapping to another action.
        assert_eq!(TrayAction::Retry.as_str(), "retry");
        assert_eq!(TrayAction::from_id("retry"), Some(TrayAction::Retry));
    }

    #[test]
    fn the_open_logs_item_has_id_open_logs_and_maps_back() {
        // T-071: the Open logs folder item carries the MenuEvent id `open_logs` (the
        // word the shell's `on_menu_event` maps back, and the id T-052's tests held
        // as "another task's item"), and that id maps back to OpenLogs only. Bite:
        // another spelling (`logs`, `open_logs_folder`), or `from_id("open_logs")`
        // missing from ALL (the click would do nothing).
        assert_eq!(TrayAction::OpenLogs.as_str(), "open_logs");
        assert_eq!(TrayAction::from_id("open_logs"), Some(TrayAction::OpenLogs));
    }

    #[test]
    fn the_history_item_has_id_history_and_sits_between_settings_and_open_logs() {
        // T-022 (spec 005 FR-013, spec 001 FR-001, decision #197): the History item
        // carries the MenuEvent id `history`, maps back to OpenHistory only, is an
        // enabled item right after Settings and right before Open logs folder for
        // every input pair, and its text is `tray.history` (History / История).
        // Bite: another spelling, `ALL` without it (the click does nothing), the
        // row missing, after Open logs, disabled, inside the Call submenu, a wrong
        // catalog id or text.
        assert_eq!(TrayAction::OpenHistory.as_str(), "history");
        assert_eq!(
            TrayAction::from_id("history"),
            Some(TrayAction::OpenHistory)
        );
        assert_eq!(id_str(TrayAction::OpenHistory.label()), "tray.history");
        assert!(MESSAGE_IDS.contains(&TrayAction::OpenHistory.label()));
        assert_eq!(
            i18n::text(UiLanguage::En, TrayAction::OpenHistory.label(), &[]),
            "History"
        );
        assert_eq!(
            i18n::text(UiLanguage::Ru, TrayAction::OpenHistory.label(), &[]),
            "История"
        );
        for retry in [false, true] {
            for call in all_calls() {
                let rows = menu(retry, call);
                let positions: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        matches!(
                            r,
                            TrayRow::Item {
                                action: TrayAction::OpenHistory,
                                ..
                            }
                        )
                    })
                    .map(|(i, _)| i)
                    .collect();
                let Some(&at) = positions.first() else {
                    panic!("no History row: {rows:?}")
                };
                assert_eq!(positions.len(), 1, "{rows:?}");
                assert_eq!(
                    rows.get(at.wrapping_sub(1)),
                    Some(&TrayRow::Item {
                        action: TrayAction::OpenSettings,
                        enabled: true
                    }),
                    "retry = {retry}, {call:?}"
                );
                assert_eq!(
                    rows.get(at + 1),
                    Some(&TrayRow::Item {
                        action: TrayAction::OpenLogs,
                        enabled: true
                    }),
                    "retry = {retry}, {call:?}"
                );
            }
        }
    }

    #[test]
    fn menu_item_labels_are_the_contract_ids_and_declared() {
        // contracts/messages.md:32, :36 and the tray.open_logs row (T-071); the two
        // Subtitles rows (T-309). Declared in MESSAGE_IDS, so the catalog
        // test checks both catalogs. Bite: a wrong id (`tray.open_settings`), the
        // two items swapped, or an id built outside the `messages!` list.
        let table = [
            (TrayAction::CallRecord, "tray.call.record"),
            (TrayAction::CallStop, "tray.call.stop"),
            (TrayAction::CallSubtitles, "tray.call.subtitles"),
            (TrayAction::CallClickThrough, "tray.call.click_through"),
            (TrayAction::OpenCalls, "tray.calls"),
            (TrayAction::OpenSettings, "tray.settings"),
            (TrayAction::OpenHistory, "tray.history"),
            (TrayAction::OpenLogs, "tray.open_logs"),
            (TrayAction::Retry, "tray.retry_last"),
            (TrayAction::Exit, "tray.exit"),
        ];
        assert_eq!(table.map(|(a, _)| a), all_actions());
        for (action, expected) in table {
            let label = action.label();
            assert_eq!(id_str(label), expected, "{action:?}");
            assert!(
                MESSAGE_IDS.contains(&label),
                "{expected} is not in MESSAGE_IDS"
            );
        }
    }

    #[test]
    fn each_state_has_its_own_tooltip_id_from_the_contract() {
        // contracts/messages.md:37-40 (FR-008 / FR-028: the tooltip names the state);
        // `tray.tooltip.subtitles` (T-309). Bite: a state without a tooltip, two
        // states sharing one (Error and HotkeyError told apart only by the icon), a
        // wrong id, or an id that is not declared.
        let table = [
            (TrayState::Idle, "tray.tooltip.idle"),
            (TrayState::Recording, "tray.tooltip.recording"),
            (TrayState::CallRecording, "tray.tooltip.call_recording"),
            (TrayState::Subtitles, "tray.tooltip.subtitles"),
            (TrayState::Error, "tray.tooltip.error"),
            (TrayState::HotkeyError, "tray.tooltip.hotkey_error"),
        ];
        assert_eq!(table.map(|(s, _)| s), all_states());
        for (state, expected) in table {
            let id = tooltip(state);
            assert_eq!(id_str(id), expected, "{state:?}");
            assert!(
                MESSAGE_IDS.contains(&id),
                "{expected} is not in MESSAGE_IDS"
            );
        }
    }

    #[test]
    fn tray_texts_are_the_contract_texts_in_en_and_ru() {
        // i18n conformance of the new ids (contracts/messages.md:32-40; the Subtitles
        // rows and tooltip: T-309, decisions #469 and #541), through the embedded
        // catalogs the shell renders with. Bite: an id missing from a catalog (rendered
        // as the id itself, or ru falling back to the English text), or a text that is
        // not the contract's. "Voicen" is the product name in both languages (T-005);
        // the Subtitles tooltip is the one that does not start with "Voicen".
        let rows: [(MessageId, &str, &str); 16] = [
            (i18n::TRAY_CALL, "Call", "Звонок"),
            (TrayAction::CallRecord.label(), "Record", "Записать"),
            (TrayAction::CallSubtitles.label(), "Subtitles", "Субтитры"),
            (
                TrayAction::CallClickThrough.label(),
                "Let clicks through",
                "Пропускать щелчки мыши",
            ),
            (TrayAction::CallStop.label(), "Stop", "Остановить"),
            (TrayAction::OpenCalls.label(), "Calls", "Звонки"),
            (
                tooltip(TrayState::Subtitles),
                "Subtitles are on",
                "Субтитры включены",
            ),
            (
                tooltip(TrayState::CallRecording),
                "Voicen — recording a call",
                "Voicen — запись звонка",
            ),
            (TrayAction::OpenSettings.label(), "Settings", "Настройки"),
            (
                TrayAction::OpenLogs.label(),
                "Open logs folder",
                "Открыть папку журналов",
            ),
            (
                TrayAction::Retry.label(),
                "Retry last failed dictation",
                "Повторить последнюю неудачную диктовку",
            ),
            (TrayAction::Exit.label(), "Exit", "Выход"),
            (tooltip(TrayState::Idle), "Voicen", "Voicen"),
            (
                tooltip(TrayState::Recording),
                "Voicen — recording",
                "Voicen — запись",
            ),
            (
                tooltip(TrayState::Error),
                "Voicen — last dictation failed",
                "Voicen — последняя диктовка не удалась",
            ),
            (
                tooltip(TrayState::HotkeyError),
                "Voicen — hotkey not registered",
                "Voicen — сочетание клавиш не зарегистрировано",
            ),
        ];
        for (id, en, ru) in rows {
            assert_eq!(i18n::text(UiLanguage::En, id, &[]), en, "{} en", id_str(id));
            assert_eq!(i18n::text(UiLanguage::Ru, id, &[]), ru, "{} ru", id_str(id));
        }
    }

    #[test]
    fn each_state_shows_its_own_icon() {
        // OQ-11 Q1 default: four icon variants for six states, so Error and
        // HotkeyError are visible without hovering; `CallRecording` shares the
        // Recording image (decision #197 D4); `Subtitles` shows the usual icon
        // (decision #469, T-309). Bite: Error or HotkeyError shown with the idle
        // icon, Recording not marked, CallRecording with its own or the idle icon,
        // Subtitles with a marked icon, any other two states sharing an icon.
        let table = [
            (TrayState::Idle, TrayIconKind::Idle),
            (TrayState::Recording, TrayIconKind::Recording),
            (TrayState::CallRecording, TrayIconKind::Recording),
            (TrayState::Subtitles, TrayIconKind::Idle),
            (TrayState::Error, TrayIconKind::Error),
            (TrayState::HotkeyError, TrayIconKind::HotkeyError),
        ];
        assert_eq!(table.map(|(s, _)| s), all_states());
        for (state, expected) in table {
            assert_eq!(icon(state), expected, "{state:?}");
        }
    }

    #[test]
    fn menu_submenu_label_is_the_call_id_and_rows_are_in_message_ids() {
        // contracts/ipc.md `tray.call`: the menu has exactly one submenu, its text id is
        // declared, and every leaf action in it is declared and has the id `as_str` maps
        // back. Bite: a menu with no submenu (T-227: the old loop passed vacuously), two
        // submenus, a submenu with another label, an undeclared id, a submenu without rows.
        // T-309: the count is 2 without a Subtitles state (Record and Stop, today's
        // menu), 3 with Subtitles off (the Subtitles row), 4 with it on (the
        // "Let clicks through" row too).
        for call in all_calls() {
            let submenus: Vec<(MessageId, Vec<TrayRow>)> = menu(false, call)
                .into_iter()
                .filter_map(|row| match row {
                    TrayRow::Submenu { label, rows } => Some((label, rows)),
                    _ => None,
                })
                .collect();
            let [(label, rows)] = submenus.as_slice() else {
                panic!("exactly one submenu row ({call:?}): {submenus:?}");
            };
            assert_eq!(id_str(*label), "tray.call");
            assert!(MESSAGE_IDS.contains(label));
            let want = match call.subtitles {
                None => 2,
                Some(SubtitlesTray { on: false, .. }) => 3,
                Some(SubtitlesTray { on: true, .. }) => 4,
            };
            assert_eq!(rows.len(), want, "{call:?}: {rows:?}");
            for row in rows {
                let action = match row {
                    TrayRow::Item { action, .. } | TrayRow::Check { action, .. } => *action,
                    TrayRow::Submenu { .. } => panic!("a nested submenu: {row:?}"),
                };
                assert!(MESSAGE_IDS.contains(&action.label()), "{action:?}");
                assert_eq!(TrayAction::from_id(action.as_str()), Some(action));
            }
        }
    }

    #[test]
    fn shown_follows_fr006_precedence_over_every_dictation_and_call_state() {
        // Spec 007 FR-006: dictation HotkeyError > dictation Recording >
        // CallRecording > Error > Idle. All 4 x 2 values spelled out, without a
        // Subtitles state (the shell's input until T-323): today's table unchanged.
        // Bite: CallRecording above dictation Recording or HotkeyError, below Error,
        // the flag ignored, a dictation state ignored.
        use TrayState::{
            CallRecording as C, Error as E, HotkeyError as H, Idle as I, Recording as R,
        };
        let table = [
            (I, false, I),
            (I, true, C),
            (R, false, R),
            (R, true, R),
            (E, false, E),
            (E, true, C),
            (H, false, H),
            (H, true, H),
        ];
        for (dictation, recording, want) in table {
            assert_eq!(
                shown(dictation, call(recording)),
                want,
                "dictation {dictation:?}, recording {recording}"
            );
        }
    }

    #[test]
    fn shown_follows_the_precedence_with_subtitles_above_idle_and_below_error_over_every_input() {
        // T-309 Acceptance 3 (decision #553 Q2): HotkeyError > Recording > CallRecording
        // > Error > Subtitles > Idle. Every dictation state x (recording, on), the
        // click-through flag both ways (it decides nothing here). Bite: Subtitles above
        // Error (a failed dictation hidden behind the usual icon), Subtitles above
        // CallRecording, Idle shown with only Subtitles on, Subtitles shown with it
        // off, a dictation state ignored.
        use TrayState::{
            CallRecording as C, Error as E, HotkeyError as H, Idle as I, Recording as R,
            Subtitles as S,
        };
        let table = [
            (I, false, false, I),
            (I, false, true, S),
            (I, true, false, C),
            (I, true, true, C),
            (R, false, false, R),
            (R, false, true, R),
            (R, true, false, R),
            (R, true, true, R),
            (C, false, false, I),
            (C, false, true, S),
            (C, true, false, C),
            (C, true, true, C),
            (E, false, false, E),
            (E, false, true, E),
            (E, true, false, C),
            (E, true, true, C),
            (H, false, false, H),
            (H, false, true, H),
            (H, true, false, H),
            (H, true, true, H),
        ];
        for (dictation, recording, on, want) in table {
            for click_through in [false, true] {
                let call = call_with(recording, on, click_through);
                assert_eq!(
                    shown(dictation, call),
                    want,
                    "dictation {dictation:?}, {call:?}"
                );
            }
        }
    }

    #[test]
    fn the_subtitles_state_has_its_own_tooltip_id_the_decided_texts_and_the_idle_icon() {
        // T-309 Acceptance 4 (decision #469): the usual icon; tooltip
        // "Subtitles are on" / "Субтитры включены", the one tray tooltip that does not
        // start with "Voicen"; id `tray.tooltip.subtitles`. Bite: a recording or error
        // icon, another state's id, an id not declared, a "Voicen" prefix, a ru text
        // that is the English one.
        let id = tooltip(TrayState::Subtitles);
        assert_eq!(id_str(id), "tray.tooltip.subtitles");
        assert!(
            MESSAGE_IDS.contains(&id),
            "tray.tooltip.subtitles is not in MESSAGE_IDS"
        );
        assert_eq!(i18n::text(UiLanguage::En, id, &[]), "Subtitles are on");
        assert_eq!(i18n::text(UiLanguage::Ru, id, &[]), "Субтитры включены");
        assert_eq!(icon(TrayState::Subtitles), TrayIconKind::Idle);
        for other in all_states() {
            if other != TrayState::Subtitles {
                assert_ne!(tooltip(other), id, "{other:?} shares the Subtitles tooltip");
            }
        }
    }

    #[test]
    fn with_only_subtitles_on_the_tray_shows_the_usual_icon_and_the_subtitles_tooltip() {
        // T-309 Acceptance 4 through `shown`: nothing recording, Subtitles on (either
        // click-through flag) -> `Subtitles`, whose icon is the usual one and whose
        // tooltip reads "Subtitles are on" / "Субтитры включены". Bite: Idle shown with
        // only Subtitles on (a state `shown` never returns), CallRecording, a
        // different icon or tooltip for the state `shown` returned.
        for click_through in [false, true] {
            let state = shown(TrayState::Idle, call_with(false, true, click_through));
            assert_eq!(
                state,
                TrayState::Subtitles,
                "click_through = {click_through}"
            );
            assert_eq!(icon(state), TrayIconKind::Idle);
            assert_eq!(
                i18n::text(UiLanguage::En, tooltip(state), &[]),
                "Subtitles are on"
            );
            assert_eq!(
                i18n::text(UiLanguage::Ru, tooltip(state), &[]),
                "Субтитры включены"
            );
        }
        assert_eq!(
            shown(TrayState::Idle, call_with(false, false, true)),
            TrayState::Idle
        );
        assert_eq!(
            shown(TrayState::Idle, call_with(false, false, false)),
            TrayState::Idle
        );
    }

    #[test]
    fn subtitles_is_shown_only_while_a_subtitles_state_says_on_and_nothing_higher_runs() {
        // T-309: the call side yields `Subtitles` from `on` alone - never from the
        // recording flag or the click-through flag, never without a state - and the
        // dictation states above it (HotkeyError, Recording, Error) win. Bite:
        // `Subtitles` from `recording`, from `click_through`, with the state `None`
        // or off, or shown over a dictation Error.
        for dictation in all_states() {
            for call in all_calls() {
                let on = matches!(call.subtitles, Some(SubtitlesTray { on: true, .. }));
                let want = on
                    && !call.recording
                    && !matches!(
                        dictation,
                        TrayState::HotkeyError | TrayState::Recording | TrayState::Error
                    );
                assert_eq!(
                    shown(dictation, call) == TrayState::Subtitles,
                    want,
                    "dictation {dictation:?}, {call:?}"
                );
            }
        }
    }

    #[test]
    fn a_call_side_input_never_yields_hotkey_error() {
        // Spec 007 FR-004 failure branch: a call-hotkey conflict never sets the
        // hotkey-error state. HotkeyError is shown iff the dictation state is
        // HotkeyError, whatever the call side (T-309: the Subtitles state included);
        // the dictation controller's own four states are the only dictation inputs.
        // Bite: a call input mapped to HotkeyError, HotkeyError shown for a
        // non-HotkeyError dictation state, HotkeyError hidden by the call side.
        for dictation in all_states() {
            for call in all_calls() {
                assert_eq!(
                    shown(dictation, call) == TrayState::HotkeyError,
                    dictation == TrayState::HotkeyError,
                    "dictation {dictation:?}, {call:?}"
                );
            }
        }
    }

    #[test]
    fn the_dictation_side_never_shows_call_recording_without_the_call_flag() {
        // CallRecording is shown only while the call recording flag is set, whatever
        // the dictation input (CallRecording included: the flag, not the input,
        // decides) and whatever the Subtitles state (T-309: `on` alone gives
        // `Subtitles`, never `CallRecording`). Bite: CallRecording returned for a
        // dictation state with the flag off.
        for dictation in all_states() {
            for call in all_calls() {
                if !call.recording {
                    assert_ne!(
                        shown(dictation, call),
                        TrayState::CallRecording,
                        "{dictation:?}, {call:?}"
                    );
                }
            }
        }
    }
}
