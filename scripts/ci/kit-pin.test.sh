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
#   T-287: scripts/ci/kit-pin.sh --rev <commit> applies the same rules to the three files at their default
#   paths in that git object (":" = the index) of the repository of the CURRENT DIRECTORY, whatever its
#   work tree holds and wherever the script lies. Exit 2: a file absent at the rev (the message names it),
#   an unknown rev (named) or one that is not a commit, no rev or more than one after --rev ("usage"), a
#   current directory outside any repository.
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
bad_case "table file missing: exit 2" 2 "cannot read" nope.txt -- \
  "$(inst 0.20.0)" "$tmp/nope.txt" "$(wf $B)"
bad_case "workflow file missing: exit 2" 2 "cannot read" nope.yml -- \
  "$(inst 0.20.0)" "$(tab "0.20.0 $B")" "$tmp/nope.yml"
bad_case "kit record missing: exit 2" 2 "cannot read" nope.json -- \
  "$tmp/nope.json" "$(tab "0.20.0 $B")" "$(wf $B)"
bad_case "a table that is not a regular file: exit 2, not read as an empty table" 2 "cannot read" /dev/null -- \
  "$(inst 0.20.0)" /dev/null "$(wf $B)"
bad_case "four arguments: exit 2" 2 usage -- a b c d

# ---- --rev: the three files read from a git object (T-287) -------------------------------------------
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@example.com
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@example.com
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX
rr="$tmp/revrepo"
g() { git -C "$rr" "$@"; }
# pin <version> <table lines> <KIT_SHA>: the three files in the work tree of $rr.
pin() {
  mkdir -p "$rr/.teamwright" "$rr/scripts/ci" "$rr/.github/workflows"
  inst "$1" >/dev/null
  cp "$tmp/rec.json" "$rr/.teamwright/installed.json"
  printf '%s\n' "$2" >"$rr/scripts/ci/kit-pins.txt"
  cp "$(wf "$3")" "$rr/.github/workflows/teamwright-agent.yml"
}
# commit_as <tag>: commits the work tree of $rr and tags it.
commit_as() {
  g add -A
  g commit -q -m "$1"
  g tag "$1"
}
git init -q -b main "$rr"
both="$(printf '0.20.0 %s\n0.21.0 %s' "$A" "$B")"
pin 0.20.0 "0.20.0 $A" $A
commit_as good
pin 0.21.0 "0.20.0 $A" $A
commit_as drift
pin 0.21.0 "$both" $A
commit_as stale-sha
pin 0.21.0 "$both" $B
g add -A
g rm -q -f .teamwright/installed.json
commit_as no-record
pin 0.21.0 "$both" $B
g add -A
g rm -q -f scripts/ci/kit-pins.txt
commit_as no-table
pin 0.21.0 "$both" $B
g add -A
g rm -q -f .github/workflows/teamwright-agent.yml
commit_as no-workflow
pin 0.21.0 "$both" $B
echo '{}' >"$rr/.teamwright/installed.json"
commit_as no-version
# The work tree and the index end consistent at 0.21.0, so a check of them gives another answer than a
# check of the revs above.
pin 0.21.0 "$both" $B
commit_as head

# The script stays where it is (this repository); the current directory is the fixture.
cd "$rr" || { echo "kit-pin.test: cannot run: no fixture repository" >&2; exit 3; }
ok_case "rev: a consistent commit passes, whatever the work tree holds" --rev good
ok_case "rev: HEAD" --rev HEAD
bad_case "rev: record bumped alone (the 193118e7 shape): no-entry" 1 0.21.0 -- --rev drift
bad_case "rev: KIT_SHA not the table's commit: drift" 1 0.21.0 "$A" "$B" -- --rev stale-sha
bad_case "rev: record absent at the rev: exit 2" 2 "cannot read" installed.json -- --rev no-record
bad_case "rev: table absent at the rev: exit 2" 2 "cannot read" kit-pins.txt -- --rev no-table
bad_case "rev: workflow absent at the rev: exit 2" 2 "cannot read" teamwright-agent.yml -- --rev no-workflow
bad_case "rev: record without a kit version: exit 2" 2 "@kit.version" -- --rev no-version
bad_case "rev: an unknown rev: exit 2" 2 nosuchrev -- --rev nosuchrev
bad_case "rev: a tree is not a commit: exit 2" 2 "cannot read the commit" -- --rev 'good^{tree}'
bad_case "rev: no rev after --rev: exit 2" 2 usage -- --rev
bad_case "rev: two revs: exit 2, the second is not ignored" 2 usage -- --rev good drift
# ':' is the index: not the work tree, not HEAD.
ok_case "rev: ':' with a consistent index" --rev :
pin 0.22.0 "$both" $B
ok_case "rev: ':' ignores an unstaged drift" --rev :
g add .teamwright/installed.json
pin 0.21.0 "$both" $B
bad_case "rev: ':' sees a staged drift over a consistent HEAD and work tree" 1 0.22.0 -- --rev :
g rm -q -f --cached .teamwright/installed.json
bad_case "rev: ':' with the record staged for deletion: exit 2" 2 "cannot read" installed.json -- --rev :
mkdir -p "$tmp/norepo"
cd "$tmp/norepo" || exit 3
bad_case "rev: outside any repository: exit 2, the script's own repository is not read" 2 kit-pin HEAD -- \
  --rev HEAD
cd "$root" || exit 3

# ---- The real tree ---------------------------------------------------------------------------------
# The decided lines: T-279 (0.20.0, 0.16.2), T-286 (0.21.0, decisions #424), T-296 (0.33.0, the untagged kit
# commit, decisions #449). The lines are history and stay; which version is current is read from the tree,
# so a kit update edits no literal here.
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
# Either side changed alone, on copies of the real files (T-296 Acceptance 3).
current="$(jq -r '.["@kit"].version' "$recreal" 2>/dev/null)"
awk -v v="$current" '$1 != v' "$pins" >"$tmp/real-nocur.txt"
bad_case "real files, the table without the installed version's line: no-entry" 1 "$current" -- \
  "$recreal" "$tmp/real-nocur.txt" "$wfreal"
sed -E "s/^([[:space:]]*KIT_SHA:[[:space:]]*)[0-9a-f]{40}/\1$A/" "$wfreal" >"$tmp/real-wfa.yml"
bad_case "real files, KIT_SHA rewritten to another commit: drift" 1 "$current" "$A" -- \
  "$recreal" "$pins" "$tmp/real-wfa.yml"

echo "kit-pin.test: $passed passed, $failed failed"
[ "$failed" = 0 ]
