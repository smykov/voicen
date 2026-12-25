# T-299: turns Windows crash reports on for every process this shell starts from now on.
# Dot-source it in a pwsh step before cargo (like scripts/ci/visible-windows.ps1). Windows only.
#
# Windows Error Reporting is not invoked for a process whose error mode holds
# SEM_NOGPFAULTERRORBOX (0x2), and a child inherits the mode (Microsoft Learn, SetErrorMode). A test
# process that cargo started from the windows job's pwsh got 0x8003 and left no file (run
# 51720315072). Only that bit is cleared, in this shell's own process; the other bits stay. Neither
# rustup nor cargo sets it again (read in source, docs/decisions/windows-ci-runner.md).
#
# It starts nothing and hides nothing: cargo runs in the step itself, with its own exit code. A mode
# that cannot be cleared throws, which turns the step red. "Test the shell" and the canary step run
# this same line; the canary's verdict (scripts/ci/wer-crash.sh canary) is the proof that the test
# process gets the cleared mode.

Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;

public static class VoicenErrorMode {
    public const uint NoGpFaultErrorBox = 0x2;

    [DllImport("kernel32.dll")]
    public static extern uint GetErrorMode();

    [DllImport("kernel32.dll")]
    private static extern uint SetErrorMode(uint mode);

    // Clears the bit; true when it is clear afterwards.
    public static bool ClearNoGpFaultErrorBox() {
        SetErrorMode(GetErrorMode() & ~NoGpFaultErrorBox);
        return (GetErrorMode() & NoGpFaultErrorBox) == 0;
    }
}
'@

$errorModeBefore = [VoicenErrorMode]::GetErrorMode()
if (-not [VoicenErrorMode]::ClearNoGpFaultErrorBox()) {
    throw "crash-reports-on: this shell's error mode still holds bit 0x2, so a crash would leave no report"
}
'crash-reports-on: error mode 0x{0:x} -> 0x{1:x}' -f $errorModeBefore, [VoicenErrorMode]::GetErrorMode()
