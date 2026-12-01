//! SKELETON (T-187 red tests): the three About open commands. Signatures only, so
//! `src-tauri/tests/{open_commands,app_acl}.rs` type-check on the Linux gate
//! (`make check-shell-windows`); the developer replaces the bodies, registers the
//! commands (build.rs `APP_COMMANDS`, `lib.rs::commands`, capabilities/default.json)
//! and installs the targets from `run()`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Runtime};
use voicen_core::diag::OpenError;

/// The port that opens the two fixed non-folder targets (the Win32 adapter is
/// `win::shell_open::ShellTargetOpener`). Called off the main thread; `Err` carries the
/// OS code when there is one.
pub trait TargetOpener: Send + Sync {
    /// Opens the existing `.txt` file `file` with its associated program.
    fn open_file(&self, file: &Path) -> io::Result<()>;
    /// Opens the `https://` URL `url` in the default browser.
    fn open_url(&self, url: &str) -> io::Result<()>;
}

/// Manages the install directory `resource_dir` (the notices file is
/// `resource_dir/THIRD-PARTY-NOTICES.txt`) and `opener` on `app`.
pub fn install<R: Runtime>(
    _app: &AppHandle<R>,
    _resource_dir: PathBuf,
    _opener: Arc<dyn TargetOpener>,
) {
    todo!("T-187: open_commands::install")
}

/// `open_logs_folder` -> `null`.
#[tauri::command(async)]
pub fn open_logs_folder<R: Runtime>(_app: AppHandle<R>) -> Result<(), OpenError> {
    todo!("T-187: open_logs_folder")
}

/// `open_third_party_notices` -> `null`.
#[tauri::command(async)]
pub fn open_third_party_notices<R: Runtime>(_app: AppHandle<R>) -> Result<(), OpenError> {
    todo!("T-187: open_third_party_notices")
}

/// `open_project_page` -> `null`.
#[tauri::command(async)]
pub fn open_project_page<R: Runtime>(_app: AppHandle<R>) -> Result<(), OpenError> {
    todo!("T-187: open_project_page")
}
