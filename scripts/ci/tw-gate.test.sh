#!/usr/bin/env bash
# T-264 (decisions #363, #430; docs/tasks/T-264.md): host test of the gate-reuse rule of scripts/tw-gate.
#
# THE CONTRACT THE DEVELOPER IMPLEMENTS (scripts/tw-gate is kit-managed; this is a local edit):
#
#   Key. The gate key of a gate without a scope (every voicen name: core, ui, --top: no area
#   gate_command, so kind=top) is the git hash of the working tree's listing with the paths under the
#   literal prefix docs/tasks/ removed (a string prefix test: docs/tasksx/ and x/docs/tasks/ are kept).
#   A commit or an untracked file that touches only docs/tasks/ keeps the key.
#
#   Step 3 (record). A PASS record of ANY name in the checkout's gate log dir (core.json, ui.json,
#   _top.json), with the same root, the same command (the SHOWN line), the same key, exit 0, cacheable,
#   key_after = key, is reused. A FAIL is never reused. --fresh skips every reuse.
#
#   Step 3c (CI evidence, new, KIND=top and no generate_command only): the file
#   $ROOT/.teamwright-agent/ci-result.txt (written by the contour before the session; git-excluded).
#   Taken only when ALL hold: exactly one line "READER EXIT: 0"; exactly one line
#   "WIP: wip/<ID> @ <40 hex>"; exactly one line matching ^CI: (\S+) @ ([0-9a-f]{40})$ before the line
#   "READER STDERR:"; the CI sha equals the WIP sha; the commit exists in the repository; its
#   .github/workflows equal origin/main's (git diff --quiet origin/main <sha> -- .github/workflows);
#   the filtered key of <sha>^{tree} equals the current key. Then: the answer line starts with PASS and
#   names ci-read, the gate does not run, runs.jsonl gets a record with cached_from
#   "ci-read: <url> @ <sha>", and no <name>.json record is written. Anything else: one line saying why
#   (it names ci-read), then the full gate runs.
#
# Safety: a temporary git repository per case, with a bare temporary origin; scripts/tw-gate and what
# it sources are COPIED from this repository into it; the gate command is a fake that appends a line
# to a counter file. No network, no gh, no docker, no clock beyond tw-gate's own.
#
# Outside the contract: the wording of the answer lines (except PASS, "ci-read", "cached"), the log
# text, how the key is hashed, the order of the checks.
#
# Usage: scripts/ci/tw-gate.test.sh   (host bash, git, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
for t in git python3 sh; do
  command -v "$t" >/dev/null 2>&1 || { echo "tw-gate.test: cannot run: $t missing" >&2; exit 3; }
done
for f in scripts/tw-gate scripts/tw-run scripts/hooks/_config.py scripts/hooks/_job.sh; do
  [ -f "$root/$f" ] || { echo "tw-gate.test: cannot run: $f missing" >&2; exit 3; }
done
tmp="$(mktemp -d)" || { echo "tw-gate.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX TEAMWRIGHT_ROOT TEAMWRIGHT_CONFIG TEAMWRIGHT_LOG_DIR \
  TEAMWRIGHT_NO_GATE_RE TW_GH CLAUDECODE
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@example.com
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@example.com
export GIT_TERMINAL_PROMPT=0
export TW_POLL_SECONDS=0.1 TW_WAIT_SECONDS=120

failed=0
passed=0
fail() {
  echo "FAIL $1" >&2
  [ -z "${2:-}" ] || sed 's/^/       | /' <<<"$2" >&2
  failed=$((failed + 1))
}
pass() { echo "ok   $1"; passed=$((passed + 1)); }

P=""; D=""; OUT=""; RC=0; S=""; BASE=""; n=0
g() { git -C "$P" "$@"; }

# A fresh project: its own git repository, a bare origin with main pushed (origin/main exists), the
# real tw-gate and its helpers, and a config whose gate_command is the counting fake.
mkproj() {
  n=$((n + 1))
  D="$tmp/c$n"; P="$D/proj"
  mkdir -p "$P/scripts/hooks" "$P/.teamwright" "$P/.github/workflows" "$P/src" "$P/docs/tasks" "$D/origin.git"
  git init -q --bare "$D/origin.git"
  cp "$root/scripts/tw-gate" "$root/scripts/tw-run" "$P/scripts/"
  cp "$root/scripts/hooks/_config.py" "$root/scripts/hooks/_job.sh" "$P/scripts/hooks/"
  [ ! -f "$root/scripts/hooks/_ci.py" ] || cp "$root/scripts/hooks/_ci.py" "$P/scripts/hooks/"
  cat >"$D/fakegate.sh" <<FAKE
#!/bin/sh
echo run >> "$D/count"
exit "\$(cat "$D/status" 2>/dev/null || echo 0)"
FAKE
  echo 0 >"$D/status"
  cat >"$P/.teamwright/config.yml" <<CFG
version: 1
areas:
  - name: core
    source_dirs: [src]
    test_dirs: [src]
    test_command: "true"
  - name: ui
    source_dirs: [src]
    test_dirs: [src]
    test_command: "true"
  - name: gen
    source_dirs: [src]
    test_dirs: [src]
    generate_command: "true"
    test_command: "true"
gate_command: "sh $D/fakegate.sh"
CFG
  printf '.teamwright/logs/\n' >"$P/.gitignore"
  echo "name: ci" >"$P/.github/workflows/ci.yml"
  echo "base" >"$P/src/a.txt"
  echo "status: IN_PROGRESS" >"$P/docs/tasks/T-1.md"
  echo "plan" >"$P/docs/plan.md"
  git -C "$P" init -q -b main
  git -C "$P" add -A
  git -C "$P" commit -q -m "base"
  git -C "$P" remote add origin "$D/origin.git"
  git -C "$P" push -q origin main 2>/dev/null
  git -C "$P" fetch -q origin 2>/dev/null
  # the contour's checkout excludes its output directory through .git/info/exclude
  mkdir -p "$P/.git/info"
  echo ".teamwright-agent/" >>"$P/.git/info/exclude"
  BASE="$(g rev-parse HEAD)"
}

# The implement hop: a code commit (and optionally a workflow edit), then the status commit and an
# untracked review record, both under docs/tasks/ only. S = the implement commit.
implement() {
  echo "feature" >"$P/src/a.txt"
  [ "${1:-}" != workflows ] || echo "name: ci-edited" >"$P/.github/workflows/ci.yml"
  g add -A
  g commit -q -m "implement"
  S="$(g rev-parse HEAD)"
  echo "status: NEEDS_REVIEW" >"$P/docs/tasks/T-1.md"
  g add -A
  g commit -q -m "chore(task): T-1 IN_PROGRESS->NEEDS_REVIEW"
  mkdir -p "$P/docs/tasks/T-1.reviews"
  echo "review record" >"$P/docs/tasks/T-1.reviews/1.md"
}

url="https://example.com/runs/1"
# ci_result <line>...: the file the contour writes before the session
ci_result() {
  mkdir -p "$P/.teamwright-agent"
  printf '%s\n' "$@" >"$P/.teamwright-agent/ci-result.txt"
}
# the standard green answer for a sha
green() {
  ci_result "ci-read: the ci.yml run of wip/T-1, read by scripts/tw-wip-run before the session" \
    "TASK: task/T-1 @ none" "WIP: wip/T-1 @ ${1:-$S}" "READER EXIT: 0" "CI: $url @ ${2:-${1:-$S}}"
}

gate() {
  OUT="$(cd "$P" && bash scripts/tw-gate "$@" 2>&1)"; RC=$?
}
count() { if [ -f "$D/count" ]; then wc -l <"$D/count" | tr -d ' '; else echo 0; fi; }
last_field() {  # field of the last runs.jsonl record
  python3 -I -c '
import json, sys
lines = [l for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
print(json.loads(lines[-1]).get(sys.argv[2], "")) if lines else print("")
' "$P/.teamwright/logs/gate/runs.jsonl" "$1" 2>/dev/null
}

# expect_ran <name> <count before>: the fake gate ran exactly once since <before>
expect_ran() {
  local after; after="$(count)"
  if [ "$after" -eq $(($2 + 1)) ]; then pass "$1"
  else fail "$1: the gate should have run once (count $2 -> $after)" "$OUT"; fi
}
# expect_not_ran <name> <count before>: the fake gate did not run, and the answer is a PASS
expect_not_ran() {
  local after; after="$(count)"
  if [ "$after" -eq "$2" ] && [ "$RC" -eq 0 ] && [[ "$OUT" == *PASS* ]]; then pass "$1"
  else fail "$1: the gate should not have run and should answer PASS (count $2 -> $after, exit $RC)" "$OUT"; fi
}
# prime: a first PASS on the current tree under <name args>; the count is then 1
prime() {
  gate "$@"
  if [ "$(count)" -ne 1 ] || [ "$RC" -ne 0 ]; then fail "setup: the first gate run (tw-gate $*) should run once and pass" "$OUT"; fi
}

# ---- (1) a docs/tasks-only change keeps the PASS ------------------------------------------------
mkproj
prime core
echo "status: NEEDS_REVIEW" >"$P/docs/tasks/T-1.md"
g add -A; g commit -q -m "chore(task): T-1 status"
mkdir -p "$P/docs/tasks/T-1.reviews"; echo "review" >"$P/docs/tasks/T-1.reviews/1.md"
echo "x" >"$P/docs/tasks/T-1.reviews/1.gate.json"
b="$(count)"; gate core
expect_not_ran "1a: a docs/tasks commit plus untracked docs/tasks records after a PASS: cached" "$b"
if [[ "$OUT" == *cached* ]]; then pass "1b: the answer says cached"; else fail "1b: the answer should say cached" "$OUT"; fi

mkproj
prime core
echo "more" >>"$P/docs/tasks/T-1.md"
b="$(count)"; gate core
expect_not_ran "1c: an uncommitted edit of a tracked docs/tasks record after a PASS: cached" "$b"

# ---- (2) anything outside docs/tasks/ misses -----------------------------------------------------
mkproj; prime core
echo "changed" >"$P/src/a.txt"
b="$(count)"; gate core
expect_ran "2a: an uncommitted source change runs the gate" "$b"

mkproj; prime core
echo "new" >"$P/src/new.txt"
b="$(count)"; gate core
expect_ran "2b: an untracked file outside docs/tasks/ runs the gate" "$b"

mkproj; prime core
echo "changed" >"$P/src/a.txt"; g add -A; g commit -q -m "code"
b="$(count)"; gate core
expect_ran "2c: a code commit runs the gate" "$b"

mkproj; prime core
echo "plan2" >"$P/docs/plan.md"
b="$(count)"; gate core
expect_ran "2d: a docs change outside docs/tasks/ runs the gate" "$b"

mkproj; prime core
mkdir -p "$P/docs/tasksx"; echo "x" >"$P/docs/tasksx/f.md"
b="$(count)"; gate core
expect_ran "2e: docs/tasksx/ is not docs/tasks/ (the prefix ends with a slash)" "$b"

mkproj; prime core
mkdir -p "$P/x/docs/tasks"; echo "x" >"$P/x/docs/tasks/f.md"
b="$(count)"; gate core
expect_ran "2f: x/docs/tasks/ is not under the prefix docs/tasks/" "$b"

mkproj; prime core
echo "name: other" >"$P/.github/workflows/ci.yml"
b="$(count)"; gate core
expect_ran "2g: a workflow edit runs the gate" "$b"

# ---- (3) the ci-read file at a sha with the same filtered key ----------------------------------
mkproj
implement
green
b="$(count)"; gate core
expect_not_ran "3a: a green CI line at the implement sha, only docs/tasks differs: PASS without the gate" "$b"
if [[ "$OUT" == *ci-read* ]]; then pass "3b: the answer names ci-read"; else fail "3b: the answer should name ci-read" "$OUT"; fi
got="$(last_field cached_from)"
if [ "$got" = "ci-read: $url @ $S" ]; then pass "3c: runs.jsonl cached_from is 'ci-read: <url> @ <sha>'"
else fail "3c: runs.jsonl cached_from should be 'ci-read: $url @ $S', is '$got'"; fi
if [ ! -e "$P/.teamwright/logs/gate/core.json" ]; then pass "3d: no core.json record is written for a ci-read pass"
else fail "3d: a ci-read pass must not become the name's cached record"; fi

mkproj
implement
green
b="$(count)"; gate --top
expect_not_ran "3e: the same for --top" "$b"

# ---- (4) refused: the gate runs --------------------------------------------------------------
refuse() {  # <name> ; the scenario is already set up and the file written
  local b; b="$(count)"; gate core
  expect_ran "$1" "$b"
}
refuse_says() {  # <name> ; the gate runs (as before) and one line says why, naming ci-read
  local b; b="$(count)"; gate core
  expect_ran "$1" "$b"
  if [[ "$OUT" == *ci-read* ]] && [[ "$OUT" != PASS* ]]; then pass "$1: one line says why (names ci-read)"
  else fail "$1: a line naming ci-read should say why the gate runs" "$OUT"; fi
}
scen() { mkproj; implement "$@"; }
head3() { echo "TASK: task/T-1 @ none"; }

scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 1" "RED: ci.yml failed at $S" "FAILED JOB: gate"
refuse_says "4a: READER EXIT 1 with RED:"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 1" "CI: $url @ $S"
refuse "4a2: READER EXIT 1 even with a CI line"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 3" "PENDING: run $url is in_progress"
refuse "4b: PENDING:"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 4" "NO RUN: no ci.yml run for $S"
refuse "4c: NO RUN:"
scen; ci_result "no CI answer: ci-read failure"
refuse_says "4d: a 'no CI answer:' file"
scen
refuse_says "4e: no file at all"
scen; mkdir -p "$P/.teamwright-agent"; : >"$P/.teamwright-agent/ci-result.txt"
refuse "4e2: an empty file"
scen; old="$BASE"; ci_result "$(head3)" "WIP: wip/T-1 @ $old" "READER EXIT: 0" "CI: $url @ $S"
refuse_says "4f: the CI sha differs from the WIP sha"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "CI: $url @ ${S:0:10}"
refuse "4g: a short CI sha"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ ${S:0:10}" "READER EXIT: 0" "CI: $url @ ${S:0:10}"
refuse "4g2: a short sha in both lines"
absent="0123456789abcdef0123456789abcdef01234567"
scen; green "$absent"
refuse "4h: a sha absent from the repository"
if [[ "$OUT" == *"not in this repository"* ]]; then pass "4h2: the line says the commit is not in the repository"
else fail "4h2: the line should say the commit is not in this repository" "$OUT"; fi
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "CI: $url @ $S" "CI: https://example.com/runs/2 @ $S"
refuse "4i: two CI lines"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "READER STDERR:" "CI: $url @ $S"
refuse "4j: a CI line only inside READER STDERR:"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "WIP: wip/T-1 @ $S" "CI: $url @ $S"
refuse "4k: two WIP lines"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "READER EXIT: 0" "CI: $url @ $S"
refuse "4k2: two READER EXIT lines"
scen; ci_result "$(head3)" "WIP: wip/T-1 @ $S" "READER EXIT: 0" "CI: $url @ $S extra"
refuse "4k3: a CI line with trailing text"
scen workflows; green
refuse_says "4l: .github/workflows at the sha differ from origin/main"
scen; g update-ref -d refs/remotes/origin/main; green
refuse "4m: no origin/main to compare .github/workflows with"
scen; green
b="$(count)"; gate gen
expect_ran "4n: an area with generate_command never takes the ci-read file" "$b"

# ---- (5) the ci-result names the pre-rebase sha ----------------------------------------------
scen
g branch pre-rebase "$S"
g reset -q --hard "$BASE"
echo "other feature" >"$P/src/a.txt"; g add -A; g commit -q -m "implement, rebased"
echo "status: NEEDS_REVIEW" >"$P/docs/tasks/T-1.md"; g add -A; g commit -q -m "status"
green "$S"
refuse_says "5: a ci-result for the pre-rebase sha after a code-changing rebase"

# ---- (6) one record, every name ------------------------------------------------------------
mkproj; prime --top
b="$(count)"; gate core
expect_not_ran "6a: tw-gate core after tw-gate --top PASS on the same key: cached" "$b"
mkproj; prime core
b="$(count)"; gate --top
expect_not_ran "6b: tw-gate --top after tw-gate core PASS on the same key: cached" "$b"
mkproj; prime core
b="$(count)"; gate ui
expect_not_ran "6c: tw-gate ui after tw-gate core PASS on the same key: cached" "$b"
mkproj; prime core
b="$(count)"; gate gen
expect_ran "6d: another command (an area with generate_command) is not served by core's record" "$b"
mkproj; prime --top
echo "changed" >"$P/src/a.txt"
b="$(count)"; gate core
expect_ran "6e: another name's record on another key is not reused" "$b"

# ---- (7) a FAIL is never reused; --fresh skips every reuse ------------------------------------
mkproj
echo 1 >"$D/status"
gate core; rc1=$RC
b="$(count)"; gate core; rc2=$RC
if [ "$rc1" -ne 0 ] && [ "$rc2" -ne 0 ] && [ "$(count)" -eq 2 ] && [ "$b" -eq 1 ]; then pass "7a: a FAIL is run again"
else fail "7a: a FAIL must never be reused (exits $rc1/$rc2, count $b -> $(count))" "$OUT"; fi
b="$(count)"; gate ui
expect_ran "7b: a FAIL record of another name is not reused" "$b"
echo 0 >"$D/status"
b="$(count)"; gate core
expect_ran "7c: after a FAIL the next call runs and passes" "$b"

mkproj; prime core
b="$(count)"; gate core --fresh
expect_ran "7d: --fresh runs although the record is a PASS" "$b"
mkproj; prime core
b="$(count)"; gate --top --fresh
expect_ran "7e: --fresh runs although another name's record is a PASS" "$b"
mkproj; implement; green
b="$(count)"; gate core --fresh
expect_ran "7f: --fresh runs although the ci-read file is valid" "$b"
if [[ "$OUT" != *"PASS (ci-read"* ]]; then pass "7g: --fresh answers no ci-read PASS"; else fail "7g: --fresh must not answer from ci-read" "$OUT"; fi

echo
echo "tw-gate.test: $passed passed, $failed failed"
[ "$failed" -eq 0 ] || exit 1
exit 0
