//! The Win32 [`FolderOpener`] (T-071, option A in docs/decisions/windows-shell.md):
//! `ShellExecuteExW` with verb "open" on the directory, `SEE_MASK_NOASYNC |
//! SEE_MASK_FLAG_NO_UI` (it returns only after the launch, and never shows an
//! error dialog), under `CoInitializeEx(COINIT_APARTMENTTHREADED)` on the calling
//! thread (balanced by `CoUninitialize`). No command line and no shell parsing.
//! It opens the folder only (nothing selected) and never creates it: a missing
//! path is `Err` with Win32 code 2 (`ERROR_FILE_NOT_FOUND`), and a path that
//! exists but is not a directory is `Err` with Win32 code 267 (`ERROR_DIRECTORY`,
//! from the `windows` crate) before any shell call.
//!
//! [`ShellTargetOpener`] (T-187) is About's opener of the notices file and the
//! project URL over the same one `ShellExecuteExW` call, with its own guards.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_DIRECTORY, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::os_code;
use crate::logs_folder::FolderOpener;

/// The Explorer as a [`FolderOpener`].
pub struct ShellOpener;

impl FolderOpener for ShellOpener {
    fn open(&self, dir: &Path) -> io::Result<()> {
        // Verb "open" on a file would run it: only a directory (or a missing path,
        // which the shell refuses with code 2) goes to the shell.
        if dir.exists() && !dir.is_dir() {
            return Err(io::Error::from_raw_os_error(ERROR_DIRECTORY.0 as i32));
        }
        shell_open(
            dir.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect(),
        )
    }
}

/// `ShellExecuteExW` verb "open" on the NUL-terminated `file` (a path or a URL), with
/// `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`, under COM on the calling thread. The
/// callers decide what may reach it.
fn shell_open(file: Vec<u16>) -> io::Result<()> {
    let _com = Com::init();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` is a valid SHELLEXECUTEINFOW with `cbSize` set; `lpFile`
    // points to the NUL-terminated `file`, which outlives the call; no process
    // handle is asked for, so nothing is left to close.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|err| io::Error::from_raw_os_error(os_code(&err)))
}

/// COM on the current thread for the call: `CoUninitialize` on drop only when
/// `CoInitializeEx` succeeded (`S_OK` or `S_FALSE`); a thread already in another
/// apartment keeps it and the call goes on.
struct Com {
    initialized: bool,
}

impl Com {
    fn init() -> Com {
        // SAFETY: no reserved pointer; balanced by `Drop` on this thread.
        let hr = unsafe {
            CoInitializeEx(
                None,
                COINIT(COINIT_APARTMENTTHREADED.0 | COINIT_DISABLE_OLE1DDE.0),
            )
        };
        Com {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: balances the successful `CoInitializeEx` of this thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// The Win32 [`TargetOpener`] (T-187, decisions #323 Q3 (a)): the same
/// `ShellExecuteExW` call as [`ShellOpener`] (verb "open", `SEE_MASK_NOASYNC |
/// SEE_MASK_FLAG_NO_UI`, under COM), on the two fixed targets only. Verb "open" runs a
/// program and opens any protocol, so every other target is refused before the shell
/// with Win32 code 87 (`ERROR_INVALID_PARAMETER`): a file call takes only an existing
/// regular file with the `.txt` extension (any case; a missing path is code 2,
/// `ERROR_FILE_NOT_FOUND`), a URL call only `https://` followed by a host, with no
/// whitespace or control character.
pub struct ShellTargetOpener;

impl crate::open_commands::TargetOpener for ShellTargetOpener {
    fn open_file(&self, file: &Path) -> io::Result<()> {
        let is_txt = file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"));
        let metadata = std::fs::metadata(file).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND.0 as i32),
            _ => err,
        })?;
        if !metadata.is_file() || !is_txt {
            return Err(invalid_parameter());
        }
        shell_open(
            file.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect(),
        )
    }

    fn open_url(&self, url: &str) -> io::Result<()> {
        let host = url.strip_prefix("https://").unwrap_or_default();
        if host.is_empty()
            || host.starts_with('/')
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(invalid_parameter());
        }
        shell_open(super::wide(url))
    }
}

fn invalid_parameter() -> io::Error {
    io::Error::from_raw_os_error(ERROR_INVALID_PARAMETER.0 as i32)
}
