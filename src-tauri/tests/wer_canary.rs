//! T-299 failure-branch canary: a test process that fail-fasts after its tests passed, the shape
//! of the `call_dictation` sightings (0xc0000409 after "test result: ok", nothing on stderr).
//! Windows CI only (decision #5). The test is ignored, so the normal shell test step runs
//! nothing of it; only the windows job's step "Shell test crash failure branch" runs it with
//! `--ignored` and hands cargo's log and exit code to `scripts/ci/wer-crash.sh canary`, which
//! requires the red exit and the cdb analysis naming `wer_canary_fastfail`. Windows Error
//! Reporting is not invoked for a process whose inherited error mode holds SEM_NOGPFAULTERRORBOX
//! (0x2). Both steps clear that bit with `scripts/ci/crash-reports-on.ps1` before they start cargo;
//! the canary prints the mode it got, and the verdict refuses one that still holds the bit.
#![cfg(windows)]

use std::ffi::c_int;
use std::io::Write;

use windows::Win32::System::Diagnostics::Debug::GetErrorMode;

extern "C" {
    fn atexit(callback: extern "C" fn()) -> c_int;
}

/// `__fastfail(FAST_FAIL_FATAL_APP_EXIT)`: no unwinding, no exception filter, exit 0xc0000409.
/// The name is read by the verdict in the analysed stack, so it must not be inlined or mangled.
#[no_mangle]
#[inline(never)]
extern "C" fn wer_canary_fastfail() {
    // SAFETY: int 0x29 ends the process at once; nothing runs after it.
    unsafe { std::arch::asm!("int 0x29", in("ecx") 7u32, options(noreturn)) }
}

#[test]
#[ignore = "crashes its own process on purpose; run only by the windows job's failure-branch step"]
fn the_process_fail_fasts_after_its_tests_passed() {
    // SAFETY: GetErrorMode only reads this process's error mode.
    let mode = unsafe { GetErrorMode() };
    // Written to the handle itself: libtest hides what a passed test prints with the macros.
    writeln!(std::io::stderr(), "wer_canary: error mode {mode:#x}").expect("write to stderr");
    // libtest prints its result and returns from main; the CRT's exit then runs this.
    // SAFETY: the callback is a plain function that touches no Rust state.
    let registered = unsafe { atexit(wer_canary_fastfail) };
    assert_eq!(registered, 0, "atexit refused the canary callback");
}
