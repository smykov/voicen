#!/usr/bin/env bash
# T-279 (docs/tasks/T-279.md): host test of scripts/ci/kit-pin.sh, the offline tripwire that ties the kit
# version of the project's installed-kit record to KIT_SHA in .github/workflows/teamwright-agent.yml through
# the owned table scripts/ci/kit-pins.txt.
#
# THE CONTRACT (every line below is pinned by a case):
#
#   Usage: scripts/ci/kit-pin.sh [<kit-record.json> [<kit-pins.txt> [<workflow.yml>]]]
#   Each path defaults to the real repo file (relative to the script's own repo root): the .teamwright
#   installed.json, scripts/ci/kit-pins.txt, .github/workflows/teamwright-agent.yml. Offline: jq and sed/awk only.
#   - version = the record's .["@kit"].version.
#   - The table has lines "<version> <commit>" (blank lines and lines starting with # are ignored; the
#     version is compared as a whole word). Exactly one line for the version: none or more than one fails.
#   - The workflow has exactly one line matching ^[[:space:]]*KIT_SHA:[[:space:]]*<value> (a comment line
#     does not count); none or more than one fails; the value must equal the table's commit for the version.
#   - Exit 0 and one "ok" line on stdout when all hold. Exit 1 on any mismatch, with a message on stderr
#     (nothing on stdout): a drift names the installed version, the table's commit and the workflow's
#     KIT_SHA; a missing table entry names the version; duplicates name the version or KIT_SHA.
#   - Exit 2: a named file is unreadable, the record has no version, or more than three arguments.
#
#   Real tree: the script with no arguments passes, and the table has the lines the task decided on.
#
# Usage: scripts/ci/kit-pin.test.sh   (host bash, jq)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/kit-pin.sh"
command -v jq >/dev/null 2>&1 || { echo "kit-pin.test: cannot run: jq missing" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "kit-pin.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

# Fake values only: obviously synthetic 40-hex commits.
A=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
B=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
C=cccccccccccccccccccccccccccccccccccccccc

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

# run <args...>: sets $out, $err, $got.
run() {
  if [ ! -f "$script" ]; then
    out="" err="no script $script" got=127
    return
  fi
  bash "$script" "$@" >"$tmp/out" 2>"$tmp/err"
  got=$?
  out="$(cat "$tmp/out")" err="$(cat "$tmp/err")"
}
# inst <version>: kit record fixture path. tab <lines...>: table. wf <KIT_SHA values...>: workflow.
inst() {
  printf '{"@kit":{"plugin":"teamwright@teamwright","version":"%s"}}\n' "$1" >"$tmp/rec.json"
  echo "$tmp/rec.json"
}
tab() {
  printf '%s\n' "$@" >"$tmp/kit-pins.txt"
  echo "$tmp/kit-pins.txt"
}
wf() {
  {
    echo "jobs:"
    echo "  agent:"
    echo "    env:"
    echo "      # The kit at the version the record names."
    local v
    for v in "$@"; do echo "      KIT_SHA: $v"; done
    echo "      OUT: .teamwright-agent"
  } >"$tmp/wf.yml"
  echo "$tmp/wf.yml"
}
# ok_case <label> <args...>: exit 0, "ok" on stdout.
ok_case() {
  local label="$1"
  shift
  run "$@"
  if [ "$got" = 0 ] && grep -q '^ok' <<<"$out"; then
    pass "$label"
  else
    fail "$label" "want exit 0 and ok; got exit $got stdout '$out' stderr '$err'"
  fi
}
# bad_case <label> <exit> <needle>... -- <args...>: exit code, empty stdout, stderr holds every needle.
bad_case() {
  local label="$1" ex="$2"
  shift 2
  local needles=()
  while [ "$1" != "--" ]; do
    needles+=("$1")
    shift
  done
  shift
  run "$@"
  local n miss=""
  for n in "${needles[@]}"; do grep -qF -- "$n" <<<"$err" || miss="$miss [$n]"; done
  if [ "$got" = "$ex" ] && [ -z "$out" ] && [ -z "$miss" ]; then
    pass "$label"
  else
    fail "$label" "want exit $ex, empty stdout, stderr with ${needles[*]:-anything}; got exit $got stdout '$out' stderr '$err' missing:$miss"
  fi
}

# ---- Fixtures --------------------------------------------------------------------------------------
ok_case "ok: installed 0.20.0, table maps it to B, KIT_SHA is B" \
  "$(inst 0.20.0)" "$(tab "0.16.2 $A" "0.20.0 $B")" "$(wf $B)"
ok_case "ok: the table's comments and blank lines are ignored" \
  "$(inst 0.20.0)" "$(tab "# kit tags" "" "0.16.2 $A" "0.20.0 $B")" "$(wf $B)"
ok_case "ok: a longer version sharing the prefix is not a second line (0.20.0 vs 0.20.0.1)" \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B" "0.20.0.1 $A")" "$(wf $B)"
bad_case "drift: installed 0.20.0, KIT_SHA is the 0.16.2 commit" 1 0.20.0 "$B" "$A" -- \
  "$(inst 0.20.0)" "$(tab "0.16.2 $A" "0.20.0 $B")" "$(wf $A)"
bad_case "drift: the matching line is not the first (installed 0.16.2, KIT_SHA is the 0.20.0 commit)" 1 0.16.2 "$A" "$B" -- \
  "$(inst 0.16.2)" "$(tab "0.20.0 $B" "0.16.2 $A")" "$(wf $B)"
bad_case "no-entry: installed 0.21.0 is absent from the table" 1 0.21.0 -- \
  "$(inst 0.21.0)" "$(tab "0.16.2 $A" "0.20.0 $B")" "$(wf $B)"
bad_case "no-entry: an empty table" 1 0.20.0 -- "$(inst 0.20.0)" "$(tab "")" "$(wf $B)"
bad_case "no-entry: only a prefix-alike version in the table (0.20.0.1 for 0.20.0)" 1 0.20.0 -- \
  "$(inst 0.20.0)" "$(tab "0.20.0.1 $A")" "$(wf $A)"
bad_case "duplicate table line for the version, same commit" 1 0.20.0 -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B" "0.20.0 $B")" "$(wf $B)"
bad_case "duplicate table line for the version, different commits" 1 0.20.0 -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B" "0.20.0 $C")" "$(wf $B)"
bad_case "two KIT_SHA lines (both the right value)" 1 KIT_SHA -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$(wf $B $B)"
bad_case "two KIT_SHA lines (first wrong, second right)" 1 KIT_SHA -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$(wf $A $B)"
bad_case "KIT_SHA absent" 1 KIT_SHA -- "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$(wf)"
printf 'jobs:\n  # KIT_SHA: %s\n' "$B" >"$tmp/c.yml"
bad_case "a KIT_SHA only in a comment does not count" 1 KIT_SHA -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$tmp/c.yml"
echo '{}' >"$tmp/empty.json"
bad_case "record without a kit version: exit 2" 2 -- "$tmp/empty.json" "$(tab "0.20.0 $B")" "$(wf $B)"
bad_case "table file missing: exit 2" 2 -- "$(inst 0.20.0)" "$tmp/nope.txt" "$(wf $B)"
bad_case "workflow file missing: exit 2" 2 -- "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$tmp/nope.yml"
bad_case "kit record missing: exit 2" 2 -- "$tmp/nope.json" "$(tab "0.20.0 $B")" "$(wf $B)"
bad_case "four arguments: exit 2" 2 -- a b c d

# ---- The real tree ---------------------------------------------------------------------------------
# The decided lines: T-279 (0.20.0, 0.16.2), T-286 (0.21.0, decisions #424), T-296 (0.33.0, the untagged kit
# commit, decisions #449); a kit update moves these with the table.
K33=a4326837b79138c04ea5ed84fa1fafdda2976883
K21=21d0a98b9dd9194a3700a26f8d1c5446658ae7ae
ok_case "real tree: the kit record, kit-pins.txt and teamwright-agent.yml agree"
pins="$root/scripts/ci/kit-pins.txt"
wfreal="$root/.github/workflows/teamwright-agent.yml"
recreal="$root/.teamwright/installed.json"
if [ -f "$pins" ] && [ "$(grep -c -E "^0\.33\.0 $K33\$" "$pins")" = 1 ] &&
  [ "$(grep -c -E "^0\.21\.0 $K21\$" "$pins")" = 1 ] &&
  [ "$(grep -c -E '^0\.20\.0 a3083f109932628e04bcf508baf8085505025984$' "$pins")" = 1 ] &&
  [ "$(grep -c -E '^0\.16\.2 bc8133f129b061868e605e6d00cf7e7b96dd2fdb$' "$pins")" = 1 ]; then
  pass "real table holds the 0.33.0, 0.21.0, 0.20.0 and 0.16.2 lines"
else
  fail "real table holds the 0.33.0, 0.21.0, 0.20.0 and 0.16.2 lines" "scripts/ci/kit-pins.txt missing or without the decided lines"
fi
if [ "$(grep -c -E "^[[:space:]]*KIT_SHA:[[:space:]]*$K33[[:space:]]*\$" "$wfreal")" = 1 ]; then
  pass "real workflow pins KIT_SHA to the 0.33.0 commit"
else
  fail "real workflow pins KIT_SHA to the 0.33.0 commit" "teamwright-agent.yml KIT_SHA is not a4326837..."
fi
if [ "$(jq -r '.["@kit"].version' "$recreal" 2>/dev/null)" = 0.33.0 ]; then
  pass "real kit record names kit 0.33.0"
else
  fail "real kit record names kit 0.33.0" "the installed-kit record's @kit.version is not 0.33.0"
fi
# Either side changed alone, on copies of the real files (T-296 Acceptance 3).
grep -v -E '^0\.33\.0 ' "$pins" >"$tmp/real-no33.txt"
bad_case "real files, the table without its 0.33.0 line: no-entry" 1 0.33.0 -- \
  "$recreal" "$tmp/real-no33.txt" "$wfreal"
sed -E "s/^([[:space:]]*KIT_SHA:[[:space:]]*)[0-9a-f]{40}/\1$K21/" "$wfreal" >"$tmp/real-wf21.yml"
bad_case "real files, KIT_SHA rewritten to the 0.21.0 commit: drift" 1 0.33.0 "$K33" "$K21" -- \
  "$recreal" "$pins" "$tmp/real-wf21.yml"

echo "kit-pin.test: $passed passed, $failed failed"
[ "$failed" = 0 ]
