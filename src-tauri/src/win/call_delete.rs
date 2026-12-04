//! The Windows [`FolderDeleter`] of `calls_delete` (T-153; spec 007 FR-037; decisions #348,
//! #352): a claim opens the file with `DELETE` access, sharing delete only, and without
//! following a reparse point. Windows checks sharing only for an open that asks data access,
//! so the `DELETE` access makes the claim fail while any other handle has the file open for
//! read or write (whatever share mode that handle allows), and the delete-only share mode
//! refuses every new read or write opener while the claim is held; core's later
//! `fs::remove_file` still succeeds, since the claim shares delete. A file not found at its
//! claim (gone between the listing and the claim) is a no-op claim: core skips it
//! (decisions #352). Every other open failure is [`InUse`] with the file's bare name: the port
//! has no other refusal, and nothing is deleted (decisions #348 Q2).

use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use voicen_core::call::storage::{FolderDeleter, InUse};

/// `DELETE` (winnt.h): the standard right to delete the object.
const DELETE: u32 = 0x0001_0000;
/// `FILE_SHARE_DELETE` (winnt.h): later openers may delete or rename, not read or write.
const FILE_SHARE_DELETE: u32 = 0x0000_0004;
/// `FILE_FLAG_OPEN_REPARSE_POINT` (winbase.h): open a link itself, never its target.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// The shell's deleter: claims are open handles, released when dropped.
#[derive(Debug, Clone, Copy, Default)]
pub struct WinFolderDeleter;

impl FolderDeleter for WinFolderDeleter {
    fn claim(&self, file: &Path) -> Result<Box<dyn Send>, InUse> {
        let opened = OpenOptions::new()
            .access_mode(DELETE)
            .share_mode(FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(file);
        match opened {
            Ok(handle) => Ok(Box::new(handle)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Box::new(())),
            Err(_) => Err(InUse(bare_name(file))),
        }
    }
}

/// The file's own name (never its path, P-009); lossy for a name that is not Unicode.
fn bare_name(file: &Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
