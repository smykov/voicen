#!/usr/bin/env bash
# T-287 (rca, class kit-pin-drift, decisions #441; docs/tasks/T-287.md): host test of the kit-pin check on
# the commit and push path. scripts/ci/kit-pin.sh --rev is pinned in kit-pin.test.sh; this file pins its
# callers, the git hooks scripts/hooks/pre-push and scripts/hooks/pre-commit, and the delivery of the
# checker to the contour's push (scripts/ci/contour-push.yml).
#
# Contract:
#   pre-push: every pushed tip that is not a deletion (any ref: main, task/*, wip/*, any other) is checked
#     by $HERE/../ci/kit-pin.sh on the record, table and workflow of that tip, whatever the work tree
#     holds. Any non-zero exit of the checker, and a missing checker, refuses the whole push. The check
#     does not depend on python3, nor on a work tree (a push from inside .git or from a bare repository).
#   pre-commit: when .teamwright/installed.json, scripts/ci/kit-pins.txt or
#     .github/workflows/teamwright-agent.yml is staged (any status), the index is checked the same way;
#     otherwise the commit is not affected. If the staged paths cannot be listed, the commit is refused.
#   contour: the hooks taken by the `git archive` line of contour-push.yml, into a directory outside any
#     repository, hold the checker; it comes from the hooks commit, never from the pushed tip.
# A refusal counts only when the exit is non-zero, the ref (or HEAD) did not move and the output names the
# kit version (or, where the checker cannot read one, the checker or the file it cannot read).
#
# Everything runs in temporary repositories with a temporary bare remote; core.hooksPath is set in those
# only, and GIT_ALLOW_PROTOCOL=file refuses any network transport. Nothing here touches this repository.
#
# Usage: scripts/ci/kit-pin-push.test.sh   (host bash, git, jq, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
contour_push="$root/scripts/ci/contour-push.yml"
for t in git jq python3 tar timeout; do
  command -v "$t" >/dev/null 2>&1 || { echo "kit-pin-push.test: cannot run: $t missing" >&2; exit 3; }
done
for f in scripts/hooks/pre-push scripts/hooks/pre-commit scripts/hooks/_task.py \
  scripts/hooks/claude-md-budget.sh scripts/ci/kit-pin.sh scripts/ci/contour-push.yml; do
  [ -f "$root/$f" ] || { echo "kit-pin-push.test: cannot run: $f missing" >&2; exit 3; }
done
tmp="$(mktemp -d)" || { echo "kit-pin-push.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT CLAUDECODE
unset TEAMWRIGHT_ALLOW_PUSH TEAMWRIGHT_PAUSE_FILE TEAMWRIGHT_WIP_REFS_RE TEAMWRIGHT_PUSH_STATUSES
unset TEAMWRIGHT_DOC_PATHS_RE
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@example.com
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@example.com
export GIT_TERMINAL_PROMPT=0 PYTHONDONTWRITEBYTECODE=1
# pre-commit: the fixture's checker task (staging scripts/ci/kit-pins.txt is a guard change) and the
# built-in secret scanner.
export TEAMWRIGHT_TASK=T-900 TEAMWRIGHT_NO_GITLEAKS=1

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

# Fake values only: obviously synthetic 40-hex commits.
A=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
B=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
OLD=0.20.0
NEW=0.21.0
REC=.teamwright/installed.json
PINS=scripts/ci/kit-pins.txt
WF=.github/workflows/teamwright-agent.yml

g() { git -C "$repo" "$@"; }
refs() { git -C "$bare" for-each-ref --format='%(refname) %(objectname)' | LC_ALL=C sort; }
# The three files of the pin, in the work tree of $repo.
record() { printf '{"@kit":{"plugin":"teamwright@teamwright","version":"%s"}}\n' "$1" >"$repo/$REC"; }
table() { printf '%s\n' "$@" >"$repo/$PINS"; }
kitsha() { printf 'jobs:\n  agent:\n    env:\n      KIT_SHA: %s\n' "$1" >"$repo/$WF"; }

# fixture <case>: a repository with the real pre-push, pre-commit and kit-pin.sh, a consistent pin at
# $OLD -> $A, and a checker task record; main pushed to a bare remote, then core.hooksPath set. Sets
# $repo $bare $base.
fixture() {
  local d="$tmp/$1" f
  repo="$d/repo"
  bare="$d/origin.git"
  mkdir -p "$repo/scripts/hooks" "$repo/scripts/ci" "$repo/docs/tasks" "$repo/.teamwright" \
    "$repo/.github/workflows"
  git init -q --bare -b main "$bare"
  git init -q -b main "$repo"
  for f in pre-push pre-commit _task.py claude-md-budget.sh; do
    cp -p "$root/scripts/hooks/$f" "$repo/scripts/hooks/$f"
  done
  cp -p "$root/scripts/ci/kit-pin.sh" "$repo/scripts/ci/kit-pin.sh"
  record "$OLD"
  table "$OLD $A"
  kitsha "$A"
  printf '%s\n' '---' 'id: T-900' 'status: IN_PROGRESS' 'checker: true' 'analysis:' \
    '  decides_on: "literal: the fixture pin"' '---' >"$repo/docs/tasks/T-900.md"
  printf 'one\n' >"$repo/file"
  g add -A
  g commit -q --no-verify -m "chore: fixture"
  base="$(g rev-parse HEAD)"
  g remote add origin "$bare"
  g push -q --no-verify origin main
  g config core.hooksPath scripts/hooks
}

# drift_commit: the 193118e7 shape - only the record moves to $NEW, committed with no hook and no task
# id. Sets $tip.
drift_commit() {
  record "$NEW"
  g commit -q --no-verify -am "chore(process): teamwright kit update"
  tip="$(g rev-parse HEAD)"
}
# bump_commit: record, table line and KIT_SHA move together. Sets $tip.
bump_commit() {
  record "$NEW"
  table "$OLD $A" "$NEW $B"
  kitsha "$B"
  g commit -q --no-verify -am "chore(process): teamwright kit update with its pin"
  tip="$(g rev-parse HEAD)"
}

# push_run <args...>: git push origin <args> from $repo. Sets $out, $got.
push_run() {
  out="$(cd "$repo" && timeout 60 git push origin "$@" 2>&1 </dev/null)"
  got=$?
}
# lacks <needle...>: sets $miss to the needles absent from $out.
lacks() {
  local n
  miss=""
  for n in "$@"; do grep -qF -- "$n" <<<"$out" || miss="$miss [$n]"; done
}
# want_refused <case> <refs before> <needle...>
want_refused() {
  local c="$1" before="$2" now
  shift 2
  now="$(refs)"
  lacks "$@"
  if [ "$got" -eq 0 ]; then
    fail "$c: push accepted (want refused)" "$out"
  elif [ "$now" != "$before" ]; then
    fail "$c: a remote ref moved on refusal" "$(printf 'before:\n%s\nafter:\n%s' "$before" "$now")"
  elif [ -n "$miss" ]; then
    fail "$c: refused, but the output lacks$miss" "$out"
  else
    pass "$c"
  fi
}
# want_pushed <case> <ref> <sha>
want_pushed() {
  local now
  now="$(git -C "$bare" rev-parse --verify -q "$2")"
  if [ "$got" -eq 0 ] && [ "$now" = "$3" ]; then
    pass "$1"
  else
    fail "$1: exit $got, remote $2 is '${now:-absent}' (want $3)" "$out"
  fi
}

# ==== pre-push ======================================================================================
# 1. The 193118e7 shape to main.
fixture p1
drift_commit
before="$(refs)"
push_run main
want_refused p1-drifted-record-to-main-refused "$before" "$NEW"

# 2. wip/* and task/*, and no other ref filter either.
for c in "p2-wip:refs/heads/wip/T-900" "p2-task:refs/heads/task/T-900" "p2-other-ref:refs/heads/side" \
  "p2-tag:refs/tags/fixture"; do
  fixture "${c%%:*}"
  drift_commit
  before="$(refs)"
  push_run "$tip:${c#*:}"
  want_refused "${c%%:*}-drifted-tip-refused" "$before" "$NEW"
done
fixture p2-task-contour-re
drift_commit
before="$(refs)"
TEAMWRIGHT_WIP_REFS_RE='^refs/heads/(wip|task)/' push_run "$tip:refs/heads/task/T-900"
want_refused p2-task-under-the-contour-wip-pattern-refused "$before" "$NEW"

# Every tip of a push, whichever position the drifted one has.
fixture p2-second-ref
drift_commit
before="$(refs)"
push_run "$base:refs/heads/wip/T-901" "$tip:refs/heads/wip/T-902"
want_refused p2-drifted-second-ref-refused "$before" "$NEW"
fixture p2-first-ref
drift_commit
before="$(refs)"
push_run "$tip:refs/heads/wip/T-901" "$base:refs/heads/wip/T-902"
want_refused p2-drifted-first-ref-refused "$before" "$NEW"

# The pushed tip is checked, not the work tree or HEAD.
fixture p2-not-checked-out
g switch -q -c kit-update
drift_commit
g switch -q main
before="$(refs)"
push_run kit-update:main
want_refused p2-drifted-tip-behind-a-consistent-work-tree-refused "$before" "$NEW"
fixture p3-tree-drifted
bump_commit
record 9.9.9
push_run main
want_pushed p3-consistent-tip-behind-a-drifted-work-tree-accepted refs/heads/main "$tip"

# The other side of the invariant: KIT_SHA alone differs from the table line.
fixture p2-kitsha
kitsha "$B"
g commit -q --no-verify -am "chore: move the pin alone"
before="$(refs)"
push_run main
want_refused p2-kit-sha-differs-from-the-table-refused "$before" "$OLD"

# 3. A consistent bump; and a tip that repairs an earlier drifted commit (the tip is what counts).
fixture p3
bump_commit
push_run main
want_pushed p3-consistent-bump-accepted refs/heads/main "$tip"
fixture p3-repaired
drift_commit
table "$OLD $A" "$NEW $B"
kitsha "$B"
g commit -q --no-verify -am "chore: the pin follows"
push_run main
want_pushed p3-drift-repaired-in-the-tip-accepted refs/heads/main "$(g rev-parse HEAD)"

# 4. A deletion has no tip to check, even from a drifted work tree.
fixture p4
g push -q --no-verify origin "$base:refs/heads/wip/T-900"
record 9.9.9
push_run :refs/heads/wip/T-900
if [ "$got" -eq 0 ] && ! git -C "$bare" rev-parse --verify -q refs/heads/wip/T-900 >/dev/null; then
  pass p4-deletion-accepted
else
  fail "p4-deletion-accepted: exit $got" "$out"
fi

# The check does not sit behind the hook's python3 requirement.
nopy="$tmp/nopy-bin"
mkdir -p "$nopy"
for t in git bash sh env jq awk grep sed dirname basename cat mktemp rm rmdir mkdir tr cut sort uniq head \
  tail wc tar cmp diff cp mv ln readlink chmod timeout; do
  p="$(type -P "$t")" && ln -s "$p" "$nopy/$t"
done
if (PATH="$nopy"; command -v python3 >/dev/null 2>&1); then
  fail "p-nopython: fixture: python3 still on the reduced PATH"
fi
fixture p-nopython
drift_commit
before="$(refs)"
PATH="$nopy" push_run main
want_refused p-drifted-tip-without-python3-refused "$before" "$NEW"

# ---- Fail closed -----------------------------------------------------------------------------------
fixture f-no-checker
bump_commit
rm "$repo/scripts/ci/kit-pin.sh"
before="$(refs)"
push_run main
want_refused f-checker-missing-refused "$before" "kit-pin"

# Tips where kit-pin.sh exits 2.
fixture f-no-table
g rm -q "$PINS"
g commit -q --no-verify -m "chore: the table is gone"
before="$(refs)"
push_run main
want_refused f-tip-without-the-table-refused "$before" "kit-pins.txt"
fixture f-no-record
g rm -q "$REC"
g commit -q --no-verify -m "chore: the record is gone"
before="$(refs)"
push_run main
want_refused f-tip-without-the-record-refused "$before" "installed.json"
fixture f-no-workflow
g rm -q "$WF"
g commit -q --no-verify -m "chore: the workflow is gone"
before="$(refs)"
push_run main
want_refused f-tip-without-the-workflow-refused "$before" "teamwright-agent.yml"
fixture f-no-version
printf '{"@kit":{}}\n' >"$repo/$REC"
g commit -q --no-verify -am "chore: a record without a version"
before="$(refs)"
push_run main
want_refused f-record-without-a-kit-version-refused "$before" "@kit.version"

# DRAIN still gets git's ref list after the pin check has read it: a consistent tip that carries code of
# a task not approved for delivery stays refused.
fixture d-drain
printf 'two\n' >"$repo/file"
g commit -q --no-verify -am "T-900 code"
before="$(refs)"
push_run main
want_refused d-drain-still-refuses-a-consistent-tip "$before" "DRAIN rule" "T-900=IN_PROGRESS"

# The pause switch still refuses with a work tree, also a consistent tip (the file is the fixture's own).
fixture s-paused
bump_commit
: >"$repo/TEAMWRIGHT_PAUSE"
before="$(refs)"
push_run main
want_refused s-paused-push-refused "$before" "team is paused"

# ---- No work tree: a push from inside .git, or from a bare clone whose core.hooksPath names the hook ----
# (decisions #487; core.hooksPath is set in the temporary repositories only)
# no_tree <case> <gitdir|bare>: after fixture and its commits, sets $from to a git directory that holds
# $repo's commits and is no work tree, the hook on by its absolute path.
no_tree() {
  if [ "$2" = bare ]; then
    from="$tmp/$1/source.git"
    git clone -q --bare "$repo" "$from"
  else
    from="$repo/.git"
  fi
  git -C "$from" config core.hooksPath "$repo/scripts/hooks"
  if (cd "$from" && git rev-parse --show-toplevel) >/dev/null 2>&1; then
    fail "$1: fixture: $from has a work tree"
  fi
}
# no_tree_run <args...>: git push "$bare" <args> from $from. Sets $out, $got.
no_tree_run() {
  out="$(cd "$from" && timeout 60 git push "$bare" "$@" 2>&1 </dev/null)"
  got=$?
}
for c in gitdir bare; do
  fixture "n-$c-drift"
  drift_commit
  no_tree "n-$c-drift" "$c"
  before="$(refs)"
  no_tree_run main
  want_refused "n-$c-drifted-tip-refused" "$before" "kit pin" "$NEW"
  fixture "n-$c-ok"
  bump_commit
  no_tree "n-$c-ok" "$c"
  no_tree_run main
  want_pushed "n-$c-consistent-tip-accepted" refs/heads/main "$tip"
done
# Every tip there too, and a deletion still has none.
fixture n-second
drift_commit
no_tree n-second bare
before="$(refs)"
no_tree_run "$base:refs/heads/wip/T-901" "$tip:refs/heads/wip/T-902"
want_refused n-bare-drifted-second-ref-refused "$before" "kit pin" "$NEW"
fixture n-delete
g push -q --no-verify origin "$base:refs/heads/wip/T-900"
drift_commit
no_tree n-delete bare
no_tree_run :refs/heads/wip/T-900
if [ "$got" -eq 0 ] && ! git -C "$bare" rev-parse --verify -q refs/heads/wip/T-900 >/dev/null; then
  pass n-bare-deletion-accepted
else
  fail "n-bare-deletion-accepted: exit $got" "$out"
fi
# Characterization: DRAIN is skipped without a work tree (the same tip is refused in d-drain above).
fixture n-drain
printf 'two\n' >"$repo/file"
g commit -q --no-verify -am "T-900 code"
no_tree n-drain bare
no_tree_run main
want_pushed n-bare-drain-still-skipped refs/heads/main "$(g rev-parse HEAD)"
# Characterization of existing behaviour, not a requirement: without a work tree the pause file is not
# looked at, even one named by TEAMWRIGHT_PAUSE_FILE.
fixture n-pause
bump_commit
no_tree n-pause bare
: >"$tmp/n-pause/pause-file"
TEAMWRIGHT_PAUSE_FILE="$tmp/n-pause/pause-file" no_tree_run main
want_pushed n-bare-pause-file-still-skipped refs/heads/main "$tip"

# ==== pre-commit ====================================================================================
# commit_run <args...>: git commit <args>, the hook on. Sets $out, $got, $head_before.
commit_run() {
  head_before="$(g rev-parse HEAD)"
  out="$(cd "$repo" && timeout 60 git commit -q -m "chore: fixture change" "$@" 2>&1 </dev/null)"
  got=$?
}
want_commit_refused() {
  local c="$1"
  shift
  lacks "$@"
  if [ "$got" -eq 0 ] || [ "$(g rev-parse HEAD)" != "$head_before" ]; then
    fail "$c: commit created (want refused)" "$out"
  elif [ -n "$miss" ]; then
    fail "$c: refused, but the output lacks$miss" "$out"
  else
    pass "$c"
  fi
}
want_committed() {
  if [ "$got" -eq 0 ] && [ "$(g rev-parse HEAD)" != "$head_before" ]; then
    pass "$1"
  else
    fail "$1: exit $got (want the commit)" "$out"
  fi
}

# 5. Each of the three files staged alone in a drifting way.
fixture c-record
record "$NEW"
g add "$REC"
commit_run
want_commit_refused c5-record-bump-alone-refused "$NEW"
fixture c-table
table "0.16.2 $A"
g add "$PINS"
commit_run
want_commit_refused c5-table-without-the-installed-line-refused "$OLD"
fixture c-workflow
kitsha "$B"
g add "$WF"
commit_run
want_commit_refused c5-kit-sha-moved-alone-refused "$OLD"
fixture c-all
record "$NEW"
table "$OLD $A" "$NEW $B"
kitsha "$B"
g add "$REC" "$PINS" "$WF"
commit_run
want_committed c5-consistent-bump-committed

# The index is checked, not the work tree.
fixture c-index-bad
record "$NEW"
g add "$REC"
record "$OLD"
commit_run
want_commit_refused c5-drifted-index-behind-a-consistent-work-tree-refused "$NEW"
fixture c-index-good
record "$NEW"
table "$OLD $A" "$NEW $B"
kitsha "$B"
g add "$REC" "$PINS" "$WF"
record 9.9.9
commit_run
want_committed c5-consistent-index-behind-a-drifted-work-tree-committed

# `git commit -- <path>` commits a temporary index (HEAD plus that path): that one is judged, not the
# ordinary index, where the three agree.
fixture c-partial
record "$NEW"
table "$OLD $A" "$NEW $B"
kitsha "$B"
g add "$REC" "$PINS" "$WF"
commit_run -- "$REC"
want_commit_refused c5-partial-commit-of-the-record-alone-refused "$NEW"

# A removed or renamed record is a staged record too.
fixture c-deleted
g rm -q "$REC"
commit_run
want_commit_refused c5-record-deletion-refused "installed.json"
fixture c-renamed
g mv "$REC" .teamwright/installed.old.json
commit_run
want_commit_refused c5-record-renamed-away-refused "installed.json"

# None of the three staged: not affected, even over a drifted HEAD.
fixture c-unrelated
drift_commit
printf 'two\n' >"$repo/file"
g add file
commit_run
want_committed c5-unrelated-commit-not-affected

fixture c-no-checker
record "$NEW"
table "$OLD $A" "$NEW $B"
kitsha "$B"
g add "$REC" "$PINS" "$WF"
rm "$repo/scripts/ci/kit-pin.sh"
commit_run
want_commit_refused f-commit-with-the-checker-missing-refused "kit-pin"

# The staged paths cannot be listed: refused, never read as "none of the three is staged". A git function
# (BASH_ENV; a PATH shim loses to the exec path git puts first for hooks) fails kit_pin's first `git diff`
# only, before any output or after the whole list.
# failing_listing <case> <none|full>: sets $shim and $fired.
failing_listing() {
  shim="$tmp/$1/shim.bash"
  fired="$tmp/$1/fired"
  cat >"$shim" <<SHIM
git() {
  case " \${FUNCNAME[*]} " in
    *" kit_pin "*)
      if [ "\${1:-}" = diff ] && [ ! -e "$fired" ]; then
        : >"$fired"
        [ "$2" = none ] || command git "\$@"
        return 128
      fi
      ;;
  esac
  command git "\$@"
}
SHIM
}
want_listing_refused() {
  if [ -e "$fired" ]; then
    want_commit_refused "$1" "kit pin"
  else
    fail "$1: fixture: no git diff of kit_pin was made to fail" "$out"
  fi
}
fixture f-listing-drift
record "$NEW"
g add "$REC"
failing_listing f-listing-drift none
BASH_ENV="$shim" commit_run
want_listing_refused f-commit-of-a-drift-with-the-listing-failing-refused
# A listing that fails after its output is a failure too, also with nothing drifted.
fixture f-listing-unrelated
printf 'two\n' >"$repo/file"
g add file
failing_listing f-listing-unrelated full
BASH_ENV="$shim" commit_run
want_listing_refused f-commit-with-the-listing-failing-after-its-output-refused

# ==== 7. The contour shape ==========================================================================
# As scripts/ci/contour-push.yml does it: a fresh repository with an empty template and no files in its
# work tree, the hooks taken by that file's own `git archive` line into a directory outside any
# repository, and the stage's commits pushed from there.
archive_line="$(grep -E '^[[:space:]]*git archive ' "$contour_push")"
if [ "$(grep -c . <<<"$archive_line")" -ne 1 ]; then
  fail "k7: fixture: contour-push.yml does not hold exactly one git archive line" "$archive_line"
fi
# contour <case>: after fixture and the stage commits (HEAD of $repo): sets $pub $hk, hooks from $base.
contour() {
  pub="$tmp/$1/push"
  hk="$tmp/$1/hooks"
  mkdir -p "$hk"
  git init -q --template= "$pub"
  git -C "$pub" fetch -q "$bare" "$base"
  git -C "$pub" fetch -q "$repo" "+HEAD:refs/heads/stage"
  out="$(cd "$pub" && HOOKS_FROM="$base" hooks="$hk" bash -c "set -euo pipefail; $archive_line" 2>&1)" ||
    fail "k7: fixture: the archive line of contour-push.yml failed" "$out"
  [ -x "$hk/scripts/hooks/pre-push" ] || fail "k7: fixture: no executable pre-push in the archive" "$out"
  git -C "$pub" config core.hooksPath "$hk/scripts/hooks"
}
contour_run() {
  out="$(cd "$pub" && TEAMWRIGHT_WIP_REFS_RE='^refs/heads/(wip|task)/' \
    timeout 60 git push "$bare" stage:refs/heads/task/T-900 2>&1 </dev/null)"
  got=$?
}

fixture k7-ok
bump_commit
contour k7-ok
if [ -f "$hk/scripts/ci/kit-pin.sh" ]; then
  pass k7-archive-line-delivers-the-checker
else
  fail k7-archive-line-delivers-the-checker "scripts/ci/kit-pin.sh is not in what contour-push.yml archives"
fi
contour_run
want_pushed k7-contour-consistent-tip-accepted refs/heads/task/T-900 "$tip"

fixture k7-drift
drift_commit
contour k7-drift
before="$(refs)"
contour_run
want_refused k7-contour-drifted-tip-refused "$before" "$NEW"

# The checker comes from the hooks commit: a stage commit cannot replace the check of its own push.
fixture k7-own-checker
printf '#!/usr/bin/env bash\nexit 0\n' >"$repo/scripts/ci/kit-pin.sh"
g add scripts/ci/kit-pin.sh
drift_commit
contour k7-own-checker
before="$(refs)"
contour_run
want_refused k7-contour-tip-with-its-own-passing-checker-refused "$before" "$NEW"

echo "kit-pin-push.test: $passed passed, $failed failed"
[ "$failed" = 0 ]
