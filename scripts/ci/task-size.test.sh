#!/usr/bin/env bash
# T-256 (PRINCIPLES.md P-019, decisions #351 Q2, #388 Q1(a) Q3(a); docs/tasks/T-256.md): host test of
# scripts/ci/task-size.sh, the warning that names every task record over 40960 bytes.
#
# THE CONTRACT (every line below is pinned by a case):
#
#   Interface. scripts/ci/task-size.sh [TASKS_DIR]
#     TASKS_DIR defaults to docs/tasks under the project root (the script's own ../..); the test
#     passes a fixture directory in a temp dir. Executable, host bash, no network, no Docker.
#   Decision. The raw byte count (`wc -c`) of each file in TASKS_DIR whose basename matches the owned
#     literal ^T-[0-9]+\.md$ is compared with the owned threshold 40960: strictly greater -> warning.
#     `T-<n>.history.md` and `_task-template.md` never match. No Markdown, YAML or section parsing.
#   Output. One line on stdout per oversized record, starting with `warning:` and naming the file's
#     basename (T-1.md) and its size in bytes (40961). Nothing else on stdout, nothing on stderr.
#     A tree with no oversized record prints nothing.
#   Exit. 0 always for this input (a warning, not a failure: owner decision #388 Q1 (a)).
#
# Usage: scripts/ci/task-size.test.sh   (host bash)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/task-size.sh"
tmp="$(mktemp -d)" || { echo "task-size.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

failed=0
passed=0
fail() {
  echo "FAIL $1" >&2
  [ -z "${2:-}" ] || sed 's/^/       | /' <<<"$2" >&2
  failed=$((failed + 1))
}
pass() {
  echo "ok   $1"
  passed=$((passed + 1))
}

# mk <path> <bytes>: a synthetic file of exactly <bytes> bytes.
mk() {
  head -c "$2" /dev/zero | tr '\0' 'x' >"$1"
}

# run <dir>: runs the script on <dir>; sets $out (stdout), $err (stderr), $got (exit code).
run() {
  if [ ! -x "$script" ]; then
    out="" err="script missing or not executable: $script" got=127
    return
  fi
  "$script" "$1" >"$tmp/out" 2>"$tmp/err"
  got=$?
  out="$(cat "$tmp/out")" err="$(cat "$tmp/err")"
}

# --- 0. the script exists and is executable
if [ -x "$script" ]; then
  pass "task-size.sh exists and is executable"
else
  fail "task-size.sh exists and is executable" "missing or not executable: scripts/ci/task-size.sh (T-256 not implemented)"
fi

# --- 1. mixed tree: only T-1.md (40961 B) is reported
mixed="$tmp/mixed"
mkdir -p "$mixed"
mk "$mixed/T-1.md" 40961
mk "$mixed/T-2.md" 40960
mk "$mixed/T-3.history.md" 102400
mk "$mixed/_task-template.md" 102400
mk "$mixed/T-4.md" 1000
run "$mixed"
if [ "$got" = 0 ]; then pass "mixed tree: exit 0 (a warning, not a failure)"; else fail "mixed tree: exit 0" "exit $got; stderr: $err"; fi
lines="$(grep -c '' <<<"$out")"
if [ -n "$out" ] && [ "$lines" = 1 ]; then pass "mixed tree: exactly one output line"; else fail "mixed tree: exactly one output line" "$lines lines: $out"; fi
case "$out" in warning:*) pass "mixed tree: the line starts with warning:" ;; *) fail "mixed tree: the line starts with warning:" "$out" ;; esac
case "$out" in *T-1.md*) pass "mixed tree: the line names T-1.md" ;; *) fail "mixed tree: the line names T-1.md" "$out" ;; esac
case "$out" in *40961*) pass "mixed tree: the line carries the size 40961" ;; *) fail "mixed tree: the line carries the size 40961" "$out" ;; esac
mixed_ok=0
[ "$got" = 0 ] && case "$out" in *T-1.md*) mixed_ok=1 ;; esac
[ -z "$err" ] && pass "mixed tree: nothing on stderr" || fail "mixed tree: nothing on stderr" "$err"

# --- 2. the boundary: exactly 40960 B is not over the limit
case "$mixed_ok:$out" in 0:*|*T-2*) fail "40960 B record T-2.md is not reported (strictly greater)" "$out" ;; *) pass "40960 B record T-2.md is not reported (strictly greater)" ;; esac

# --- 3. side files and the template never match, however large
case "$mixed_ok:$out" in 0:*|*T-3*) fail "T-3.history.md (100 KB) is not reported" "$out" ;; *) pass "T-3.history.md (100 KB) is not reported" ;; esac
case "$mixed_ok:$out" in 0:*|*template*) fail "_task-template.md (100 KB) is not reported" "$out" ;; *) pass "_task-template.md (100 KB) is not reported" ;; esac
case "$mixed_ok:$out" in 0:*|*T-4*) fail "small record T-4.md is not reported" "$out" ;; *) pass "small record T-4.md is not reported" ;; esac

# --- 4. a tree with no oversized record: empty output, exit 0
clean="$tmp/clean"
mkdir -p "$clean"
mk "$clean/T-2.md" 40960
mk "$clean/T-4.md" 1000
mk "$clean/T-3.history.md" 102400
mk "$clean/_task-template.md" 102400
run "$clean"
if [ "$got" = 0 ] && [ -z "$out" ] && [ -z "$err" ]; then pass "clean tree: empty output, exit 0"; else fail "clean tree: empty output, exit 0" "exit $got; stdout: $out; stderr: $err"; fi

# --- 5. several oversized records: one line each, each naming its own size
multi="$tmp/multi"
mkdir -p "$multi"
mk "$multi/T-10.md" 50000
mk "$multi/T-200.md" 136262
mk "$multi/T-30.md" 100
run "$multi"
lines="$(grep -c '' <<<"$out")"
if [ "$got" = 0 ] && [ "$lines" = 2 ] && grep -q 'T-10\.md.*50000' <<<"$out" && grep -q 'T-200\.md.*136262' <<<"$out" && ! grep -q 'T-30' <<<"$out"; then
  pass "several oversized records: one line each with its own size"
else
  fail "several oversized records: one line each with its own size" "exit $got; $out"
fi

# --- 6. output order: by numeric ID (T-9 before T-10 before T-100; a plain glob sorts T-10, T-100, T-9)
ord="$tmp/ord"
mkdir -p "$ord"
mk "$ord/T-100.md" 41000
mk "$ord/T-9.md" 41000
mk "$ord/T-10.md" 41000
run "$ord"
order="$(grep -o 'T-[0-9]*\.md' <<<"$out" | tr '\n' ' ')"
if [ "$got" = 0 ] && [ "$order" = "T-9.md T-10.md T-100.md " ]; then
  pass "output is sorted by numeric ID"
else
  fail "output is sorted by numeric ID" "exit $got; order: $order"
fi

# --- 7. cannot run: a TASKS_DIR that is not a directory exits 3 with a message on stderr, nothing on stdout
run "$tmp/no-such-dir"
if [ "$got" = 3 ] && [ -z "$out" ] && [ -n "$err" ]; then
  pass "missing TASKS_DIR: exit 3, message on stderr"
else
  fail "missing TASKS_DIR: exit 3, message on stderr" "exit $got; stdout: $out; stderr: $err"
fi

echo "task-size.test: $passed passed, $failed failed"
[ "$failed" = 0 ] || exit 1
exit 0
