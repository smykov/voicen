//! The wire error of the About open commands (T-187, decisions #323; spec 006
//! contracts/ipc.md `OpenError`): `{code:"cannot_open", reason:<catalog id>}`.
//!
//! The reason comes from a closed map, never from the path, the URL or the OS text
//! (#45): the logs folder uses the one `io::Error` -> `logs_reason.*` map
//! ([`LogsUnwritableReason::of`]), the notices file and the project page the
//! `open_reason.*` map of [`OpenError::target`].

use std::io;
use std::path::Path;

use serde::Serialize;

use super::LogsUnwritableReason;
use crate::i18n::{self, MessageId};

/// Win32 `ERROR_NO_ASSOCIATION`: no application is associated with the target.
const ERROR_NO_ASSOCIATION: i32 = 1155;

/// `OpenError.code`: the one value `"cannot_open"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenErrorCode {
    CannotOpen,
}

/// `{code:"cannot_open", reason:<catalog id>}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OpenError {
    pub code: OpenErrorCode,
    pub reason: MessageId,
}

impl OpenError {
    /// The logs folder `dir` failed with `err`: `reason` is
    /// `LogsUnwritableReason::of(dir, err).message_id()`, the reason the tray's
    /// notice shows. Reads the file system as [`LogsUnwritableReason::of`] does.
    pub fn logs(dir: &Path, err: &io::Error) -> OpenError {
        OpenError::cannot_open(LogsUnwritableReason::of(dir, err).message_id())
    }

    /// The notices file or the project URL failed with `err`: `NotFound` ->
    /// `open_reason.not_found`, `PermissionDenied` -> `open_reason.access_denied`,
    /// raw Win32 1155 (`ERROR_NO_ASSOCIATION`) -> `open_reason.no_app`, anything
    /// else -> `open_reason.other` (the code is not shown).
    pub fn target(err: &io::Error) -> OpenError {
        let reason = match err.kind() {
            io::ErrorKind::NotFound => i18n::OPEN_REASON_NOT_FOUND,
            io::ErrorKind::PermissionDenied => i18n::OPEN_REASON_ACCESS_DENIED,
            _ if err.raw_os_error() == Some(ERROR_NO_ASSOCIATION) => i18n::OPEN_REASON_NO_APP,
            _ => i18n::OPEN_REASON_OTHER,
        };
        OpenError::cannot_open(reason)
    }

    fn cannot_open(reason: MessageId) -> OpenError {
        OpenError {
            code: OpenErrorCode::CannotOpen,
            reason,
        }
    }
}
