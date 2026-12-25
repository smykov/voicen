#!/usr/bin/env bash
# T-299 stage 1 (decisions #503): the windows job's crash reports of the shell tests. A test process
# can end with a native fail-fast (0xc0000409) after its tests passed, with nothing on stderr; the
# exit code names no thread. Windows Error Reporting (WER) writes a minidump of it, cdb reads it.
#
# Usage: scripts/ci/wer-crash.sh setup
#          Turns on WER LocalDumps for every process of the machine (HKLM, needs an elevated
#          shell, as the runner's is): minidumps go to $RUNNER_TEMP/voicen-shell-crashes, which it
#          creates. A failed reg call is an error, with reg's own text above it.
#        scripts/ci/wer-crash.sh analyze
#          One cdb run (faulting stack, all stacks, !analyze -v) per *.dmp of that folder. No file
#          is a pass and says so. A missing cdb or a failed cdb run is an error naming the file;
#          the other files are still analysed.
#        scripts/ci/wer-crash.sh canary <log> <exit code>
#          The verdict on the run of src-tauri/tests/wer_canary.rs (log and exit code of cargo):
#          its test passed, then the process fail-fasted, cargo turned red, and the analysis of
#          its own file names wer_canary_fastfail.
#
# The repository is public, so the log is too: never printed or uploaded are a crash file's content
# and the environment (cdb gets no memory-display command and no !peb).
#
# cdb: from PATH, else the Windows Kits path. Symbols: the test exes' PDBs in target/debug/deps,
# then Microsoft's symbol server, cached under RUNNER_TEMP.
#
# Exit 0: as described. Exit 1: refused (one "::error::" line per reason). Exit 2: wrong usage.
# Exit 3: cannot run. Host-tested by scripts/ci/wer-crash.test.sh with a fake cdb and reg (make
# check-wer-crash); the real WER and cdb run only in the windows job.
set -uo pipefail

commands='.ecxr; kn; ~*kn; !analyze -v; q'
key='HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps'

usage() {
  echo "usage: wer-crash.sh setup | analyze | canary <log> <exit code>" >&2
  exit 2
}

# Git Bash rewrites arguments that look like paths ("/v", "srv*C:\..."): off for reg and cdb, so
# every path handed to them is already in Windows form (win_path).
native() { MSYS2_ARG_CONV_EXCL='*' "$@"; }
if command -v cygpath >/dev/null 2>&1; then
  win_path() { cygpath -w "$1"; }
  bash_path() { cygpath -u "$1"; }
else # the host test
  win_path() { printf '%s\n' "$1"; }
  bash_path() { printf '%s\n' "$1"; }
fi

setup() {
  mkdir -p "$folder" || { echo "::error::wer-crash: cannot create $folder"; return 1; }
  # DumpType 1: a minidump, which holds every thread's stack and the module list.
  if ! native reg add "$key" /v DumpFolder /t REG_EXPAND_SZ /d "$(win_path "$folder")" /f ||
    ! native reg add "$key" /v DumpType /t REG_DWORD /d 1 /f; then
    echo "::error::wer-crash: reg could not turn on the crash reports of the shell tests"
    return 1
  fi
  echo "wer-crash: crash files of this job go to $folder"
}

find_cdb() {
  local kits='/c/Program Files (x86)/Windows Kits/10/Debuggers/x64/cdb.exe'
  if command -v cdb >/dev/null 2>&1; then
    echo cdb
  elif [ -f "$kits" ]; then
    echo "$kits"
  fi
}

# analyze_files <file name prefix>: every crash file whose name starts with it.
analyze_files() {
  local files file name cdb deps symbols rc bad=0
  shopt -s nullglob
  files=("$folder/$1"*.dmp)
  shopt -u nullglob
  if [ "${#files[@]}" = 0 ]; then
    echo "wer-crash: no crash file found in $folder"
    return 0
  fi
  cdb="$(find_cdb)"
  if [ -z "$cdb" ]; then
    for file in "${files[@]}"; do
      echo "::error::wer-crash: cdb not found (PATH, Windows Kits), so ${file##*/} is not analysed"
    done
    return 1
  fi
  deps="$(win_path "$root/target/debug/deps")"
  symbols="$deps;srv*$(win_path "$temp/voicen-symbols")*https://msdl.microsoft.com/download/symbols"
  for file in "${files[@]}"; do
    name="${file##*/}"
    echo "wer-crash: analysis of $name"
    # stdin closed: a cdb left at its prompt ends instead of waiting for the step's bound.
    native "$cdb" -y "$symbols" -i "$symbols" -z "$(win_path "$file")" -c "$commands" </dev/null 2>&1
    rc=$?
    if [ "$rc" != 0 ]; then
      echo "::error::wer-crash: cdb failed on $name with exit code $rc"
      bad=1
    fi
  done
  return "$bad"
}

canary() { # <log> <exit code>
  local log="$1" code="$2" analysis="$temp/wer-canary-analysis.log" bad=0
  refuse() { echo "::error::wer-crash canary: $1"; bad=1; }
  analyze_files wer_canary | tee "$analysis" || refuse "the analysis of the canary's crash file failed"
  grep -qF 'wer_canary_fastfail' "$analysis" || refuse "no analysis names wer_canary_fastfail"
  [[ "$code" =~ ^[0-9]+$ && ! "$code" =~ ^0+$ ]] || refuse "cargo's exit code is '$code', want a failure"
  if [ -f "$log" ]; then
    grep -qF 'test result: ok. 1 passed' "$log" || refuse "the canary's test did not run and pass"
    grep -qF '0xc0000409' "$log" || refuse "cargo's log does not hold 0xc0000409"
  else
    refuse "cargo's log $log not found"
  fi
  [ "$bad" = 0 ] && echo "wer-crash canary: ok: a fail-fast after passed tests is red and its stack is named"
  return "$bad"
}

case "$#:${1:-}" in
  1:setup | 1:analyze | 3:canary) ;;
  *) usage ;;
esac
if [ -z "${RUNNER_TEMP:-}" ]; then
  echo "wer-crash: cannot run: RUNNER_TEMP is not set" >&2
  exit 3
fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
temp="$(bash_path "$RUNNER_TEMP")"
folder="$temp/voicen-shell-crashes"

case "$1" in
  setup) setup ;;
  analyze) analyze_files "" ;;
  canary) canary "$2" "$3" ;;
esac
