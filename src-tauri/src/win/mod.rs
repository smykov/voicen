//! The Windows dictation adapters (T-006 invariants 1-4): they carry out and stamp,
//! and decide nothing. Each implements one core port (`voicen_core::platform`) or,
//! for the hotkey, calls the session's inputs; the Win32 numbers come from
//! `voicen_core::win32_data`. Windows CI proves them (`src-tauri/tests/{hotkey,
//! capture,clipboard,paste}.rs`). `shell_open` is the tray's Explorer opener, the
//! shell's `logs_folder::FolderOpener` port (T-071, `src-tauri/tests/tray.rs`). `crash` holds
//! the crash records' frame source, module resolver, exception filter and OS
//! version (T-024, `src-tauri/tests/crash.rs`). `track_capture` is the call mode's
//! `TrackSource` (mic and system loopback, QPC capture stamps; T-127,
//! `src-tauri/tests/call_capture.rs`). `audio_notify` is the call mode's `DeviceEventsFactory`
//! (an `IMMNotificationClient` that only posts typed events) and `CommunicationsCheck` (T-150,
//! `src-tauri/tests/call_notify.rs`). `toast` is the dictation's `Notifier`: one `toast`
//! thread showing WinRT toasts (T-210, `src-tauri/tests/feedback.rs`), the one module that
//! uses WinRT, so its thread takes [`pin_mta`] first (T-337: `windows-core` caches each WinRT
//! activation factory for the life of the process, so once a factory was used the MTA must
//! outlive every [`ComGuard`]). `save_dialog` is the Calls window's `call::SaveDialog`:
//! `IFileSaveDialog` on its own STA thread per pick (T-142, `src-tauri/tests/save_dialog.rs`
//! for the cancel mapping). `exit_dialog` is the tray Exit's `call::ExitConfirm`: the system
//! Yes / No `MessageBoxW` (T-145, `src-tauri/tests/call_lifecycle.rs` drives the port with a
//! fake). `end_session` is the loop thread's `WM_ENDSESSION(TRUE)` hook that ends the process
//! (the call finalized, the session ended) before tao's own handler (T-145,
//! `src-tauri/tests/call_lifecycle.rs`). `call_delete` is `calls_delete`'s `FolderDeleter`: a
//! claim is a `DELETE`-access open sharing delete only (T-153, `src-tauri/tests/call_ipc.rs`
//! holds a real share lock).

pub mod audio_notify;
pub mod call_delete;
pub mod capture;
pub mod clipboard;
pub mod crash;
pub mod end_session;
pub mod exit_dialog;
pub mod hotkey;
pub mod paste;
pub mod purge;
pub mod save_dialog;
pub mod shell_open;
pub mod toast;
pub mod track_capture;

use std::marker::PhantomData;
use std::sync::OnceLock;

use voicen_core::secrets::CredentialError;
use windows::core::HRESULT;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, WIN32_ERROR};
use windows::Win32::System::Com::{
    CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
};

/// The Win32 code of a failed call (the HRESULT when it is not a Win32 one): the
/// only part of an OS error a log line carries (#45; never its text).
pub(crate) fn os_code(err: &windows::core::Error) -> i32 {
    WIN32_ERROR::from_error(err)
        .map(|code| code.0 as i32)
        .unwrap_or(err.code().0)
}

/// `s` as a NUL-terminated UTF-16 string (a `PCWSTR` argument). The one copy for the
/// Credential Manager callers, `credentials` and `win::purge` (T-167).
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A key-port error carrying the Win32 `code`.
pub(crate) fn credential_error(code: WIN32_ERROR) -> CredentialError {
    CredentialError {
        os_code: code.0 as i32,
    }
}

/// Overwrites `bytes` with zeros in a way the compiler keeps (key material).
pub(crate) fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

/// COM on the current thread (MTA): `CoUninitialize` on drop only after a successful
/// `CoInitializeEx`; `RPC_E_CHANGED_MODE` (the thread is already an STA) is usable as is.
/// Not `Send`: it must drop on the thread that made it. The one guard of the threads that
/// call COM or WinRT (`audio_notify`, `toast`). It is per thread and balanced: when the
/// last MTA thread drops it, the apartment empties. That is right for COM calls and wrong
/// for WinRT, whose factories stay cached after the thread (T-337): the WinRT thread takes
/// [`pin_mta`] before its guard, the process-wide MTA pin that outlives every guard; a
/// thread that only calls COM (`audio_notify`) needs no pin.
pub(crate) struct ComGuard {
    owns: bool,
    _thread_bound: PhantomData<*mut ()>,
}

impl ComGuard {
    /// COM initialised on this thread, or the failed `CoInitializeEx` result.
    pub(crate) fn init() -> Result<ComGuard, HRESULT> {
        // SAFETY: no reserved pointer; balanced by `Drop` when it succeeded.
        let result: HRESULT = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() || result == RPC_E_CHANGED_MODE {
            Ok(ComGuard {
                owns: result.is_ok(),
                _thread_bound: PhantomData,
            })
        } else {
            Err(result)
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owns {
            // SAFETY: balances this thread's successful `CoInitializeEx`.
            unsafe { CoUninitialize() };
        }
    }
}

/// The process's MTA pin (T-337): what the first [`pin_mta`] answered, kept for the rest of
/// the process life. `Ok` holds the usage cookie's address: `CO_MTA_USAGE_COOKIE` is a raw
/// pointer (not `Send`), so the static keeps it as an integer, and nothing ever hands it to
/// `CoDecrementMTAUsage` or `windows_core::Owned`. `Err` is the failure every later call
/// answers: the pin is never retried.
static MTA_PIN: OnceLock<Result<usize, HRESULT>> = OnceLock::new();

/// Keeps the COM multithreaded apartment (MTA) alive until the process exits, whichever
/// threads enter or leave COM (T-337). `windows-core` caches each agile WinRT activation
/// factory (`XmlDocument`, `ToastNotification`, `ToastNotificationManager`) in a static for
/// the life of the process and never clears it; when the last MTA thread ends, COM frees
/// the MTA's resources, the cached factory's memory among them (T-337's run: the next toast
/// thread faulted in `XmlDocument::new`), and the next WinRT call goes through the stale
/// pointer. `CoIncrementMTAUsage` holds one usage of the MTA that no thread's
/// `CoUninitialize` releases. Taken once per process: the first call's result is kept in
/// [`MTA_PIN`] and every later call answers it. The caller ([`toast::run`]) logs the failure
/// and drops the offers; a thread that only calls COM needs no pin.
pub(crate) fn pin_mta() -> Result<(), HRESULT> {
    MTA_PIN
        .get_or_init(|| {
            // SAFETY: no reserved pointer; the cookie is kept in `MTA_PIN`, never freed.
            unsafe { CoIncrementMTAUsage() }
                .map(|cookie| cookie.0.expose_provenance())
                .map_err(|err| err.code())
        })
        .map(|_| ())
}
