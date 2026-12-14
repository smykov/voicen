#!/usr/bin/env bash
# T-234 (docs/tasks/T-234.md, F-035): host test of scripts/ci/pipe-reader.sh, the tripwire that refuses a
# pipe into an early-exit reader in the shell sources of scripts/ci, scripts/hooks and scripts/licenses.
#
# THE CONTRACT THE DEVELOPER IMPLEMENTS (every line below is pinned by a case):
#
#   Interface: scripts/ci/pipe-reader.sh [<root>]
#   <root> defaults to the repo root of the script itself (the directory two levels above it). The checker
#   reads the three trees <root>/scripts/ci, <root>/scripts/hooks and <root>/scripts/licenses.
#   File set: every regular file under the three trees (recursive) whose name ends in .sh, or whose first
#   line is a #! line naming bash or sh (the hooks have no extension). Minus the checker's own fixture
#   dir <root>/scripts/ci/fixtures/pipe-reader/ (the real one holds the refused shapes on purpose).
#   Rule (lexical; decides_on in the task record): a line that, after joining, has an early-exit reader as
#   a pipe stage: grep with a short-option cluster holding q, m, l or L, or --quiet, --silent, --max-count,
#   --files-with-matches, --files-without-match; head; read; awk with exit before the next pipe; sed with a
#   q or Q command. "|" followed by "|" is not a pipe. A line whose first non-blank character is # is
#   skipped, and such a line never starts a join even when it ends in a pipe. A line ending in a single
#   pipe or in a backslash is joined with the next line. The text inside bash -c quotes counts.
#   Output and exit: each hit as "<path>:<line>" (the path may be relative to <root> or absolute, the line
#   is the pipeline's first line or the reader's line), on stdout or stderr. Exit 0: no hit. Exit 1: one
#   or more hits. Exit 3: <root> or any of the three trees is missing (or grep/awk cannot run).
#   The run on the real repo (no argument) exits 0: this test is red until every site is rewritten.
#
# Fixtures: scripts/ci/fixtures/pipe-reader/refused/*.fixture (line 2 is "# want: <line> [<line>...]", any
# of the lines named must appear as <name>:<line> in the output) and accepted/*.fixture. Each case copies
# one fixture to <tmp>/root/scripts/ci/<name>.sh and runs the checker on that root.
#
# This file passes the checker itself: no pipe into an early reader, refused shapes only in fixtures.
#
# Usage: scripts/ci/pipe-reader.test.sh   (host bash)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/pipe-reader.sh"
fx="$root/scripts/ci/fixtures/pipe-reader"
tmp="$(mktemp -d)" || { echo "pipe-reader.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

if [ ! -f "$script" ]; then
  echo "pipe-reader.test: FAIL: the checker scripts/ci/pipe-reader.sh is missing (T-234 implements it)" >&2
  exit 1
fi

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

# run <root> [args...]: sets $out (stdout and stderr together) and $got.
run() {
  out="$(bash "$script" "$@" 2>&1 </dev/null)"
  got=$?
}
# mkroot <case>: an empty root with the three trees; sets $r.
mkroot() {
  r="$tmp/$1/root"
  mkdir -p "$r/scripts/ci" "$r/scripts/hooks" "$r/scripts/licenses"
}

# ---- refused fixtures: exit 1, naming <file>:<line> ----------------------------------------------
refused_count=0
for f in "$fx"/refused/*.fixture; do
  [ -e "$f" ] || break
  refused_count=$((refused_count + 1))
  name="$(basename "$f" .fixture)"
  want="$(sed -n 's/^# want: //p' "$f")"
  mkroot "r-$name"
  cp "$f" "$r/scripts/ci/$name.sh"
  run "$r"
  bad=""
  [ "$got" -eq 1 ] || bad="exit: got [$got] want [1]"
  found=""
  for l in $want; do
    case "$out" in *"$name.sh:$l"*) found=1 ;; esac
  done
  [ -n "$found" ] || bad="$bad${bad:+; }the output does not name $name.sh:<$want>"
  if [ -z "$bad" ]; then pass "refused: $name"; else fail "refused: $name" "$bad"$'\n'"output: $out"; fi
done
[ "$refused_count" -ge 20 ] || fail "the refused fixture set is incomplete" "found $refused_count fixtures under $fx/refused"

# The fixtures the task names must exist (a deleted fixture is a weaker test).
for n in grep-q grep-m grep-l grep-big-l grep-quiet-long grep-qF-cluster head awk-exit read sed-1q \
  multiline-trailing-pipe multiline-backslash bash-c; do
  [ -f "$fx/refused/$n.fixture" ] || fail "missing refused fixture $n"
done

# ---- accepted fixtures: exit 0, no hit ------------------------------------------------------------
accepted_count=0
for f in "$fx"/accepted/*.fixture; do
  [ -e "$f" ] || break
  accepted_count=$((accepted_count + 1))
  name="$(basename "$f" .fixture)"
  mkroot "a-$name"
  cp "$f" "$r/scripts/ci/$name.sh"
  run "$r"
  if [ "$got" -eq 0 ]; then pass "accepted: $name"; else fail "accepted: $name" "exit: got [$got] want [0]"$'\n'"output: $out"; fi
done
[ "$accepted_count" -ge 8 ] || fail "the accepted fixture set is incomplete" "found $accepted_count fixtures under $fx/accepted"
for n in here-string file-forms readers-to-eof or-is-not-a-pipe comments comment-ending-in-pipe process-substitution; do
  [ -f "$fx/accepted/$n.fixture" ] || fail "missing accepted fixture $n"
done

# ---- the file set: each tree, extension-less hooks, nested dirs, the fixture dir -------------------
for tree in ci hooks licenses; do
  mkroot "tree-$tree"
  cp "$fx/refused/grep-q.fixture" "$r/scripts/$tree/x.sh"
  run "$r"
  if [ "$got" -eq 1 ] && [[ "$out" == *"x.sh:4"* ]]; then pass "tree: scripts/$tree is checked"; else fail "tree: scripts/$tree is checked" "exit [$got] want [1]"$'\n'"output: $out"; fi
done

mkroot nested
mkdir -p "$r/scripts/ci/sub/deeper"
cp "$fx/refused/head.fixture" "$r/scripts/ci/sub/deeper/y.sh"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"y.sh:4"* ]]; then pass "tree: a nested file is checked"; else fail "tree: a nested file is checked" "exit [$got] want [1]"$'\n'"output: $out"; fi

mkroot hook-shebang
cp "$fx/refused/grep-q.fixture" "$r/scripts/hooks/commit-msg"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"commit-msg:4"* ]]; then pass "file set: an extension-less file with a bash shebang is checked"; else fail "file set: an extension-less file with a bash shebang is checked" "exit [$got] want [1]"$'\n'"output: $out"; fi

mkroot sh-shebang
{ echo '#!/bin/sh'; tail -n +2 "$fx/refused/grep-q.fixture"; } >"$r/scripts/hooks/pre-push"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"pre-push:4"* ]]; then pass "file set: an extension-less file with a sh shebang is checked"; else fail "file set: an extension-less file with a sh shebang is checked" "exit [$got] want [1]"$'\n'"output: $out"; fi

mkroot no-shebang
tail -n +2 "$fx/refused/grep-q.fixture" >"$r/scripts/hooks/notes"
tail -n +2 "$fx/refused/grep-q.fixture" >"$r/scripts/ci/data.txt"
run "$r"
if [ "$got" -eq 0 ]; then pass "file set: a file with neither .sh nor a shell shebang is not checked"; else fail "file set: a file with neither .sh nor a shell shebang is not checked" "exit [$got] want [0]"$'\n'"output: $out"; fi

mkroot fixture-dir
mkdir -p "$r/scripts/ci/fixtures/pipe-reader/refused"
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/fixtures/pipe-reader/refused/own.sh"
run "$r"
if [ "$got" -eq 0 ]; then pass "file set: the checker's own fixture dir is not checked"; else fail "file set: the checker's own fixture dir is not checked" "exit [$got] want [0]"$'\n'"output: $out"; fi

mkroot other-fixture-dir
mkdir -p "$r/scripts/ci/fixtures/other"
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/fixtures/other/own.sh"
run "$r"
if [ "$got" -eq 1 ]; then pass "file set: only pipe-reader's fixture dir is exempt, another fixture dir is checked"; else fail "file set: only pipe-reader's fixture dir is exempt" "exit [$got] want [1]"$'\n'"output: $out"; fi

# ---- every hit is named, not only the first --------------------------------------------------------
mkroot two-files
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/one.sh"
cp "$fx/refused/head.fixture" "$r/scripts/licenses/two.sh"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"one.sh:4"* ]] && [[ "$out" == *"two.sh:4"* ]]; then pass "hits: two files are both named"; else fail "hits: two files are both named" "exit [$got] want [1]"$'\n'"output: $out"; fi

mkroot two-lines
{ cat "$fx/refused/grep-q.fixture"; tail -n +2 "$fx/refused/head.fixture"; } >"$r/scripts/ci/two-lines.sh"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"two-lines.sh:4"* ]] && [[ "$out" == *"two-lines.sh:7"* ]]; then pass "hits: two lines of one file are both named"; else fail "hits: two lines of one file are both named" "exit [$got] want [1]"$'\n'"output: $out"; fi

mkroot clean
{ echo '#!/usr/bin/env bash'; echo 'set -uo pipefail'; echo 'true'; } >"$r/scripts/ci/clean.sh"
run "$r"
if [ "$got" -eq 0 ] && [ -z "$out" ]; then pass "clean: three clean trees exit 0 with no output"; else fail "clean: three clean trees exit 0 with no output" "exit [$got] want [0]"$'\n'"output: $out"; fi

# ---- a missing tree or root: exit 3, never a pass ---------------------------------------------------
for tree in ci hooks licenses; do
  mkroot "missing-$tree"
  rmdir "$r/scripts/$tree"
  run "$r"
  if [ "$got" -eq 3 ]; then pass "missing tree: scripts/$tree absent -> exit 3"; else fail "missing tree: scripts/$tree absent -> exit 3" "exit [$got] want [3]"$'\n'"output: $out"; fi
done
run "$tmp/no-such-root"
if [ "$got" -eq 3 ]; then pass "missing tree: an absent root -> exit 3"; else fail "missing tree: an absent root -> exit 3" "exit [$got] want [3]"$'\n'"output: $out"; fi

# A missing tree must not hide a hit in another tree behind a pass.
mkroot missing-with-hit
rmdir "$r/scripts/licenses"
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/x.sh"
run "$r"
if [ "$got" -eq 3 ]; then pass "missing tree: a hit elsewhere does not turn exit 3 into 0"; else fail "missing tree: a hit elsewhere does not turn exit 3 into 0" "exit [$got] want [3]"$'\n'"output: $out"; fi

# ---- failure-branch bite additions (T-234, second spawn) ----------------------------------------------
# A tool the checker needs fails: exit 3, never a pass (the awk and the find failure branches).
mkroot awk-fails
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/x.sh"
mkdir -p "$tmp/fakebin-awk"
printf '#!/bin/sh\nexit 2\n' >"$tmp/fakebin-awk/awk"
chmod +x "$tmp/fakebin-awk/awk"
out="$(PATH="$tmp/fakebin-awk:$PATH" bash "$script" "$r" 2>&1 </dev/null)"
got=$?
if [ "$got" -eq 3 ]; then pass "cannot run: awk failing (exit 2) -> exit 3, not a pass and not a hit"; else fail "cannot run: awk failing -> exit 3" "exit [$got] want [3]"$'\n'"output: $out"; fi

mkroot find-fails
cp "$fx/refused/grep-q.fixture" "$r/scripts/ci/x.sh"
mkdir -p "$tmp/fakebin-find"
printf '#!/bin/sh\nexit 1\n' >"$tmp/fakebin-find/find"
chmod +x "$tmp/fakebin-find/find"
out="$(PATH="$tmp/fakebin-find:$PATH" bash "$script" "$r" 2>&1 </dev/null)"
got=$?
if [ "$got" -eq 3 ]; then pass "cannot run: find failing -> exit 3, not a pass"; else fail "cannot run: find failing -> exit 3" "exit [$got] want [3]"$'\n'"output: $out"; fi

# A pipe or backslash on the last line of one file must not join the first line of the next file.
mkroot no-join-across-files
for n in one two; do
  printf '#!/usr/bin/env bash\ngrep -q x file\nfoo |\n' >"$r/scripts/ci/$n.sh"
done
run "$r"
if [ "$got" -eq 0 ]; then pass "joins: a trailing pipe at the end of a file does not join the next file"; else fail "joins: a trailing pipe at the end of a file does not join the next file" "exit [$got] want [0]"$'\n'"output: $out"; fi

# A file named .sh is checked even without a shebang (a sourced library).
mkroot sh-no-shebang
tail -n +2 "$fx/refused/grep-q.fixture" >"$r/scripts/ci/lib.sh"
run "$r"
if [ "$got" -eq 1 ] && [[ "$out" == *"lib.sh:3"* ]]; then pass "file set: a .sh file without a shebang is checked"; else fail "file set: a .sh file without a shebang is checked" "exit [$got] want [1]"$'\n'"output: $out"; fi

# One pipeline with two early readers is one hit, named once.
mkroot one-hit-once
cp "$fx/refused/two-readers-one-hit.fixture" "$r/scripts/ci/twice.sh"
run "$r"
n_named="$(grep -c 'twice.sh:4' <<<"$out")"
if [ "$got" -eq 1 ] && [ "$n_named" -eq 1 ]; then pass "hits: a pipeline with two early readers is named once"; else fail "hits: a pipeline with two early readers is named once" "exit [$got] want [1], named [$n_named] times"$'\n'"output: $out"; fi

# The gate runs the checker: check-pipe-reader is on the check: list of the Makefile (a test of the
# wiring; without it nothing refuses a Makefile that drops the check).
if grep -qE '^check:.* check-pipe-reader ' "$root/Makefile"; then pass "wiring: check-pipe-reader is a prerequisite of make check"; else fail "wiring: check-pipe-reader is a prerequisite of make check" "no check: line of $root/Makefile lists check-pipe-reader"; fi

# ---- the real repo: no site is left -----------------------------------------------------------------
run
if [ "$got" -eq 0 ]; then pass "real repo: scripts/ci, scripts/hooks and scripts/licenses hold no pipe into an early reader"; else fail "real repo: no pipe into an early reader (default root)" "exit [$got] want [0]"$'\n'"first lines:"$'\n'"$(sed -n '1,40p' <<<"$out")"; fi
run "$root"
if [ "$got" -eq 0 ]; then pass "real repo: the same with the root given as an argument"; else fail "real repo: the same with the root given as an argument" "exit [$got] want [0]"; fi

# The checker and its test pass the checker themselves.
mkroot self
cp "$script" "$r/scripts/ci/pipe-reader.sh"
cp "$root/scripts/ci/pipe-reader.test.sh" "$r/scripts/ci/pipe-reader.test.sh"
run "$r"
if [ "$got" -eq 0 ]; then pass "self: pipe-reader.sh and pipe-reader.test.sh pass the checker"; else fail "self: pipe-reader.sh and pipe-reader.test.sh pass the checker" "exit [$got] want [0]"$'\n'"output: $out"; fi

if [ "$failed" -gt 0 ]; then
  echo "pipe-reader.test: FAIL: $failed case(s) differ, $passed ok" >&2
  exit 1
fi
echo "pipe-reader.test: ok ($passed cases)"
