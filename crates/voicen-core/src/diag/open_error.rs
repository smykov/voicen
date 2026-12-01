//! SKELETON (T-187 red tests): the wire error of the About open commands. Signatures
//! only; the developer replaces the bodies (spec 006 contracts/ipc.md `OpenError`).

use std::io;
use std::path::Path;

use serde::Serialize;

use crate::i18n::MessageId;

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
    /// The logs folder failed: `reason` is `LogsUnwritableReason::of(dir, err).message_id()`.
    pub fn logs(_dir: &Path, _err: &io::Error) -> OpenError {
        todo!("T-187: OpenError::logs")
    }

    /// The notices file or the project URL failed: `reason` is an `open_reason.*` id.
    pub fn target(_err: &io::Error) -> OpenError {
        todo!("T-187: OpenError::target")
    }
}
