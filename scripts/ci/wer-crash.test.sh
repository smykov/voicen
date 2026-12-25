#!/usr/bin/env bash
# T-299 stage 1 (decisions #503): host test of scripts/ci/wer-crash.sh, the windows job's one
# script for WER LocalDumps of the shell tests and their cdb analysis, and of its wiring in
# .github/workflows/ci.yml. Offline, with a fake cdb and a fake reg on PATH.
#
# The script's contract:
#   setup                    reg (from PATH) turns on HKLM ...\Windows Error Reporting\LocalDumps
#                            with DumpFolder under RUNNER_TEMP; a failed reg call is not a pass.
#   analyze                  every *.dmp under RUNNER_TEMP gets one cdb run (cdb from PATH or the
#                            Windows Kits path) with exactly the commands of CMDS below. None
#                            found: "no crash file found", exit 0. Files but no cdb: "cdb not
#                            found", non-zero, the files named. A failed cdb run is reported
#                            naming the file and the exit code, the other files are still
#                            analysed, and the exit is non-zero. It waits up to 30 s for a
#                            first file, and until a file stops growing.
#   canary <log> <exit code> the verdict on the run of src-tauri/tests/wer_canary.rs: passes only
#                            when cargo's exit code is a number, signed or not, and not 0, the log
#                            holds "test result: ok. 1 passed", 0xc0000409 and the canary's error
#                            mode with bit 0x2 clear, and the analysis of the canary's own file
#                            (wer_canary*.dmp) names wer_canary_fastfail.
# Never printed (the repository is public): the content of a dump file, the environment.
#
# Usage: scripts/ci/wer-crash.test.sh   (host bash)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/wer-crash.sh"
ci="$root/.github/workflows/ci.yml"
[ -f "$ci" ] || { echo "wer-crash.test: cannot run: $ci not found" >&2; exit 3; }
command -v cdb >/dev/null 2>&1 && { echo "wer-crash.test: cannot run: a real cdb is on PATH" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "wer-crash.test: cannot run: mktemp" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

CMDS='.ecxr; kn; ~*kn; !analyze -v; q'
CANARY_ENV='obviously-fake-env-canary-T299'
CANARY_BYTES='obviously-fake-memory-canary-T299'

failed=0
passed=0
out=""
rc=0
check() { # <what> <command...>
  local what="$1"
  shift
  if "$@"; then
    passed=$((passed + 1))
  else
    echo "FAIL $what" >&2
    sed 's/^/       | /' <<<"rc=$rc"$'\n'"$out" >&2
    failed=$((failed + 1))
  fi
}
has() { grep -q -F -- "$1" <<<"$out"; }
hasnt() { ! has "$1"; }

# ---- fakes ---------------------------------------------------------------------------------
mkdir -p "$tmp/bin-cdb" "$tmp/bin-reg" "$tmp/bin-sleep"
# sleep (on PATH in every run): returns at once and counts its calls. Call $FAKE_SLEEP_PLANT_AT
# writes the file $FAKE_SLEEP_PLANT; the first $FAKE_SLEEP_GROW_FOR calls append to $FAKE_SLEEP_GROW.
cat >"$tmp/bin-sleep/sleep" <<'EOF'
#!/usr/bin/env bash
echo x >>"$FAKE_SLEEP_LOG"
n="$(grep -c x "$FAKE_SLEEP_LOG")"
[ "${FAKE_SLEEP_PLANT_AT:-0}" = "$n" ] && echo late >"$FAKE_SLEEP_PLANT"
[ "$n" -le "${FAKE_SLEEP_GROW_FOR:-0}" ] && echo more >>"$FAKE_SLEEP_GROW"
exit 0
EOF
# cdb: one line per argument into $FAKE_CDB_LOG (call by call), prints a stack naming the file
# given by -z; the call number $FAKE_CDB_FAIL_AT (one call only) exits 7.
cat >"$tmp/bin-cdb/cdb" <<'EOF'
#!/usr/bin/env bash
n=$(( $(grep -c '^--call--$' "$FAKE_CDB_LOG" 2>/dev/null) + 1 ))
{ echo '--call--'; printf '%s\n' "$@"; } >>"$FAKE_CDB_LOG"
z=""
while [ "$#" -gt 0 ]; do
  [ "$1" = -z ] && { z="${2:-}"; break; }
  shift
done
echo "STACK_TEXT of ${z##*[/\\]}: ${FAKE_CDB_FRAME:-ucrtbase!abort}"
[ "${FAKE_CDB_FAIL_AT:-0}" = "$n" ] && exit 7
exit 0
EOF
cat >"$tmp/bin-reg/reg" <<'EOF'
#!/usr/bin/env bash
n=$(( $(grep -c '^--call--$' "$FAKE_REG_LOG" 2>/dev/null) + 1 ))
{ echo '--call--'; printf '%s\n' "$@"; } >>"$FAKE_REG_LOG"
[ "${FAKE_REG_FAIL_AT:-0}" = "$n" ] && { echo 'ERROR: Access is denied.' >&2; exit 1; }
exit 0
EOF
chmod +x "$tmp/bin-cdb/cdb" "$tmp/bin-reg/reg" "$tmp/bin-sleep/sleep"
export FAKE_SLEEP_LOG="$tmp/sleep.log"
export FAKE_CDB_LOG="$tmp/cdb.log" FAKE_REG_LOG="$tmp/reg.log" TW_ENV_CANARY="$CANARY_ENV"

# A fresh RUNNER_TEMP (with a blank in its name, as a Windows profile path may have).
new_temp() { rt="$(mktemp -d "$tmp/runner temp.XXXXXX")"; : >"$FAKE_CDB_LOG"; : >"$FAKE_REG_LOG"; : >"$FAKE_SLEEP_LOG"; }
# run <PATH prefix dirs, : separated, or ""> <script args...>, with RUNNER_TEMP=$rt.
run() {
  local pre="$1"
  shift
  out="$(RUNNER_TEMP="$rt" PATH="${pre:+$pre:}$tmp/bin-sleep:$PATH" bash "$script" "$@" 2>&1)"
  rc=$?
}
# The folder setup names in the registry: the argument of /d following /v DumpFolder.
dump_folder() {
  awk 'w && prev ~ /^\/\/?d$/ { print; exit } /^DumpFolder$/ { w = 1 } { prev = $0 }' "$FAKE_REG_LOG"
}
# plant <name...>: files in the folder setup named (made by setup, or made here).
plant() {
  local d f
  run "$tmp/bin-reg" setup
  d="$(dump_folder)"
  case "$d" in "$rt"/*) ;; *) d="$rt/unknown" ;; esac
  mkdir -p "$d"
  for f in "$@"; do printf '%s\n' "$CANARY_BYTES" >"$d/$f"; done
}
cdb_calls() { grep -c '^--call--$' "$FAKE_CDB_LOG"; }
# cdb_opened <name>: a cdb run got -z <...name>.
cdb_opened() { awk -v n="$1" 'prev == "-z" && substr($0, length($0) - length(n) + 1) == n { f = 1 } { prev = $0 } END { exit !f }' "$FAKE_CDB_LOG"; }
# Every cdb run got exactly CMDS after -c.
cdb_cmds_are_owned() {
  [ "$(cdb_calls)" -gt 0 ] &&
    [ "$(grep -c -x -F -- '-c' "$FAKE_CDB_LOG")" = "$(cdb_calls)" ] &&
    [ "$(awk 'prev == "-c" { print } { prev = $0 }' "$FAKE_CDB_LOG" | grep -c -x -F -- "$CMDS")" = "$(cdb_calls)" ]
}

# ---- setup ---------------------------------------------------------------------------------
check "scripts/ci/wer-crash.sh exists" test -f "$script"

new_temp
run "$tmp/bin-reg" setup
check "setup: exit 0 with a working reg" test "$rc" = 0
check "setup: the registry key is HKLM's Windows Error Reporting LocalDumps" \
  grep -q -E '^(HKLM|HKEY_LOCAL_MACHINE)\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps' "$FAKE_REG_LOG"
folder="$(dump_folder)"
under_temp() { case "$folder" in "$rt"/?*) return 0 ;; *) return 1 ;; esac; }
check "setup: DumpFolder lies under RUNNER_TEMP (got '$folder')" under_temp
check "setup: the DumpFolder exists" test -d "$folder"
reg_calls="$(grep -c '^--call--$' "$FAKE_REG_LOG")"
[ "$reg_calls" -ge 1 ] || reg_calls=1
for n in $(seq 1 "$reg_calls"); do
  new_temp
  FAKE_REG_FAIL_AT="$n" run "$tmp/bin-reg" setup
  check "setup: reg call $n of $reg_calls failing once is not a pass" test "$rc" != 0
  check "setup: reg call $n failing: reg's own error is printed" has 'Access is denied.'
done

# The folder cannot be made (a file stands at its path): a working reg alone is not a pass.
new_temp
: >"$rt/voicen-shell-crashes"
run "$tmp/bin-reg" setup
check "setup: a DumpFolder that cannot be created is not a pass" test "$rc" != 0

# ---- analyze -------------------------------------------------------------------------------
new_temp
plant
run "$tmp/bin-cdb" analyze
check "analyze, nothing crashed: exit 0" test "$rc" = 0
check "analyze, nothing crashed: says 'no crash file found'" has 'no crash file found'
check "analyze, nothing crashed: does not say cdb is missing" hasnt 'cdb not found'
check "analyze, nothing crashed: cdb is not run" test "$(cdb_calls)" = 0

new_temp
plant call_dictation-1.exe.100.dmp
run "" analyze
check "analyze, a file and no cdb: non-zero" test "$rc" != 0
check "analyze, a file and no cdb: says 'cdb not found'" has 'cdb not found'
check "analyze, a file and no cdb: does not say nothing crashed" hasnt 'no crash file found'
check "analyze, a file and no cdb: names the file" has 'call_dictation-1.exe.100.dmp'
check "analyze, a file and no cdb: the file's content is not printed" hasnt "$CANARY_BYTES"

new_temp
plant call_dictation-1.exe.100.dmp "hotkey-2.exe.200.dmp" tray-3.exe.300.dmp
run "$tmp/bin-cdb" analyze
check "analyze, three files: exit 0" test "$rc" = 0
check "analyze, three files: one cdb run per file" test "$(cdb_calls)" = 3
for f in call_dictation-1.exe.100.dmp hotkey-2.exe.200.dmp tray-3.exe.300.dmp; do
  check "analyze, three files: cdb opened $f" cdb_opened "$f"
  check "analyze, three files: the output of cdb for $f is printed" has "STACK_TEXT of $f"
done
check "analyze: every cdb run gets exactly the commands '$CMDS'" cdb_cmds_are_owned
check "analyze: no dump content in the output" hasnt "$CANARY_BYTES"
check "analyze: no environment in the output" hasnt "$CANARY_ENV"

# WER may write late: a file that appears during the wait is analysed, the wait ends without one,
# and a growing file is opened only after it stopped.
sleeps() { grep -c x "$FAKE_SLEEP_LOG"; }
new_temp
plant
FAKE_SLEEP_PLANT="$(dump_folder)/late-1.exe.1.dmp" FAKE_SLEEP_PLANT_AT=5 run "$tmp/bin-cdb" analyze
check "analyze, a file written 5 s late: exit 0" test "$rc" = 0
check "analyze, a file written 5 s late: cdb opened it" cdb_opened late-1.exe.1.dmp
new_temp
plant
run "$tmp/bin-cdb" analyze
check "analyze, no file: the wait is bounded (want 30 s, got $(sleeps))" test "$(sleeps)" = 30
new_temp
plant grow-1.exe.1.dmp
FAKE_SLEEP_GROW="$(dump_folder)/grow-1.exe.1.dmp" FAKE_SLEEP_GROW_FOR=4 run "$tmp/bin-cdb" analyze
check "analyze, a growing file: opened after it stopped (want 5 s, got $(sleeps))" test "$(sleeps)" = 5
check "analyze, a growing file: cdb opened it" cdb_opened grow-1.exe.1.dmp

# A cdb run that fails once: the first call, then the last call.
for at in 1 2; do
  new_temp
  plant a-1.exe.1.dmp b-2.exe.2.dmp
  FAKE_CDB_FAIL_AT="$at" run "$tmp/bin-cdb" analyze
  check "analyze, cdb run $at of 2 fails: non-zero" test "$rc" != 0
  check "analyze, cdb run $at of 2 fails: both files still analysed" test "$(cdb_calls)" = 2
  failed_file="$(awk 'prev == "-z" { print } { prev = $0 }' "$FAKE_CDB_LOG" | sed -n "${at}p")"
  failed_file="${failed_file##*[/\\]}"
  report() { awk -v f="$failed_file" 'index($0, "cdb failed") && index($0, f) && /(^|[^0-9A-Za-z_])7([^0-9A-Za-z_]|$)/ { n = 1 } END { exit !n }' <<<"$out"; }
  check "analyze, cdb run $at fails: a line says 'cdb failed', naming '$failed_file' and exit 7" report
done

# ---- canary verdict ------------------------------------------------------------------------
canary_log() { # <file> <result line> <error line>
  printf '%s\n' 'running 1 test' "$mode_line" "$2" 'error: test failed' "$3" >"$1"
}
mode_line='wer_canary: error mode 0x8001'
ok_line='test result: ok. 1 passed; 0 failed; 0 ignored'
err_line='process didn'"'"'t exit successfully: `wer_canary-0.exe --ignored` (exit code: 0xc0000409, STATUS_STACK_BUFFER_OVERRUN)'
canary() { # <exit code> <log result line> <log error line> <frame> <files...>
  local code="$1" res="$2" err="$3" frame="$4"
  shift 4
  new_temp
  plant "$@"
  canary_log "$tmp/canary.log" "$res" "$err"
  FAKE_CDB_FRAME="$frame" run "$tmp/bin-cdb" canary "$tmp/canary.log" "$code"
}
canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: red run, result line, 0xc0000409 and the named frame pass" test "$rc" = 0
check "canary: the analysis is in the log" has 'STACK_TEXT of wer_canary-0.exe.9.dmp: wer_canary!wer_canary_fastfail'
canary 0 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: cargo exit 0 is refused" test "$rc" != 0
# pwsh gives a native exit code as a signed number: 0xc0000409 is -1073740791.
canary -1073740791 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: a negative exit code, as pwsh gives it, passes" test "$rc" = 0
for code in 00 -0 - '' abc 0xc0000409 '1 2'; do
  canary "$code" "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
  check "canary: the exit code '$code' is refused" test "$rc" != 0
  check "canary: the exit code '$code' is named in the refusal" has "cargo's exit code is '$code'"
done
# The mode decides whether Windows writes a crash file at all (bit 0x2: it does not).
for mode in 0x0 0x1 0x8001; do
  mode_line="wer_canary: error mode $mode"
  canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
  check "canary: error mode $mode (bit 0x2 clear) passes" test "$rc" = 0
done
for mode in 0x2 0x3 0x8003; do
  mode_line="wer_canary: error mode $mode"
  canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
  check "canary: error mode $mode (bit 0x2 set) is refused, even with a file and its frame" test "$rc" != 0
  check "canary: error mode $mode: the refusal says why" has "error mode $mode holds bit 0x2"
done
mode_line='no mode here'
canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: a log without the error mode is refused" test "$rc" != 0
check "canary: a log without the error mode: the refusal says so" has 'printed no error mode'
mode_line='wer_canary: error mode 0x8001'
canary 101 'test result: FAILED. 0 passed; 1 failed' "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: a run whose test did not pass is refused" test "$rc" != 0
canary 101 'test result: ok. 0 passed; 0 failed; 1 filtered out' "$err_line" wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: a run of zero tests is refused" test "$rc" != 0
canary 101 "$ok_line" 'error: linking failed' wer_canary!wer_canary_fastfail wer_canary-0.exe.9.dmp
check "canary: a red run without 0xc0000409 is refused" test "$rc" != 0
canary 101 "$ok_line" "$err_line" ucrtbase!abort wer_canary-0.exe.9.dmp
check "canary: an analysis that does not name wer_canary_fastfail is refused" test "$rc" != 0
canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail
check "canary: no file written is refused" test "$rc" != 0
check "canary: no file written says 'no crash file found'" has 'no crash file found'
canary 101 "$ok_line" "$err_line" wer_canary!wer_canary_fastfail other-1.exe.5.dmp
check "canary: only another process's file is refused" test "$rc" != 0
new_temp
plant wer_canary-0.exe.9.dmp
canary_log "$tmp/canary.log" "$ok_line" "$err_line"
FAKE_CDB_FRAME=wer_canary!wer_canary_fastfail FAKE_CDB_FAIL_AT=1 run "$tmp/bin-cdb" canary "$tmp/canary.log" 101
check "canary: a failed cdb run is refused, even with the frame printed" test "$rc" != 0
new_temp
plant wer_canary-0.exe.9.dmp
FAKE_CDB_FRAME=wer_canary!wer_canary_fastfail run "$tmp/bin-cdb" canary "$tmp/absent.log" 101
check "canary: an absent log is refused" test "$rc" != 0

# ---- wiring in ci.yml (raw text, P-020) ----------------------------------------------------
# step <title>: the step's lines, from its '      - name: <title>' to the next step or job,
# blank lines and comment lines dropped.
step() {
  awk -v t="      - name: $1" '
    $0 == t { on = 1; print; next }
    on && (/^      - / || /^  [^ #]/) { exit }
    on && $0 !~ /^[[:space:]]*(#|$)/ { print }
  ' "$ci"
}
# line_of <title>: the line number of the title, only when it occurs exactly once; else 0.
line_of() { awk -v t="      - name: $1" '$0 == t { n++; l = NR } END { print (n == 1 ? l : 0) }' "$ci"; }

t_setup='Crash reports of the shell tests (T-299)'
t_test='Test the shell'
t_analyze='Analysis of a shell test crash (T-299)'
t_canary='Shell test crash failure branch (a test exe that fail-fasts after its tests passed; T-299)'

want_setup="      - name: $t_setup
        shell: bash
        run: bash scripts/ci/wer-crash.sh setup"
want_test="      - name: $t_test
        timeout-minutes: 30
        run: |
          . ./scripts/ci/crash-reports-on.ps1
          cargo test -p voicen --no-fail-fast"
want_analyze="      - name: $t_analyze
        if: \${{ failure() }}
        timeout-minutes: 15
        shell: bash
        run: bash scripts/ci/wer-crash.sh analyze"
want_canary="      - name: $t_canary
        if: \${{ !startsWith(github.ref, 'refs/tags/v') }}
        timeout-minutes: 30
        run: |
          . ./scripts/ci/crash-reports-on.ps1
          cargo test -p voicen --test wer_canary -- --ignored 2>&1 | ForEach-Object { \"\$_\" } | Tee-Object -Variable lines
          \$code = \$LASTEXITCODE
          \$log = \"\$env:RUNNER_TEMP/wer-canary.log\"
          Set-Content -LiteralPath \$log -Value \$lines
          & 'C:/Program Files/Git/bin/bash.exe' scripts/ci/wer-crash.sh canary \$log \$code"

same() { out="$(diff <(printf '%s\n' "$2") <(step "$1"))"; }
rc=0
check "ci.yml: the step '$t_test' is as owned (no continue-on-error, no swallowed exit code)" same "$t_test" "$want_test"
check "ci.yml: the step '$t_setup' is as owned" same "$t_setup" "$want_setup"
check "ci.yml: the step '$t_analyze' is as owned (only on failure, nothing hides the result)" same "$t_analyze" "$want_analyze"
check "ci.yml: the step '$t_canary' is as owned" same "$t_canary" "$want_canary"
# crash-reports-on.ps1 clears the error mode of the pwsh that starts cargo, so both cargo runs start
# from the job's default shell: no shell key on the step, no default for the workflow or a job.
check "scripts/ci/crash-reports-on.ps1 exists (what it does is proven by the canary step only)" \
  test -f "$root/scripts/ci/crash-reports-on.ps1"
default_shell() { out="$(step "$1")"; [ -n "$out" ] && ! grep -qE '^ *shell:' <<<"$out"; }
check "ci.yml: the step '$t_test' runs in the default shell" default_shell "$t_test"
check "ci.yml: the step '$t_canary' runs in the default shell" default_shell "$t_canary"
no_defaults() { out="$(grep -nE '^ *defaults:' "$ci")"; [ -z "$out" ]; }
check "ci.yml: no 'defaults:' changes the default shell" no_defaults
l_setup="$(line_of "$t_setup")"
l_test="$(line_of "$t_test")"
l_analyze="$(line_of "$t_analyze")"
l_canary="$(line_of "$t_canary")"
out="lines: setup=$l_setup test=$l_test analyze=$l_analyze canary=$l_canary"
check "ci.yml: the setup step stands once, before '$t_test'" test "$l_setup" -gt 0 -a "$l_setup" -lt "$l_test"
next_title="$(awk -v s="$l_test" 'NR > s && /^      - / { print; exit }' "$ci")"
check "ci.yml: the analysis step is the step right after '$t_test'" test "$next_title" = "      - name: $t_analyze"
check "ci.yml: the failure-branch step stands after the analysis step" test "$l_analyze" -gt 0 -a "$l_canary" -gt "$l_analyze"

if [ "$failed" -ne 0 ]; then
  echo "wer-crash.test: FAIL: $failed case(s) differ, $passed as expected" >&2
  exit 1
fi
echo "wer-crash.test: ok: $passed case(s)"
