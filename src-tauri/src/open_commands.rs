//! The three About open commands (T-187, decisions #323; spec 006 contracts/ipc.md,
//! tasks T014 remainder): `open_logs_folder`, `open_third_party_notices`,
//! `open_project_page`.
//!
//! Each takes no argument; its target is fixed in Rust: the installed logs folder
//! (through [`logs_folder::open_and_warn`], the tray's own open, without its notice),
//! `<resource_dir>/THIRD-PARTY-NOTICES.txt` and `voicen_core::build_info::PROJECT_URL`.
//! Each is `#[tauri::command(async)]`, so the open (which can block on the shell)
//! runs on a runtime thread, never the main thread. A failure answers
//! `OpenError {code:"cannot_open", reason}` (`logs_reason.*` for the logs folder,
//! `open_reason.*` from `OpenError::target` for the other two) and writes exactly one
//! `warning kind=<logs_folder_failed|notices_open_failed|project_page_open_failed>
//! [os_code=N]` line: the kind and the OS code, never a path, URL or OS text (#45).
//! No session notice: About shows the error inline (T-238).
//!
//! `run()` installs the resource dir with the Win32
//! `win::shell_open::ShellTargetOpener`; `build_app` installs nothing, so in the tests'
//! apps each command answers `OpenError` and launches nothing.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime};
use voicen_core::build_info::PROJECT_URL;
use voicen_core::diag::{Log, LogEvent, OpenError, WarningKind};

use crate::logs_folder;

/// The notices file name inside the install (resource) directory (bundle.resources).
const NOTICES_FILE: &str = "THIRD-PARTY-NOTICES.txt";

/// The port that opens the two fixed non-folder targets (the Win32 adapter is
/// `win::shell_open::ShellTargetOpener`). Called off the main thread; `Err` carries the
/// OS code when there is one.
pub trait TargetOpener: Send + Sync {
    /// Opens the existing `.txt` file `file` with its associated program.
    fn open_file(&self, file: &Path) -> io::Result<()>;
    /// Opens the `https://` URL `url` in the default browser.
    fn open_url(&self, url: &str) -> io::Result<()>;
}

/// The managed targets: the notices file, the opener and the log for the failure
/// line (absent when the app manages no log).
struct Targets {
    notices: PathBuf,
    opener: Arc<dyn TargetOpener>,
    log: Option<Arc<Log>>,
}

/// Manages the install directory `resource_dir` (the notices file is
/// `resource_dir/THIRD-PARTY-NOTICES.txt`) and `opener` on `app`, with the app's
/// managed `Arc<Log>` (if any) for the failure lines. A second call on the same app
/// changes nothing (tauri keeps the first managed value).
pub fn install<R: Runtime>(
    app: &AppHandle<R>,
    resource_dir: PathBuf,
    opener: Arc<dyn TargetOpener>,
) {
    let log = app.try_state::<Arc<Log>>().map(|log| Arc::clone(&log));
    app.manage(Targets {
        notices: resource_dir.join(NOTICES_FILE),
        opener,
        log,
    });
}

/// `open_logs_folder` -> `null`: the tray's open of the installed logs folder.
#[tauri::command(async)]
pub fn open_logs_folder<R: Runtime>(app: AppHandle<R>) -> Result<(), OpenError> {
    logs_folder::open_and_warn(&app)
}

/// `open_third_party_notices` -> `null`: the bundled notices file. A missing file
/// never reaches the opener (`open_reason.not_found`).
#[tauri::command(async)]
pub fn open_third_party_notices<R: Runtime>(app: AppHandle<R>) -> Result<(), OpenError> {
    let targets = installed(&app)?;
    let result = if targets.notices.is_file() {
        targets.opener.open_file(&targets.notices)
    } else {
        Err(io::Error::from(io::ErrorKind::NotFound))
    };
    fail(&targets, WarningKind::NoticesOpenFailed, result)
}

/// `open_project_page` -> `null`: `PROJECT_URL` in the default browser.
#[tauri::command(async)]
pub fn open_project_page<R: Runtime>(app: AppHandle<R>) -> Result<(), OpenError> {
    let targets = installed(&app)?;
    let result = targets.opener.open_url(PROJECT_URL);
    fail(&targets, WarningKind::ProjectPageOpenFailed, result)
}

/// The installed targets, or the `OpenError` of an app where `run()` installed
/// nothing (no line: nothing was tried).
fn installed<R: Runtime>(app: &AppHandle<R>) -> Result<tauri::State<'_, Targets>, OpenError> {
    app.try_state::<Targets>()
        .ok_or_else(|| OpenError::target(&io::Error::from(io::ErrorKind::Unsupported)))
}

/// A failed open: the one `kind` line (the OS code only) and the `open_reason.*` error.
fn fail(targets: &Targets, kind: WarningKind, result: io::Result<()>) -> Result<(), OpenError> {
    result.map_err(|err| {
        if let Some(log) = targets.log.as_deref() {
            log.write(LogEvent::Warning {
                kind,
                os_code: err.raw_os_error(),
            });
        }
        OpenError::target(&err)
    })
}
