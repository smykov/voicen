//! The one line formatter (T-008): `<local time with offset> <LEVEL> <message>`.
//!
//! Total over [`LogEvent`]; every value is an integer, a literal from this
//! module's tables (engine, detector, failure, microphone cause, local warmth,
//! post-processing result and skip kind, warning kind, load outcome,
//! test-connection result, previous-session outcome, the call field values of T-118),
//! a closed `as_str`/`code` match
//! of the crate (settings field ids and codes, `ReconcileAction`, `DeliveryResult`,
//! `FormError::kind`), a `CrashFileName` (integers), a `call::EndpointId` (its
//! validated text or `invalid`), or `BuildInfo`. Std only (the
//! date math of `clock.rs`).
//!
//! ```text
//! 2026-10-04T23:59:00.123+02:00 INFO voicen 0.1.0 (abc1234) started pid=4242 os=10.0.26100
//! 2026-10-04T23:59:04.020+02:00 INFO dictation rec=0 engine=api outcome=delivered result=pasted end=released detector=energy pp=applied press_to_frame_ms=41 duration_ms=3000 stop_to_text_ms=2390 pp_ms=1544 text_to_paste_ms=95
//! 2026-10-04T23:59:12.020+02:00 INFO dictation rec=3 engine=builtin outcome=delivered result=pasted detector=energy local=cold load_ms=1234 pp=off press_to_frame_ms=37 duration_ms=3000 stop_to_text_ms=4100 text_to_paste_ms=90
//! 2026-10-04T23:59:30.020+02:00 INFO dictation rec=2 engine=api outcome=delivered result=pasted detector=energy pp=skipped pp_reason=timeout press_to_frame_ms=38 duration_ms=2500 stop_to_text_ms=15900 pp_ms=15004 text_to_paste_ms=90
//! 2026-10-04T23:59:04.500+02:00 WARN dictation rec=1 outcome=capture_failed mic=access_denied
//! 2026-10-04T23:59:04.700+02:00 WARN dictation outcome=blocked reason=no_engine
//! 2026-10-04T23:59:05.000+02:00 WARN warning kind=vad_fallback
//! 2026-10-04T23:59:06.000+02:00 INFO settings save outcome=ok warnings=engine.api.base_url:endpoint.insecure
//! 2026-10-04T23:59:07.000+02:00 INFO settings test_connection result=ok latency_ms=842
//! ```
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::borrow::Cow;
use std::fmt::{Display, Write as _};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::event::{
    DetectorTag, DictationLine, DictationOutcome, EndTag, EngineTag, FailureTag, HistoryFailKind,
    LoadKind, LogEvent, PreviousSessionLine, SaveLine, TestConnectionLine, WarningKind,
};
use crate::autostart::ReconcileAction;
use crate::build_info::BuildInfo;
use crate::call::{
    CallSource, DeviceCause, FailReason, FinalOutcome, FinalStage, InvalidRule, PassMode,
    RefusedPart, RefusedReason, SilentRule, StopReason, StorageKind, SwitchRefusal, Track,
    VadFallbackCause,
};
use crate::clock::{civil_from_days, days_from_civil};
use crate::events::{PostProcessResult, SkipKind};
use crate::history::HistoryOp;
use crate::local_models::residency::Warmth;
use crate::recording::MicCause;
use crate::settings::gate::Blocked;
use crate::settings::service::FormError;

/// The widest offset written: UTC±14:00, the range of real time zones.
const MAX_OFFSET_SECS: i32 = 14 * 3_600;
/// 9999-12-31T23:59:59.999 in milliseconds since the epoch: the last local instant
/// with a four-digit year. Earlier than the epoch or later than this is clamped.
const MAX_LOCAL_MS: i64 = 253_402_300_799_999;
const MS_PER_DAY: u64 = 86_400_000;

/// One line for `event` at `at`, local time = UTC + `seconds_east`
/// (`YYYY-MM-DDTHH:MM:SS.mmm+HH:MM`). Pure; no `'\n'` or `'\r'` inside and no
/// terminating newline (the [`Log`](super::Log) adds it).
///
/// The offset is clamped to ±14:00 and cut to whole minutes, and the time is
/// computed with that offset, so the timestamp is always self-consistent; the
/// local time is clamped to 1970-01-01T00:00:00.000 ..= 9999-12-31T23:59:59.999.
pub fn format_line(at: SystemTime, seconds_east: i32, event: &LogEvent) -> String {
    let mut line = String::with_capacity(160);
    write_timestamp(&mut line, &LocalTime::of(at, seconds_east));
    line.push(' ');
    line.push_str(level(event));
    line.push(' ');
    write_message(&mut line, event);
    line
}

/// A local wall time, the fields of a timestamp.
pub(crate) struct LocalTime {
    pub(crate) year: u64,
    pub(crate) month: u64,
    pub(crate) day: u64,
    pub(crate) hour: u64,
    pub(crate) minute: u64,
    pub(crate) second: u64,
    pub(crate) millis: u64,
    /// The offset actually applied, in seconds east (whole minutes, ±14:00).
    pub(crate) offset: i32,
    /// Days since 1970-01-01 of the local date (the date roll compares these).
    pub(crate) day_number: u64,
}

impl LocalTime {
    pub(crate) fn of(at: SystemTime, seconds_east: i32) -> LocalTime {
        let offset = seconds_east.clamp(-MAX_OFFSET_SECS, MAX_OFFSET_SECS) / 60 * 60;
        let utc_ms: i64 = match at.duration_since(UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
            Err(before) => i64::try_from(before.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
        };
        let local_ms = utc_ms
            .saturating_add(i64::from(offset) * 1_000)
            .clamp(0, MAX_LOCAL_MS);
        let local_ms = u64::try_from(local_ms).unwrap_or(0);
        let day_number = local_ms / MS_PER_DAY;
        let rem = local_ms % MS_PER_DAY;
        let (year, month, day) = civil_from_days(day_number);
        LocalTime {
            year,
            month,
            day,
            hour: rem / 3_600_000,
            minute: rem / 60_000 % 60,
            second: rem / 1_000 % 60,
            millis: rem % 1_000,
            offset,
            day_number,
        }
    }
}

/// Writes `t` as `YYYY-MM-DDTHH:MM:SS.mmm+HH:MM`: the one timestamp text of the
/// log lines, the session marker and the crash files (T-100).
pub(crate) fn write_timestamp(out: &mut impl std::fmt::Write, t: &LocalTime) {
    let sign = if t.offset < 0 { '-' } else { '+' };
    let abs = t.offset.unsigned_abs();
    let _ = write!(
        out,
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{sign}{:02}:{:02}",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        t.millis,
        abs / 3_600,
        abs % 3_600 / 60
    );
}

/// The instant and the offset (seconds east) of a timestamp written by
/// [`write_timestamp`]; `None` for any other text. Round-trips: a text is accepted
/// only when `write_timestamp` writes it back byte for byte, so an impossible date
/// (2026-02-31), an offset that is not whole minutes or beyond ±14:00, or a time
/// outside the clamp range is refused (T-100: the session marker's `started`).
pub(crate) fn parse_timestamp(text: &str) -> Option<(SystemTime, i32)> {
    let b = text.as_bytes();
    if b.len() != 29 {
        return None;
    }
    for (i, c) in [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (26, b':'),
    ] {
        if b.get(i) != Some(&c) {
            return None;
        }
    }
    let sign: i64 = match b.get(23) {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => return None,
    };
    let num = |from: usize, n: usize| -> Option<u64> {
        b.get(from..from + n)?.iter().try_fold(0u64, |acc, c| {
            c.is_ascii_digit().then(|| acc * 10 + u64::from(c - b'0'))
        })
    };
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hour, minute, second, millis) = (num(11, 2)?, num(14, 2)?, num(17, 2)?, num(20, 3)?);
    let (offset_hours, offset_minutes) = (num(24, 2)?, num(27, 2)?);
    if hour > 23 || minute > 59 || second > 59 || offset_hours > 14 || offset_minutes > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let local_ms = days * MS_PER_DAY + ((hour * 60 + minute) * 60 + second) * 1_000 + millis;
    let offset = sign * i64::try_from((offset_hours * 60 + offset_minutes) * 60).ok()?;
    let utc_ms = i64::try_from(local_ms).ok()?.checked_sub(offset * 1_000)?;
    let at = UNIX_EPOCH.checked_add(Duration::from_millis(u64::try_from(utc_ms).ok()?))?;
    let offset = i32::try_from(offset).ok()?;
    let mut back = String::with_capacity(29);
    write_timestamp(&mut back, &LocalTime::of(at, offset));
    (back == text).then_some((at, offset))
}

fn level(event: &LogEvent) -> &'static str {
    const INFO: &str = "INFO";
    const WARN: &str = "WARN";
    match event {
        LogEvent::Started { .. } | LogEvent::LogsRecovered | LogEvent::Exited => INFO,
        LogEvent::PreviousSession(line) => match line {
            PreviousSessionLine::EndedByInstaller => INFO,
            PreviousSessionLine::Crashed { .. } | PreviousSessionLine::EndedAbnormally { .. } => {
                WARN
            }
        },
        LogEvent::Dictation(line) => match line.outcome {
            DictationOutcome::Failed { .. } | DictationOutcome::CaptureFailed { .. } => WARN,
            DictationOutcome::Delivered(_)
            | DictationOutcome::NoSpeech
            | DictationOutcome::TooShort
            | DictationOutcome::Cancelled => INFO,
        },
        LogEvent::DictationBlocked { .. } | LogEvent::Warning { .. } => WARN,
        LogEvent::SettingsLoad(kind) => match kind {
            LoadKind::Loaded | LoadKind::FirstRun => INFO,
            LoadKind::Reset | LoadKind::Unavailable => WARN,
        },
        LogEvent::SettingsSave(line) => match save_outcome(line) {
            SaveOutcomeLiteral::Failed => WARN,
            SaveOutcomeLiteral::Ok | SaveOutcomeLiteral::Refused => INFO,
        },
        // A result the user acts on in the form is INFO (like a refused save);
        // a failed request or an unreadable key store is WARN.
        LogEvent::SettingsTestConnection(line) => match line {
            TestConnectionLine::Ok { .. } | TestConnectionLine::Invalid => INFO,
            TestConnectionLine::CannotReach
            | TestConnectionLine::InvalidKey
            | TestConnectionLine::Timeout
            | TestConnectionLine::Http { .. }
            | TestConnectionLine::Unexpected
            | TestConnectionLine::KeyStoreUnavailable => WARN,
        },
        LogEvent::AutostartReconcile(action) => match action {
            ReconcileAction::Failed => WARN,
            ReconcileAction::None | ReconcileAction::Written | ReconcileAction::Removed => INFO,
        },
        LogEvent::CallRequested { .. }
        | LogEvent::CallStarted { .. }
        | LogEvent::CallStopped { .. }
        | LogEvent::CallRecovered { .. }
        | LogEvent::FinalPassStage { .. }
        | LogEvent::VadDetector { .. } => INFO,
        LogEvent::CallRefused { .. }
        | LogEvent::CallTrackSilent { .. }
        | LogEvent::CallStorageFailed { .. }
        | LogEvent::CallTrackDropped { .. }
        | LogEvent::CallSwitchRefused { .. }
        | LogEvent::VadFallback { .. }
        | LogEvent::TranscriptInvalid { .. }
        | LogEvent::HistoryFailed { .. } => WARN,
        LogEvent::CallDeviceChanged { to, .. } => match to {
            Some(_) => INFO,
            None => WARN,
        },
        LogEvent::FinalPassFinished { outcome, .. } => match outcome {
            FinalOutcome::Ready | FinalOutcome::Cancelled => INFO,
            FinalOutcome::Failed { .. } => WARN,
        },
    }
}

fn write_message(out: &mut String, event: &LogEvent) {
    match event {
        LogEvent::Started { build, pid, os } => {
            let BuildInfo { version, commit } = *build;
            let _ = write!(
                out,
                "voicen {} ({}) started",
                version_text(version),
                commit_text(commit),
            );
            pair(out, "pid", pid);
            pair(out, "os", os);
        }
        LogEvent::Dictation(line) => write_dictation(out, line),
        LogEvent::DictationBlocked { reason } => {
            out.push_str("dictation");
            pair(out, "outcome", "blocked");
            pair(out, "reason", block_reason(*reason));
        }
        LogEvent::Warning { kind, os_code } => {
            out.push_str("warning");
            pair(out, "kind", warning_kind(*kind));
            if let Some(code) = os_code {
                pair(out, "os_code", code);
            }
        }
        LogEvent::SettingsLoad(kind) => {
            out.push_str("settings load");
            pair(out, "outcome", load_kind(*kind));
        }
        LogEvent::SettingsSave(line) => write_save(out, line),
        LogEvent::SettingsTestConnection(line) => write_test_connection(out, *line),
        LogEvent::AutostartReconcile(action) => {
            out.push_str("autostart reconcile");
            pair(out, "action", action.as_str());
        }
        LogEvent::LogsRecovered => out.push_str("logs recovered"),
        LogEvent::PreviousSession(line) => {
            out.push_str("previous session");
            match line {
                PreviousSessionLine::Crashed { crash_file } => {
                    pair(out, "outcome", "crashed");
                    pair(out, "crash_file", crash_file);
                }
                PreviousSessionLine::EndedByInstaller => {
                    pair(out, "outcome", "ended_by_installer");
                }
                PreviousSessionLine::EndedAbnormally { crash_file } => {
                    pair(out, "outcome", "ended_abnormally");
                    if let Some(name) = crash_file {
                        pair(out, "crash_file", name);
                    }
                }
            }
        }
        LogEvent::Exited => out.push_str("exited"),
        LogEvent::CallRequested { source } => {
            out.push_str("call_requested");
            pair(out, "source", call_source(*source));
        }
        LogEvent::CallRefused { part, reason } => {
            out.push_str("call_refused");
            pair(out, "part", refused_part(*part));
            pair(out, "reason", refused_reason(*reason));
        }
        LogEvent::CallStarted {
            mic,
            system,
            comms_differs,
        } => {
            out.push_str("call_started");
            pair(out, "record", 1);
            pair(out, "subtitles", 0);
            pair(out, "mic", mic);
            pair(out, "system", system);
            pair(out, "comms_differs", u8::from(*comms_differs));
        }
        LogEvent::CallDeviceChanged {
            track,
            cause,
            gap_ms,
            to,
        } => {
            out.push_str("call_device");
            pair(out, "track", track_name(*track));
            pair(out, "cause", device_cause(*cause));
            pair(out, "gap_ms", gap_ms);
            match to {
                Some(id) => pair(out, "to", id),
                None => pair(out, "to", "none"),
            }
        }
        LogEvent::CallTrackSilent { track, rule } => {
            out.push_str("call_track_silent");
            pair(out, "track", track_name(*track));
            pair(out, "rule", silent_rule(*rule));
        }
        LogEvent::CallStopped {
            reason,
            duration_ms,
            mic_bytes,
            system_bytes,
        } => {
            out.push_str("call_stopped");
            pair(out, "reason", stop_reason(*reason));
            pair(out, "duration_ms", duration_ms);
            pair(out, "mic_bytes", mic_bytes);
            pair(out, "system_bytes", system_bytes);
        }
        LogEvent::CallStorageFailed { kind, os } => {
            out.push_str("call_storage_failed");
            pair(out, "kind", storage_kind(*kind));
            if let Some(code) = os {
                pair(out, "os", code);
            }
        }
        LogEvent::CallTrackDropped {
            track,
            blocks,
            ms,
            at_ms,
        } => {
            out.push_str("call_track_dropped");
            pair(out, "track", track_name(*track));
            pair(out, "blocks", blocks);
            pair(out, "ms", ms);
            pair(out, "at_ms", at_ms);
        }
        LogEvent::CallRecovered { calls } => {
            out.push_str("call_recovered");
            pair(out, "calls", calls);
        }
        LogEvent::FinalPassStage {
            track,
            stage,
            ms,
            chunks,
        } => {
            out.push_str("final_stage");
            pair(out, "track", track_name(*track));
            pair(out, "stage", final_stage(*stage));
            pair(out, "ms", ms);
            pair(out, "chunks", chunks);
        }
        LogEvent::FinalPassFinished { outcome, mode, ms } => {
            out.push_str("final_finished");
            match outcome {
                FinalOutcome::Ready => pair(out, "outcome", "ready"),
                FinalOutcome::Cancelled => pair(out, "outcome", "cancelled"),
                FinalOutcome::Failed { reason } => {
                    pair(out, "outcome", "failed");
                    pair(out, "reason", fail_reason(*reason));
                }
            }
            pair(out, "mode", pass_mode(*mode));
            pair(out, "ms", ms);
        }
        LogEvent::CallSwitchRefused { reason } => {
            out.push_str("call_switch_refused");
            pair(out, "reason", switch_refusal(*reason));
        }
        LogEvent::VadFallback { track, cause } => {
            out.push_str("vad_fallback");
            pair(out, "track", track_name(*track));
            pair(out, "cause", vad_fallback_cause(*cause));
        }
        LogEvent::TranscriptInvalid { rule, segment } => {
            out.push_str("transcript_invalid");
            pair(out, "rule", invalid_rule(*rule));
            pair(out, "segment", segment);
        }
        LogEvent::VadDetector { detector: tag } => {
            out.push_str("vad");
            pair(out, "detector", detector(*tag));
        }
        LogEvent::HistoryFailed { op, kind } => {
            out.push_str("history_failed");
            pair(out, "op", history_op(*op));
            pair(out, "kind", history_fail_kind(*kind));
        }
    }
}

/// `settings test_connection result=<kind> [latency_ms=<n>]` (spec 004 R-11,
/// T-046 choice (iv)): a literal per result, `http_<status>` for an HTTP status,
/// the latency only on `ok`.
fn write_test_connection(out: &mut String, line: TestConnectionLine) {
    out.push_str("settings test_connection");
    match line {
        TestConnectionLine::Ok { latency_ms } => {
            pair(out, "result", "ok");
            pair(out, "latency_ms", latency_ms);
        }
        TestConnectionLine::CannotReach => pair(out, "result", "cannot_reach"),
        TestConnectionLine::InvalidKey => pair(out, "result", "invalid_key"),
        TestConnectionLine::Timeout => pair(out, "result", "timeout"),
        TestConnectionLine::Http { status } => pair(out, "result", format_args!("http_{status}")),
        TestConnectionLine::Unexpected => pair(out, "result", "unexpected"),
        TestConnectionLine::Invalid => pair(out, "result", "invalid"),
        TestConnectionLine::KeyStoreUnavailable => pair(out, "result", "key_store_unavailable"),
    }
}

/// The `end=` literal of a dictation line (T-170); one per [`EndTag`].
fn recording_end(tag: EndTag) -> &'static str {
    match tag {
        EndTag::Released => "released",
        EndTag::Toggled => "toggled",
        EndTag::MaxLength => "max_length",
        EndTag::DeviceLost => "device_lost",
        EndTag::Suspended => "suspended",
    }
}

fn write_dictation(out: &mut String, line: &DictationLine) {
    let DictationLine {
        recording,
        engine: engine_tag,
        outcome,
        detector: detector_tag,
        press_to_frame_ms,
        duration_ms,
        stop_to_text_ms,
        text_to_paste_ms,
        post_processing,
        local,
        end,
    } = line;
    out.push_str("dictation");
    pair(out, "rec", recording);
    if let Some(tag) = engine_tag {
        pair(out, "engine", engine(*tag));
    }
    match outcome {
        DictationOutcome::Delivered(result) => {
            pair(out, "outcome", "delivered");
            pair(out, "result", result.code());
        }
        DictationOutcome::Failed {
            failure: tag,
            http_status,
        } => {
            pair(out, "outcome", "failed");
            pair(out, "failure", failure(*tag));
            if let Some(status) = http_status {
                pair(out, "http_status", status);
            }
        }
        DictationOutcome::NoSpeech => pair(out, "outcome", "no_speech"),
        DictationOutcome::TooShort => pair(out, "outcome", "too_short"),
        DictationOutcome::Cancelled => pair(out, "outcome", "cancelled"),
        DictationOutcome::CaptureFailed { cause } => {
            pair(out, "outcome", "capture_failed");
            pair(out, "mic", mic(*cause));
        }
    }
    // After the outcome's own keys, never between `dictation` and `rec=` (the
    // install smoke matches `dictation rec=`).
    if let Some(tag) = end {
        pair(out, "end", recording_end(*tag));
    }
    if let Some(tag) = detector_tag {
        pair(out, "detector", detector(*tag));
    }
    // local exactly on a built-in line that used a model; load_ms exactly on cold.
    if *engine_tag == Some(EngineTag::Builtin) {
        match local {
            Some(Warmth::Cold { load_ms }) => {
                pair(out, "local", "cold");
                pair(out, "load_ms", load_ms);
            }
            Some(Warmth::Warm) => pair(out, "local", "warm"),
            None => {}
        }
    }
    // pp exactly when the job called the stage; pp_reason exactly on a skip;
    // pp_http_status exactly on pp_reason=http, the bare status integer (T-190);
    // pp_ms on applied and skipped only (off has no step to time).
    let pp_ms = post_processing.and_then(|trace| {
        pair(out, "pp", pp_result(trace.result));
        match trace.result {
            PostProcessResult::Off => None,
            PostProcessResult::Applied => Some(trace.ms),
            PostProcessResult::Skipped(kind) => {
                pair(out, "pp_reason", skip_kind(kind));
                if let SkipKind::Http { status } = kind {
                    pair(out, "pp_http_status", status);
                }
                Some(trace.ms)
            }
        }
    });
    for (key, value) in [
        ("press_to_frame_ms", press_to_frame_ms),
        ("duration_ms", duration_ms),
        ("stop_to_text_ms", stop_to_text_ms),
        ("pp_ms", &pp_ms),
        ("text_to_paste_ms", text_to_paste_ms),
    ] {
        if let Some(ms) = value {
            pair(out, key, ms);
        }
    }
}

/// `settings save outcome=<ok|refused|failed>` (spec 004 R-11): a refusal the user
/// can fix (field errors, the Unavailable service) is `refused`; a file or key
/// store failure (`write_failed`, `partially_restored`) is `failed`.
#[derive(Clone, Copy)]
enum SaveOutcomeLiteral {
    Ok,
    Refused,
    Failed,
}

fn save_outcome(line: &SaveLine) -> SaveOutcomeLiteral {
    match line {
        SaveLine::Saved { .. } => SaveOutcomeLiteral::Ok,
        SaveLine::Refused { form_error, .. } => match form_error {
            None | Some(FormError::SettingsUnavailable) => SaveOutcomeLiteral::Refused,
            Some(FormError::WriteFailed | FormError::PartiallyRestored { .. }) => {
                SaveOutcomeLiteral::Failed
            }
        },
    }
}

fn write_save(out: &mut String, line: &SaveLine) {
    out.push_str("settings save");
    let outcome = match save_outcome(line) {
        SaveOutcomeLiteral::Ok => "ok",
        SaveOutcomeLiteral::Refused => "refused",
        SaveOutcomeLiteral::Failed => "failed",
    };
    pair(out, "outcome", outcome);
    match line {
        SaveLine::Saved { warnings } => {
            list(
                out,
                "warnings",
                warnings
                    .iter()
                    .map(|w| format!("{}:{}", w.field.as_str(), w.code.as_str())),
            );
        }
        SaveLine::Refused { errors, form_error } => {
            list(
                out,
                "errors",
                errors
                    .iter()
                    .map(|e| format!("{}:{}", e.field.as_str(), e.code.as_str())),
            );
            if let Some(form_error) = form_error {
                pair(out, "form_error", form_error.kind());
                if let FormError::PartiallyRestored { not_restored } = form_error {
                    list(
                        out,
                        "not_restored",
                        not_restored.iter().map(|f| f.as_str().to_string()),
                    );
                }
            }
        }
    }
}

/// ` key=value`.
fn pair(out: &mut String, key: &str, value: impl Display) {
    let _ = write!(out, " {key}={value}");
}

/// ` key=a,b,c`; nothing for an empty list (a key never has an empty value).
fn list(out: &mut String, key: &str, items: impl Iterator<Item = String>) {
    let items: Vec<String> = items.collect();
    if !items.is_empty() {
        pair(out, key, items.join(","));
    }
}

/// `BuildInfo::version` as written everywhere diag writes it (log, marker, crash
/// files): digits, letters and `.+-` only.
pub(crate) fn version_text(version: &'static str) -> Cow<'static, str> {
    build_text(version, |b| {
        b.is_ascii_alphanumeric() || b".+-".contains(&b)
    })
}

/// `BuildInfo::commit` as written everywhere diag writes it: letters and digits.
pub(crate) fn commit_text(commit: &'static str) -> Cow<'static, str> {
    build_text(commit, |b| b.is_ascii_alphanumeric())
}

/// A `BuildInfo` field as written: unchanged when every byte is allowed (the real
/// version and commit are); otherwise only its allowed bytes, and `unknown` when
/// none is left, so a hand-built `BuildInfo` cannot break the line.
fn build_text(s: &'static str, allowed: impl Fn(u8) -> bool) -> Cow<'static, str> {
    if !s.is_empty() && s.bytes().all(&allowed) {
        return Cow::Borrowed(s);
    }
    let kept: String = s.bytes().filter(|b| allowed(*b)).map(char::from).collect();
    if kept.is_empty() {
        Cow::Borrowed("unknown")
    } else {
        Cow::Owned(kept)
    }
}

// ---- the literal tables ----------------------------------------------------------

fn engine(tag: EngineTag) -> &'static str {
    match tag {
        EngineTag::Api => "api",
        EngineTag::Builtin => "builtin",
        EngineTag::LocalServer => "local_server",
        EngineTag::Other => "other",
    }
}

fn detector(tag: DetectorTag) -> &'static str {
    match tag {
        DetectorTag::Silero => "silero",
        DetectorTag::Energy => "energy",
        DetectorTag::Other => "other",
    }
}

fn failure(tag: FailureTag) -> &'static str {
    match tag {
        FailureTag::InvalidApiKey => "invalid_api_key",
        FailureTag::NetworkUnavailable => "network_unavailable",
        FailureTag::CannotReach => "cannot_reach",
        FailureTag::Timeout => "timeout",
        FailureTag::ServerError => "server_error",
        FailureTag::UnexpectedResponse => "unexpected_response",
        FailureTag::KeyStoreUnavailable => "key_store_unavailable",
        FailureTag::EngineNotConfigured => "engine_not_configured",
        FailureTag::ClipboardUnavailable => "clipboard_unavailable",
        FailureTag::MicrophoneUnavailable => "microphone_unavailable",
        FailureTag::NoLocalModel => "no_local_model",
        FailureTag::LocalEngineFailed => "local_engine_failed",
        FailureTag::Other => "other",
    }
}

/// `MicCause` (already closed, no OS text) to its literal; `Other` is `other`,
/// like the other tables' unknown value.
fn mic(cause: MicCause) -> &'static str {
    match cause {
        MicCause::NoDevice => "no_device",
        MicCause::AccessDenied => "access_denied",
        MicCause::Busy => "busy",
        MicCause::Other => "other",
    }
}

/// `pp=<...>`: one literal per `PostProcessResult` kind (T-076).
fn pp_result(result: PostProcessResult) -> &'static str {
    match result {
        PostProcessResult::Off => "off",
        PostProcessResult::Applied => "applied",
        PostProcessResult::Skipped(_) => "skipped",
    }
}

/// `pp_reason=<...>`: one literal per `SkipKind`, spelled like
/// `SkipReason::code()` but from this table; never a host or a status (the
/// status goes to its own `pp_http_status=`).
fn skip_kind(kind: SkipKind) -> &'static str {
    match kind {
        SkipKind::Timeout => "timeout",
        SkipKind::Unreachable => "unreachable",
        SkipKind::InvalidKey => "invalid_key",
        SkipKind::Http { .. } => "http",
        SkipKind::InvalidResponse => "invalid_response",
        SkipKind::NotConfigured => "not_configured",
    }
}

/// `settings::gate::Blocked` to its literal (one per variant).
fn block_reason(reason: Blocked) -> &'static str {
    match reason {
        Blocked::NoEngine => "no_engine",
    }
}

fn warning_kind(kind: WarningKind) -> &'static str {
    match kind {
        WarningKind::VadFallback => "vad_fallback",
        WarningKind::EscUnavailable => "esc_unavailable",
        WarningKind::ToastFailed => "toast_failed",
        WarningKind::PendingAudioUnreadable => "pending_audio_unreadable",
        WarningKind::DictationWorkerStopped => "dictation_worker_stopped",
        WarningKind::ModelsCleanupFailed => "models_cleanup_failed",
        WarningKind::SettingsWindowFailed => "settings_window_failed",
        WarningKind::ChangeBridgeFailed => "change_bridge_failed",
        WarningKind::SettingsOpenerFailed => "settings_opener_failed",
        WarningKind::TrayFailed => "tray_failed",
        WarningKind::TrayFollowerFailed => "tray_follower_failed",
        WarningKind::HotkeyThreadFailed => "hotkey_thread_failed",
        WarningKind::HotkeyRegisterFailed => "hotkey_register_failed",
        WarningKind::CallHotkeyRegisterFailed => "call_hotkey_register_failed",
        WarningKind::DictationStartFailed => "dictation_start_failed",
        WarningKind::CallStartFailed => "call_start_failed",
        WarningKind::OverlayFailed => "overlay_failed",
        WarningKind::LogsFolderFailed => "logs_folder_failed",
        WarningKind::TestConnectionFailed => "test_connection_failed",
        WarningKind::HotkeyRequestTimeout => "hotkey_request_timeout",
        WarningKind::PendingAudioCleanupFailed => "pending_audio_cleanup_failed",
        WarningKind::HistoryStartFailed => "history_start_failed",
        WarningKind::NoticesOpenFailed => "notices_open_failed",
        WarningKind::ProjectPageOpenFailed => "project_page_open_failed",
        WarningKind::ModelIdleFailed => "model_idle_failed",
        WarningKind::ToastArgRejected => "toast_arg_rejected",
    }
}

fn load_kind(kind: LoadKind) -> &'static str {
    match kind {
        LoadKind::Loaded => "loaded",
        LoadKind::FirstRun => "first_run",
        LoadKind::Reset => "reset",
        LoadKind::Unavailable => "unavailable",
    }
}

// ---- the call tables (T-118, contracts/core-call.md "Log lines") ------------------

fn call_source(source: CallSource) -> &'static str {
    match source {
        CallSource::Tray => "tray",
        CallSource::Hotkey => "hotkey",
        CallSource::Switch => "switch",
    }
}

fn refused_part(part: RefusedPart) -> &'static str {
    match part {
        RefusedPart::Mic => "mic",
        RefusedPart::System => "system",
        RefusedPart::Root => "root",
    }
}

fn refused_reason(reason: RefusedReason) -> &'static str {
    match reason {
        RefusedReason::NoDevice => "no_device",
        RefusedReason::AccessDenied => "access_denied",
        RefusedReason::Busy => "busy",
        RefusedReason::Unwritable => "unwritable",
        RefusedReason::Missing => "missing",
        RefusedReason::Other => "other",
    }
}

fn track_name(track: Track) -> &'static str {
    track.as_str()
}

fn device_cause(cause: DeviceCause) -> &'static str {
    match cause {
        DeviceCause::DefaultOutputChanged => "default_output_changed",
        DeviceCause::MicLost => "mic_lost",
        DeviceCause::MicDefaultChanged => "mic_default_changed",
        DeviceCause::TrackLost => "track_lost",
        DeviceCause::Reopened => "reopened",
        DeviceCause::NoDevice => "no_device",
    }
}

fn silent_rule(rule: SilentRule) -> &'static str {
    match rule {
        SilentRule::Lost => "lost",
        SilentRule::CantHear => "cant_hear",
    }
}

fn stop_reason(reason: StopReason) -> &'static str {
    match reason {
        StopReason::User => "user",
        StopReason::Hotkey => "hotkey",
        StopReason::Exit => "exit",
        StopReason::SystemEnd => "system_end",
        StopReason::Sleep => "sleep",
        StopReason::MaxLength => "max_length",
        StopReason::LowDisk => "low_disk",
        StopReason::StorageError => "storage_error",
    }
}

/// `HistoryOp` to its literal (one per variant), from this table, not `as_str`.
fn history_op(op: HistoryOp) -> &'static str {
    match op {
        HistoryOp::Load => "load",
        HistoryOp::Save => "save",
        HistoryOp::Delete => "delete",
    }
}

fn history_fail_kind(kind: HistoryFailKind) -> &'static str {
    match kind {
        HistoryFailKind::Corrupt => "corrupt",
        HistoryFailKind::NotFound => "not_found",
        HistoryFailKind::PermissionDenied => "permission_denied",
        HistoryFailKind::NotADirectory => "not_a_directory",
        HistoryFailKind::ReadOnly => "read_only",
        HistoryFailKind::StorageFull => "storage_full",
        HistoryFailKind::Other => "other",
    }
}

fn storage_kind(kind: StorageKind) -> &'static str {
    match kind {
        StorageKind::Write => "write",
        StorageKind::Flush => "flush",
        StorageKind::Sync => "sync",
        StorageKind::Meta => "meta",
        StorageKind::Transcript => "transcript",
        StorageKind::LowDisk => "low_disk",
    }
}

fn final_stage(stage: FinalStage) -> &'static str {
    match stage {
        FinalStage::Decode => "decode",
        FinalStage::Vad => "vad",
        FinalStage::Upload => "upload",
        FinalStage::Merge => "merge",
        FinalStage::Write => "write",
    }
}

fn fail_reason(reason: FailReason) -> &'static str {
    match reason {
        FailReason::Key => "key",
        FailReason::Network => "network",
        FailReason::Timeout => "timeout",
        FailReason::Provider => "provider",
        FailReason::Storage => "storage",
        FailReason::EngineNotSetUp => "engine_not_set_up",
    }
}

fn pass_mode(mode: PassMode) -> &'static str {
    match mode {
        PassMode::Timed => "timed",
        PassMode::Timeless => "timeless",
    }
}

fn switch_refusal(reason: SwitchRefusal) -> &'static str {
    match reason {
        SwitchRefusal::UnknownValue => "unknown_value",
    }
}

fn vad_fallback_cause(cause: VadFallbackCause) -> &'static str {
    match cause {
        VadFallbackCause::Unavailable => "unavailable",
        VadFallbackCause::Error => "error",
    }
}

fn invalid_rule(rule: InvalidRule) -> &'static str {
    rule.as_str()
}
