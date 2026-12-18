#!/usr/bin/env bash
# T-231 (docs/tasks/T-231.md): host test of the contour's label start. Labelling an Issue `teamwright` reaches
# the dispatcher as a workflow_dispatch hop 0 through a relay job; the title parser is scripts/ci/contour-label.sh.
#
# THE CONTRACT of scripts/ci/contour-label.sh <TITLE> (exactly one argument):
#   The raw bytes of the Issue title (LC_ALL=C) are matched against ^(T-[0-9]{3,}): ; group 1 is the only value
#   printed and the only part of the title that reaches any command.
#     match     stdout "start <T-NNN>", exit 0
#     no match  stdout "bad <why>" (one line, no title bytes), exit 1
#   Exit 2: not exactly one argument; nothing on stdout.
#
# Pins on the real tree (.github/workflows/teamwright-next.yml and its owned head):
#   - the head holds the trigger `issues:` / `types: [labeled]` and the group
#     teamwright-next-${{ inputs.task_id || format('issue-{0}-{1}', github.event.issue.number, github.event.label.name) }}
#     (T-243: a label run's group carries the label, so another label's run never cancels a pending teamwright run);
#   - the job `start` (the relay) runs only for the label `teamwright` on an open Issue set by the owner (one if: line),
#     takes the title only through an env: value line, calls the parser, dispatches hop 0 on $MAIN with task_id and
#     issue, comments on the Issue for a bad title and ends exit 0;
#   - github.event.issue.title occurs only on env: value lines;
#   - T-243: no '${{' inside any run: block (block scalar or one-line form, with its deeper-indented continuation
#     lines) or step with: mapping of the file; the scan is fail-closed (a file it cannot read, or with no run:
#     block, fails);
#   - T-243: the record of task/<ID> is read from main only when git ls-remote --exit-code says 2 (no branch);
#     exit 0 needs a successful fetch, any other code ends the job red before git show — in the Next stage step
#     and in teamwright-agent.yml's steps 'The task fits this stage' and 'Task branch, git hooks, the kit';
#   - the job `next` runs only on workflow_dispatch;
#   - hop 0 with the verdict `own` ends exit 0 ("already running"), no 3-minute wait and no red;
#   - the CODE_COMPLETE|VERIFIED|DONE branch asks git (existence of task/<ID>, rev-list --count origin/$MAIN..)
#     before gh workflow run ci.yml and gh pr create, and ends exit 0 with a "verify locally" message.
#
# Usage: scripts/ci/contour-label.test.sh   (host bash)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/contour-label.sh"
nx="$root/.github/workflows/teamwright-next.yml"
head_="$root/scripts/ci/contour-heads/teamwright-next.yml"
tmp="$(mktemp -d)" || { echo "contour-label.test: cannot run: mktemp failed" >&2; exit 3; }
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
check() { # check <label> <command...>
  local label="$1"
  shift
  if "$@" >/dev/null 2>&1; then pass "$label"; else fail "$label"; fi
}

# ---- the parser ------------------------------------------------------------------------------------------
# run <args...>: sets $out, $err, $got.
run() {
  if [ ! -f "$script" ]; then
    out="" err="no script $script" got=127
    return
  fi
  (cd "$tmp" && bash "$script" "$@") >"$tmp/out" 2>"$tmp/err"
  got=$?
  out="$(cat "$tmp/out")" err="$(cat "$tmp/err")"
}
start() { # start <label> <want id> <title>
  run "$3"
  if [ "$got" = 0 ] && [ "$out" = "start $2" ]; then pass "$1"; else fail "$1" "want exit 0 'start $2'; got exit $got '$out' ($err)"; fi
}
bad() { # bad <label> <title>
  run "$2"
  if [ "$got" = 1 ] && [[ "$out" == "bad "* ]] && [ "$(grep -c . <<<"$out")" = 1 ] && ! grep -q -E '^start( |$)' <<<"$out"; then
    pass "$1"
  else
    fail "$1" "want exit 1 and one line 'bad <why>'; got exit $got '$out' ($err)"
  fi
}

start "title 'T-231: x' starts T-231" T-231 "T-231: x"
start "four digits: T-2310 is T-2310, not T-231" T-2310 "T-2310: x"
start "no space after the colon" T-231 "T-231:x"
start "command substitution in the title: only the id is printed" T-231 'T-231: $(touch pwn)'
start "backticks and quotes in the title: only the id is printed" T-231 'T-231: `touch pwn` "; touch pwn; "'
start "multi-line title: the id of the first line" T-231 $'T-231: a\nb'
bad "two digits is not a task id" "T-23: x"
bad "lower-case t" "t-231: x"
bad "no colon" "T-231 x"
bad "space before the colon" "T-231 : x"
bad "prefix before the id" "Fix T-231: x"
bad "empty title" ""
bad "id only" "T-231"
bad "non-ASCII digits (bytes, LC_ALL=C)" $'T-٢٣١: x'
bad "leading space" " T-231: x"
bad "injection attempt in a bad title" 'x"; touch pwn; "'
run 'x"; touch pwn; "'
[ ! -e "$tmp/pwn" ] && pass "a title is never executed (no file created)" || fail "a title is never executed (no file created)"
run 'T-231: $(touch pwn)'
[ ! -e "$tmp/pwn" ] && pass "a matching title is never executed (no file created)" || fail "a matching title is never executed (no file created)"
run "T-999: secret-canary-title"
if [ "$got" = 0 ] && ! grep -q 'canary' <<<"$out$err"; then pass "no title bytes beyond the id on stdout or stderr"; else fail "no title bytes beyond the id on stdout or stderr" "$out $err"; fi
run "bad-canary-title"
if [ "$got" = 1 ] && ! grep -q 'canary' <<<"$out"; then pass "a bad title is not echoed on stdout"; else fail "a bad title is not echoed on stdout" "$out"; fi
# Wrong argument count: exit 2, nothing on stdout.
for args in "" "a b"; do
  # shellcheck disable=SC2086
  if [ -f "$script" ]; then
    # shellcheck disable=SC2086
    (cd "$tmp" && set -f && bash "$script" $args) >"$tmp/o2" 2>/dev/null
    g=$?
  else g=127; fi
  if [ "$g" = 2 ] && [ ! -s "$tmp/o2" ]; then pass "argument count '${args:-none}': exit 2, no stdout"; else fail "argument count '${args:-none}': exit 2, no stdout" "exit $g"; fi
done

# ---- pins on the real tree -----------------------------------------------------------------------------
if [ ! -f "$nx" ] || [ ! -f "$head_" ]; then
  echo "contour-label.test: cannot run: $nx or $head_ missing" >&2
  exit 3
fi
# job <file> <name>: the lines of one job (from "  <name>:" to the next two-space key), empty when absent.
job() { awk -v n="  $2:" '$0 == n {on=1; print; next} on && /^  [A-Za-z_-]+:/ {exit} on {print}' "$1"; }
start_job="$(job "$nx" start)"
next_job="$(job "$nx" next)"

for f in "$nx" "$head_"; do
  b="${f##*/contour-heads/}"
  [ "$f" = "$nx" ] && b="the workflow"
  check "$b: trigger 'issues:' with 'types: [labeled]' (and nothing else under issues)" \
    bash -c 'is="$(awk "/^  issues:\$/{i=1;next} i&&/^  [a-z_]+:/{exit} i" <<<"$(awk "/^on:/{on=1;next} on&&/^[a-z]/{exit} on" "$1")")"; grep -x -F "    types: [labeled]" <<<"$is" && [ "$(grep -c . <<<"$is")" = 1 ]' _ "$f"
  check "$b: workflow_dispatch stays a trigger" grep -x -F '  workflow_dispatch:' "$f"
  check "$b: group is per task, an issue-number-and-label fallback for a label run" \
    grep -x -F "  group: teamwright-next-\${{ inputs.task_id || format('issue-{0}-{1}', github.event.issue.number, github.event.label.name) }}" "$f"
  check "$b: exactly one group line, cancel-in-progress false" \
    bash -c '[ "$(grep -c -E "^  group:" "$1")" = 1 ] && grep -x -F "  cancel-in-progress: false" "$1"' _ "$f"
  check "$b: run-name names the issue for a label run" bash -c 'grep -E "^run-name:" "$1" | grep -F "github.event.issue.number"' _ "$f"
done
check "the real header is the owned head (R14 pair)" bash -c 'diff <(sed -n "1,/^jobs:/p" "$1") "$2"' _ "$nx" "$head_"

# The relay job.
sj() { [ "$1" != -- ] || shift; grep -q -E -e "$1" <<<"$start_job"; }
[ -n "$start_job" ] && pass "job 'start' (the relay) exists" || fail "job 'start' (the relay) exists"
ifline="$(grep -E '^    if:' <<<"$start_job")"
for lit in "github.event_name == 'issues'" "github.event.label.name == 'teamwright'" "github.event.issue.state == 'open'" \
  "github.actor == github.repository_owner"; do
  if [ "$(grep -c . <<<"$ifline")" = 1 ] && grep -q -F "$lit" <<<"$ifline"; then pass "start: if: holds $lit"; else fail "start: if: holds $lit" "$ifline"; fi
done
if grep -q -F '||' <<<"$ifline"; then fail "start: if: has no '||' (every condition is required)" "$ifline"; else pass "start: if: has no '||' (every condition is required)"; fi
sj '^      TITLE: \$\{\{ github\.event\.issue\.title \}\}$' && pass "start: the title is an env: value (TITLE)" || fail "start: the title is an env: value (TITLE)"
sj 'scripts/ci/contour-label\.sh "\$TITLE"' && pass "start: the parser gets the title as \"\$TITLE\"" || fail "start: the parser gets the title as \"\$TITLE\""
sj 'gh workflow run teamwright-next\.yml' && pass "start: dispatches teamwright-next.yml" || fail "start: dispatches teamwright-next.yml"
sj -- '--ref "\$MAIN"' && pass "start: dispatches on \$MAIN" || fail "start: dispatches on \$MAIN"
for fl in 'task_id=' 'issue=' 'hop=0'; do
  sj -- "-f $fl" && pass "start: passes -f $fl" || fail "start: passes -f $fl"
done
sj 'gh issue comment' && pass "start: a bad title gets an Issue comment" || fail "start: a bad title gets an Issue comment"
sj 'exit 0' && pass "start: a bad title ends exit 0 (no red run)" || fail "start: a bad title ends exit 0 (no red run)"
if grep -q -E '(^|[^a-z])claude( |$)' <<<"$start_job"; then fail "start: runs no agent"; else pass "start: runs no agent"; fi
# The title never leaves env: every occurrence in the file is an env value line.
occ="$(grep -n -F 'github.event.issue.title' "$nx")"
if [ -n "$occ" ] && ! grep -q . <<<"$(grep -v -E '^[0-9]+:      TITLE: \$\{\{ github\.event\.issue\.title \}\}$' <<<"$occ")"; then
  pass "github.event.issue.title occurs only on env: value lines"
else
  fail "github.event.issue.title occurs only on env: value lines" "$occ"
fi
# T-243 (r1#3): the sink, not a spelling. tokscan <file> cuts every run: block (the block scalar and the one-line
# form, each with its continuation lines indented deeper than the key) and every with: mapping out of the file and
# prints each such line holding '${{' as "<line>: <text>". Exit 0: none; 1: some; 3: cannot read (no regular
# readable file, awk failed, or no run: block found: an empty scan proves nothing).
tokscan() {
  local f="$1" cut rc
  [ -f "$f" ] && [ -r "$f" ] || { echo "tokscan: cannot read $f"; return 3; }
  cut="$(awk '
    function ind(s) { match(s, /^ */); return RLENGTH }
    on && ($0 ~ /^[[:space:]]*$/ || ind($0) > base) { print NR ": " $0; next }
    { on = 0 }
    /^ *(- +)?run:([[:space:]]|$)/ { runs++; base = index($0, "run:") - 1; on = 1; print NR ": " $0; next }
    /^ *(- +)?with:([[:space:]]|$)/ { base = index($0, "with:") - 1; on = 1; print NR ": " $0; next }
    END { print "RUNS " runs + 0 }' "$f")" || { echo "tokscan: awk failed on $f"; return 3; }
  rc=0
  [ "$(tail -n 1 <<<"$cut")" != "RUNS 0" ] || { echo "tokscan: no run: block in $f (cannot read it)"; return 3; }
  if grep -F '${{' <<<"$cut" | grep -v '^RUNS '; then rc=1; fi
  return "$rc"
}
tok_out="$(tokscan "$nx")"
tok_rc=$?
if [ "$tok_rc" = 0 ]; then pass "no '\${{' in any run: block or with: value of the workflow (token scan)"; else fail "no '\${{' in any run: block or with: value of the workflow (token scan)" "exit $tok_rc; $tok_out"; fi
# Failure branch of the scan: mutation copies of the real file. Each must be refused (exit 1 for a token, 3 for a
# file the scan cannot read); a mutation that did not apply is itself a FAIL. The first three spell the title in
# forms the retired pin (grep github\.event\.issue\.(body|title)) let through.
tokmut() { # tokmut <label> <want exit> <file>
  local o g
  o="$(tokscan "$3")"
  g=$?
  if [ "$g" = "$2" ]; then pass "$1"; else fail "$1" "want exit $2; got exit $g; $o"; fi
}
tokins() { # tokins <out> <line>: the real file with <line> inserted right after the Next stage's 'set -uo pipefail'
  awk -v ins="$2" '{print} !done && /^      - name: Next stage$/ {s=1} s && !done && /^          set -uo pipefail$/ {print ins; done=1}' "$nx" >"$1"
  ! cmp -s "$1" "$nx"
}
mi=0
for tline in '          echo "${{ env.TITLE }}"' "          echo \"\${{ github.event.issue['title'] }}\"" \
  '          echo '"'"'${{ toJSON(github.event) }}'"'"' >/dev/null'; do
  mi=$((mi + 1))
  if tokins "$tmp/tok$mi.yml" "$tline"; then
    tokmut "token scan refuses a run line: ${tline#          }" 1 "$tmp/tok$mi.yml"
  else
    fail "token scan mutation did not apply: ${tline#          }"
  fi
done
# one-line run: form with an expression: a step inserted before the Next stage
awk '/^      - name: Next stage$/ {print "      - name: One line"; print "        run: echo \"${{ inputs.task_id }}\""; print ""} {print}' "$nx" >"$tmp/tok-oneline.yml"
if grep -q -x -F '        run: echo "${{ inputs.task_id }}"' "$tmp/tok-oneline.yml"; then
  tokmut "token scan refuses a one-line run: with an expression" 1 "$tmp/tok-oneline.yml"
else
  fail "token scan mutation did not apply: one-line run:"
fi
# a with: value
sed 's/^          fetch-depth: 0$/          fetch-depth: ${{ inputs.hop }}/' "$nx" >"$tmp/tok-with.yml"
if ! cmp -s "$tmp/tok-with.yml" "$nx"; then
  tokmut "token scan refuses '\${{' in a step with: value" 1 "$tmp/tok-with.yml"
else
  fail "token scan mutation did not apply: with: fetch-depth"
fi
# fail-closed: a file with no run: block, a missing file, a directory
sed -n '1,/^jobs:/p' "$nx" >"$tmp/tok-norun.yml"
tokmut "token scan: a file with no run: block cannot be read (exit 3)" 3 "$tmp/tok-norun.yml"
tokmut "token scan: a missing file cannot be read (exit 3)" 3 "$tmp/tok-missing.yml"
mkdir -p "$tmp/tok-dir.yml"
tokmut "token scan: a directory cannot be read (exit 3)" 3 "$tmp/tok-dir.yml"

# The dispatcher job.
nj() { grep -q -E "$1" <<<"$next_job"; }
nif="$(grep -E '^    if:' <<<"$next_job")"
if grep -q -F "github.event_name == 'workflow_dispatch'" <<<"$nif"; then pass "next: if: requires workflow_dispatch"; else fail "next: if: requires workflow_dispatch" "$nif"; fi
if grep -q -F "github.actor == github.repository_owner" <<<"$nif" && grep -q -F "github-actions[bot]" <<<"$nif"; then
  pass "next: the actor condition is kept"
else
  fail "next: the actor condition is kept" "$nif"
fi
# hop 0 + own.
own_lines="$(grep -n -F 'already running' "$nx")"
if [ "$(grep -c . <<<"$own_lines")" -ge 1 ] && grep -q -E 'own\)' "$nx"; then
  ln="$(head -n 1 <<<"$own_lines" | cut -d: -f1)"
  if grep -q 'exit 0' <<<"$(sed -n "${ln}p" "$nx")" && grep -q -E 'HOP.*(= *0|-eq 0)|"\$HOP" = 0' <<<"$(sed -n "$((ln - 4)),${ln}p" "$nx")"; then
    pass "hop 0 with the verdict own: 'already running', exit 0"
  else
    fail "hop 0 with the verdict own: 'already running', exit 0" "$(sed -n "$((ln - 4)),$((ln + 3))p" "$nx")"
  fi
else
  fail "hop 0 with the verdict own: 'already running', exit 0 (text 'already running' absent)"
fi
# CODE_COMPLETE branch: the git questions come before ci.yml and the pull request.
cc="$(awk '/^            CODE_COMPLETE \| VERIFIED \| DONE\)/ {on=1} on {print NR ": " $0} on && /exit 0 ;;/ {exit}' "$nx")"
l_ahead="$(grep -E 'rev-list --count' <<<"$cc" | sed -n 1p | cut -d: -f1)"
l_ci="$(grep -E 'gh workflow run ci\.yml' <<<"$cc" | sed -n 1p | cut -d: -f1)"
l_pr="$(grep -E 'gh pr create' <<<"$cc" | sed -n 1p | cut -d: -f1)"
l_ls="$(grep -E 'ls-remote|FETCH_HEAD|task/\$TASK_ID' <<<"$cc" | sed -n 1p | cut -d: -f1)"
if [ -n "$l_ahead" ] && [ -n "$l_ci" ] && [ -n "$l_pr" ] && [ "$l_ahead" -lt "$l_ci" ] && [ "$l_ahead" -lt "$l_pr" ]; then
  pass "CODE_COMPLETE branch: rev-list --count comes before ci.yml and gh pr create"
else
  fail "CODE_COMPLETE branch: rev-list --count comes before ci.yml and gh pr create" "ahead=$l_ahead ci=$l_ci pr=$l_pr"
fi
grep -q -F 'origin/$MAIN..' <<<"$cc" && pass "CODE_COMPLETE branch: counts commits origin/\$MAIN..task" || fail "CODE_COMPLETE branch: counts commits origin/\$MAIN..task"
grep -q -F 'verify locally' <<<"$cc" && pass "CODE_COMPLETE branch: says 'verify locally'" || fail "CODE_COMPLETE branch: says 'verify locally'"
grep -q -F 'nothing to merge' <<<"$cc" && pass "CODE_COMPLETE branch: says 'nothing to merge'" || fail "CODE_COMPLETE branch: says 'nothing to merge'"
if [ "$(grep -c -E '^[0-9]+:[[:space:]]+exit 0' <<<"$cc")" -ge 2 ] || [ "$(grep -c 'exit 0' <<<"$cc")" -ge 2 ]; then
  pass "CODE_COMPLETE branch: the nothing-to-merge end and the normal end both exit 0"
else
  fail "CODE_COMPLETE branch: the nothing-to-merge end and the normal end both exit 0"
fi
[ -n "$l_ls" ] && [ "$l_ls" -lt "${l_ci:-0}" ] && pass "CODE_COMPLETE branch: the existence of task/<ID> is decided before ci.yml" || fail "CODE_COMPLETE branch: the existence of task/<ID> is decided before ci.yml"

# ---- behaviour: the Next stage step run against fake git, gh and sleep ---------------------------------------
# The step's script is cut out of the real file and run in a scratch dir; the fakes log every gh call. The cases
# are the decisions of the step, not text: nothing to merge never opens a pull request or runs ci.yml.
extract() { awk '/^      - name: Next stage/ {on=1} on && /^        run: \|/ {r=1; next} r {print}' "$nx" | sed 's/^          //'; }
extract >"$tmp/step.sh"
if [ ! -s "$tmp/step.sh" ]; then
  fail "behaviour: the Next stage script can be extracted"
else
  # drive <label> <status> <busy> <hop> <prev_stage> <branch: yes|no> <ahead>; sets $bout, $bcalls, $bsum, $bgot.
  drive() {
    local d="$tmp/drive"
    rm -rf "$d"
    mkdir -p "$d/bin" "$d/scripts/ci"
    cp "$root/scripts/ci/contour-busy.sh" "$d/scripts/ci/"
    : >"$d/calls"
    : >"$d/summary"
    cat >"$d/bin/gh" <<'FAKE'
#!/usr/bin/env bash
echo "gh $*" >>"$FAKE_DIR/calls"
if [ "$1 $2" = "run list" ]; then cat "$FAKE_DIR/runlist"; fi
exit 0
FAKE
    cat >"$d/bin/git" <<'FAKE'
#!/usr/bin/env bash
echo "git $*" >>"$FAKE_DIR/calls"
case "$1" in
  # As real git: "no branch" is exit 2 only with --exit-code; without it ls-remote exits 0 (T-243).
  ls-remote)
    if [ -n "${FAKE_LS_RC:-}" ]; then rc="$FAKE_LS_RC"; elif [ "$FAKE_BRANCH" = yes ]; then rc=0; else rc=2; fi
    if [ "$rc" = 2 ] && [[ " $* " != *" --exit-code "* ]]; then rc=0; fi
    exit "$rc" ;;
  fetch) exit "${FAKE_FETCH_RC:-0}" ;;
  show) printf 'status: %s\nstage: implement\n' "$FAKE_STATUS" ;;
  rev-list) [ "$FAKE_AHEAD" = FAIL ] && exit 1; echo "$FAKE_AHEAD" ;;
esac
exit 0
FAKE
    printf '#!/usr/bin/env bash\necho "sleep $*" >>"$FAKE_DIR/calls"\n' >"$d/bin/sleep"
    chmod +x "$d/bin/"*
    if [ "$3" = own ]; then printf '[{"status":"in_progress","displayTitle":"teamwright agent T-777 review (hop 1)"}]' >"$d/runlist"; else echo '[]' >"$d/runlist"; fi
    (cd "$d" && PATH="$d/bin:$PATH" FAKE_DIR="$d" FAKE_STATUS="$2" FAKE_BRANCH="$6" FAKE_AHEAD="$7" FAKE_LS_RC="${FAKE_LS_RC:-}" FAKE_FETCH_RC="${FAKE_FETCH_RC:-0}" TASK_ID=T-777 HOP="$4" \
      PREV_STAGE="$5" PREV_STATUS="" ISSUE="" REPO=example/repo MAIN=main RUN_URL=https://example.com/run GH_TOKEN=fake \
      MAX_HOPS=12 MAX_PARALLEL=5 MODEL=opus AUTH_VAR="${T_AUTH-subscription}" TEAMWRIGHT_CONTOUR_PAUSE="" GITHUB_STEP_SUMMARY="$d/summary" \
      bash "$tmp/step.sh") >"$d/out" 2>&1
    bgot=$?
    bcalls="$(cat "$d/calls")" bsum="$(cat "$d/summary")" bout="$(cat "$d/out")"
  }
  has() { grep -q -E -e "$1" <<<"$bcalls"; }
  for st in CODE_COMPLETE VERIFIED DONE; do
    drive x "$st" free 0 "" yes 0
    if [ "$bgot" = 0 ] && ! has 'gh pr create' && ! has 'gh workflow run ci\.yml' && grep -q 'verify locally' <<<"$bsum"; then
      pass "behaviour: $st, task/<ID> not ahead of main: exit 0, 'verify locally', no pull request, no ci.yml run"
    else
      fail "behaviour: $st, task/<ID> not ahead of main: exit 0, 'verify locally', no pull request, no ci.yml run" "exit $bgot; $bcalls; $bsum; $bout"
    fi
  done
  drive x CODE_COMPLETE free 0 "" no 2
  if [ "$bgot" = 0 ] && ! has 'gh pr create' && ! has 'gh workflow run ci\.yml' && grep -q 'verify locally' <<<"$bsum"; then
    pass "behaviour: CODE_COMPLETE with no task/<ID> branch: exit 0, 'verify locally', no pull request, no ci.yml run"
  else
    fail "behaviour: CODE_COMPLETE with no task/<ID> branch: exit 0, 'verify locally', no pull request, no ci.yml run" "exit $bgot; $bcalls; $bsum; $bout"
  fi
  drive x CODE_COMPLETE free 0 "" yes 2
  if [ "$bgot" = 0 ] && has 'gh pr create .*--head task/T-777' && has 'gh workflow run ci\.yml'; then
    pass "behaviour: CODE_COMPLETE, task/<ID> two commits ahead: ci.yml run and pull request as today"
  else
    fail "behaviour: CODE_COMPLETE, task/<ID> two commits ahead: ci.yml run and pull request as today" "exit $bgot; $bcalls; $bout"
  fi
  drive x CODE_COMPLETE free 0 "" yes 2
  if has 'rev-list --count origin/main\.\.' ; then pass "behaviour: the ahead count is origin/\$MAIN..<task head>"; else fail "behaviour: the ahead count is origin/\$MAIN..<task head>" "$bcalls"; fi
  drive x NEEDS_REVIEW free 1 implement yes 3
  if [ "$bgot" = 0 ] && has 'gh workflow run teamwright-agent\.yml .*stage=review'; then
    pass "behaviour: NEEDS_REVIEW still starts the review stage (ahead check is only for the end branch)"
  else
    fail "behaviour: NEEDS_REVIEW still starts the review stage (ahead check is only for the end branch)" "exit $bgot; $bcalls; $bout"
  fi
  # T-228 I4 (T-202 v2#1): the P-016 run of the implemented code. PREV_STAGE=implement dispatches exactly one
  # ci.yml run on wip/<ID> (the regex names wip/: the CODE_COMPLETE end's ci.yml run is on task/<ID>); any other
  # previous stage dispatches none. Busy is 'free': an 'own' run at hop > 0 exits before the dispatch, so it would
  # pass vacuously.
  wip_re='gh workflow run ci\.yml -R example/repo --ref wip/T-777'
  wip_count() { grep -c -E -e "$wip_re" <<<"$bcalls"; }
  drive x NEEDS_REVIEW free 1 implement yes 3
  if [ "$bgot" = 0 ] && [ "$(wip_count)" = 1 ]; then
    pass "behaviour: PREV_STAGE=implement dispatches exactly one ci.yml run on wip/<ID>"
  else
    fail "behaviour: PREV_STAGE=implement dispatches exactly one ci.yml run on wip/<ID>" "exit $bgot; count $(wip_count); $bcalls; $bout"
  fi
  for other_prev in review red-tests analyze ""; do
    drive x NEEDS_REVIEW free 1 "$other_prev" yes 3
    if [ "$bgot" = 0 ] && [ "$(wip_count)" = 0 ] && has 'gh workflow run teamwright-agent\.yml'; then
      pass "behaviour: PREV_STAGE='${other_prev}' dispatches no ci.yml run on wip/<ID> (the next stage is still dispatched)"
    else
      fail "behaviour: PREV_STAGE='${other_prev}' dispatches no ci.yml run on wip/<ID> (the next stage is still dispatched)" "exit $bgot; count $(wip_count); $bcalls; $bout"
    fi
  done
  # Failure branch: the same step with the dispatch line replaced by 'true' must fail the expectation; an
  # unapplied mutation (no such line) is itself a FAIL.
  cp "$tmp/step.sh" "$tmp/step.sh.orig"
  awk '/^[[:space:]]*gh workflow run ci\.yml -R "\$REPO" --ref "wip\/\$TASK_ID"/ { print "true"; next } { print }' "$tmp/step.sh.orig" >"$tmp/step.sh"
  if cmp -s "$tmp/step.sh" "$tmp/step.sh.orig"; then
    fail "mutation: the Next stage with the wip ci.yml dispatch line replaced by true did not apply (no 'gh workflow run ci.yml -R \"\$REPO\" --ref \"wip/\$TASK_ID\"' line)"
  else
    drive x NEEDS_REVIEW free 1 implement yes 3
    if [ "$bgot" = 0 ] && [ "$(wip_count)" = 1 ]; then
      fail "mutation: the Next stage with the wip ci.yml dispatch replaced by true still passes the wip expectation"
    else
      pass "mutation: the Next stage with the wip ci.yml dispatch replaced by true fails the wip expectation"
    fi
  fi
  cp "$tmp/step.sh.orig" "$tmp/step.sh"
  # Round 2 (review finding 1): "nothing to merge" is only git's positive answer. Any git failure (count, junk
  # count, ls-remote other than exit 2, fetch) ends red with "could not be counted", no ci.yml run, no pull request.
  could_not() { # could_not <label> ; reads the last drive's results
    if [ "$bgot" = 1 ] && ! has 'gh pr create' && ! has 'gh workflow run ci\.yml' && ! grep -q 'verify locally' <<<"$bsum$bout" \
      && grep -q -E 'could not be counted' <<<"$bsum$bout"; then
      pass "$1"
    else
      fail "$1" "want exit 1, 'could not be counted', no verify locally, no pr, no ci.yml; got exit $bgot; $bcalls; $bsum; $bout"
    fi
  }
  for bad_ahead in FAIL "fatal: bad revision 'origin/main..FETCH_HEAD'"; do
    drive x CODE_COMPLETE free 0 "" yes "$bad_ahead"
    could_not "behaviour: CODE_COMPLETE, rev-list answers '${bad_ahead:0:5}': exit 1, 'could not be counted', no pull request, no ci.yml run"
  done
  # T-243 (r2#6): a failed ls-remote (exit other than 0 and 2) or a failed fetch of an existing task/<ID> ends red
  # before git show, whatever the status: the record is never read from main in its place. The message names the
  # git failure; the bold '**<ID>**' prefix of say() is allowed.
  unread() { # unread <label> <why regex> ; reads the last drive's results
    if [ "$bgot" = 1 ] && ! has '^git show' && ! has 'gh workflow run teamwright-agent' && ! has 'gh pr create' \
      && ! grep -q 'verify locally' <<<"$bsum$bout" \
      && grep -q -E "T-777(\*\*)?: task/T-777 could not be read \($2\)" <<<"$bsum$bout"; then
      pass "$1"
    else
      fail "$1" "want exit 1, 'T-777: task/T-777 could not be read (...)', no git show, no stage, no pr; got exit $bgot; $bcalls; $bsum; $bout"
    fi
  }
  FAKE_LS_RC=128 drive x CODE_COMPLETE free 0 "" yes 2
  unread "behaviour: CODE_COMPLETE, ls-remote exits 128 (not 2): exit 1, 'could not be read (git ls-remote exit 128)', no git show, no pull request" 'git ls-remote exit 128'
  if ! has 'gh workflow run ci\.yml'; then pass "behaviour: CODE_COMPLETE, ls-remote exits 128: no ci.yml run"; else fail "behaviour: CODE_COMPLETE, ls-remote exits 128: no ci.yml run" "$bcalls"; fi
  FAKE_FETCH_RC=1 drive x CODE_COMPLETE free 0 "" yes 2
  unread "behaviour: CODE_COMPLETE, git fetch fails while task/<ID> exists: exit 1, 'could not be read (git fetch failed)', no git show, no pull request" 'git fetch failed'
  if ! has 'gh workflow run ci\.yml'; then pass "behaviour: CODE_COMPLETE, git fetch fails: no ci.yml run"; else fail "behaviour: CODE_COMPLETE, git fetch fails: no ci.yml run" "$bcalls"; fi
  for st in IN_PROGRESS NEEDS_REVIEW; do
    FAKE_LS_RC=128 drive x "$st" free 1 "" yes 1
    unread "behaviour: $st, ls-remote exits 128: exit 1, 'could not be read (git ls-remote exit 128)', no git show, no stage dispatched" 'git ls-remote exit 128'
    FAKE_FETCH_RC=1 drive x "$st" free 1 "" yes 1
    unread "behaviour: $st, git fetch fails while task/<ID> exists: exit 1, 'could not be read (git fetch failed)', no git show, no stage dispatched" 'git fetch failed'
  done
  # The P-016 ci.yml run of wip/<ID> after implement does not depend on the record: it is still dispatched (once)
  # when the record cannot be read.
  for why in ls fetch; do
    if [ "$why" = ls ]; then FAKE_LS_RC=128 drive x NEEDS_REVIEW free 1 implement yes 3; re='git ls-remote exit 128'; else FAKE_FETCH_RC=1 drive x NEEDS_REVIEW free 1 implement yes 3; re='git fetch failed'; fi
    unread "behaviour: PREV_STAGE=implement, task/<ID> unreadable ($why): exit 1, 'could not be read', no git show, no stage" "$re"
    if [ "$(wip_count)" = 1 ]; then
      pass "behaviour: PREV_STAGE=implement, task/<ID> unreadable ($why): the ci.yml run on wip/<ID> is still dispatched once"
    else
      fail "behaviour: PREV_STAGE=implement, task/<ID> unreadable ($why): the ci.yml run on wip/<ID> is still dispatched once" "count $(wip_count); $bcalls"
    fi
  done
  # keep-green: ls-remote exit 2 (no task/<ID> yet) reads the record from main and dispatches the stage; exit 0
  # with a good fetch reads it from FETCH_HEAD.
  drive x IN_PROGRESS free 1 "" no 1
  if [ "$bgot" = 0 ] && has '^git show origin/main:docs/tasks/T-777\.md' && ! has '^git fetch' && has 'gh workflow run teamwright-agent\.yml .*stage=implement'; then
    pass "behaviour: IN_PROGRESS, no task/<ID> (ls-remote exit 2): the record is read from main, the stage is dispatched"
  else
    fail "behaviour: IN_PROGRESS, no task/<ID> (ls-remote exit 2): the record is read from main, the stage is dispatched" "exit $bgot; $bcalls; $bout"
  fi
  drive x IN_PROGRESS free 1 "" yes 1
  if [ "$bgot" = 0 ] && has '^git fetch -q origin task/T-777' && has '^git show FETCH_HEAD:docs/tasks/T-777\.md' && has 'gh workflow run teamwright-agent\.yml .*stage=implement'; then
    pass "behaviour: IN_PROGRESS, task/<ID> exists and is fetched: the record is read from FETCH_HEAD, the stage is dispatched"
  else
    fail "behaviour: IN_PROGRESS, task/<ID> exists and is fetched: the record is read from FETCH_HEAD, the stage is dispatched" "exit $bgot; $bcalls; $bout"
  fi
  # controls: ls-remote exit 2 is absent (nothing to merge); a numeric 0 is nothing ahead.
  FAKE_LS_RC=2 drive x CODE_COMPLETE free 0 "" yes 2
  if [ "$bgot" = 0 ] && ! has 'gh pr create' && ! has 'gh workflow run ci\.yml' && grep -q 'verify locally' <<<"$bsum"; then
    pass "behaviour: control, ls-remote exits 2 (no branch): nothing to merge, exit 0"
  else
    fail "behaviour: control, ls-remote exits 2 (no branch): nothing to merge, exit 0" "exit $bgot; $bcalls; $bsum; $bout"
  fi
  drive x CODE_COMPLETE free 0 "" yes 0
  if [ "$bgot" = 0 ] && ! has 'gh pr create' && grep -q 'verify locally' <<<"$bsum"; then
    pass "behaviour: control, numeric count 0: nothing to merge, exit 0"
  else
    fail "behaviour: control, numeric count 0: nothing to merge, exit 0" "exit $bgot; $bcalls; $bsum; $bout"
  fi
  # hop 0, an own stage already running: this start does nothing, exit 0, no wait, no stage.
  drive x IN_PROGRESS own 0 "" yes 1
  if [ "$bgot" = 0 ] && grep -q 'already running' <<<"$bsum" && ! has 'sleep' && ! has 'gh workflow run teamwright-agent'; then
    pass "behaviour: hop 0 with an own run: exit 0, 'already running', no sleep, no stage started"
  else
    fail "behaviour: hop 0 with an own run: exit 0, 'already running', no sleep, no stage started" "exit $bgot; $bcalls; $bsum; $bout"
  fi
  # a later hop with an own run still waits (the stage that started it may be ending) and ends red when it stays.
  drive x IN_PROGRESS own 3 review yes 1
  if [ "$bgot" = 1 ] && has 'sleep 10'; then
    pass "behaviour: hop 3 with an own run keeps waiting, then stops red (unchanged)"
  else
    fail "behaviour: hop 3 with an own run keeps waiting, then stops red (unchanged)" "exit $bgot; $bsum; $bout"
  fi
fi

# ---- behaviour: the relay step run against a fake gh ------------------------------------------------------------
# The step "Start the chain of the labelled Issue" of job start is cut out and run with the real parser (or a
# stub with no verdict). Its error branches end red; a bad title comments and ends 0.
rextract() { awk '/^      - name: Start the chain of the labelled Issue/ {on=1} on && /^        run: \|/ {r=1; next} r && ($0 == "" || /^          /) {print; next} r {exit}' "$nx" | sed 's/^          //'; }
rextract >"$tmp/relay.sh"
if [ ! -s "$tmp/relay.sh" ]; then
  fail "behaviour: the relay step script can be extracted"
else
  # relay <label> <title> <gh fails: yes|no> <parser: real|stub>; sets $rgot, $rcalls, $rsum.
  relay() {
    local d="$tmp/relay"
    rm -rf "$d"
    mkdir -p "$d/bin" "$d/scripts/ci"
    : >"$d/calls"
    : >"$d/summary"
    if [ "$4" = real ]; then cp "$root/scripts/ci/contour-label.sh" "$d/scripts/ci/"; else printf '#!/usr/bin/env bash\necho weird\n' >"$d/scripts/ci/contour-label.sh"; fi
    chmod +x "$d/scripts/ci/contour-label.sh"
    cat >"$d/bin/gh" <<'FAKE'
#!/usr/bin/env bash
echo "gh $*" >>"$FAKE_DIR/calls"
if [ "$1 $2" = "workflow run" ] && [ "$FAKE_GH_FAIL" = yes ]; then exit 1; fi
exit 0
FAKE
    chmod +x "$d/bin/gh"
    (cd "$d" && PATH="$d/bin:$PATH" FAKE_DIR="$d" FAKE_GH_FAIL="$3" TITLE="$2" ISSUE=16 REPO=example/repo MAIN=main \
      RUN_URL=https://example.com/run GH_TOKEN=fake GITHUB_STEP_SUMMARY="$d/summary" bash "$tmp/relay.sh") >"$d/out" 2>&1
    rgot=$?
    rcalls="$(cat "$d/calls")" rsum="$(cat "$d/summary")"
  }
  relay x "T-231: x" no real
  if [ "$rgot" = 0 ] && grep -q -E 'gh workflow run teamwright-next\.yml .*task_id=T-231 .*hop=0' <<<"$rcalls"; then
    pass "behaviour: relay, good title: hop 0 dispatched, exit 0"
  else
    fail "behaviour: relay, good title: hop 0 dispatched, exit 0" "exit $rgot; $rcalls; $(cat "$tmp/relay/out")"
  fi
  relay x "T-231: x" yes real
  if [ "$rgot" = 1 ]; then pass "behaviour: relay, hop 0 dispatch fails: exit 1"; else fail "behaviour: relay, hop 0 dispatch fails: exit 1" "exit $rgot; $rcalls"; fi
  relay x "T-231: x" no stub
  if [ "$rgot" = 1 ] && ! grep -q 'gh workflow run' <<<"$rcalls"; then pass "behaviour: relay, parser gives no verdict: exit 1, nothing dispatched"; else fail "behaviour: relay, parser gives no verdict: exit 1, nothing dispatched" "exit $rgot; $rcalls"; fi
  relay x "no id here" no real
  if [ "$rgot" = 0 ] && grep -q 'gh issue comment' <<<"$rcalls" && ! grep -q 'gh workflow run' <<<"$rcalls"; then
    pass "behaviour: relay, bad title: comment on the Issue, nothing dispatched, exit 0"
  else
    fail "behaviour: relay, bad title: comment on the Issue, nothing dispatched, exit 0" "exit $rgot; $rcalls"
  fi
fi

# ---- behaviour: teamwright-agent.yml's two task/<ID> steps run against a fake git (T-243, r2#6) -------------------
# Each step's run block is cut out of the real file and run in a scratch dir. git ls-remote --exit-code: 0 the
# branch exists (fetch it, a failed fetch ends red), 2 it does not (main), any other code ends red before git show
# and before a task/<ID> branch is created from main.
ag="$root/.github/workflows/teamwright-agent.yml"
astep() { # astep <step name>: the run block of that step, de-indented; empty when absent
  awk -v n="      - name: $1" '$0 == n {on=1; next} on && /^      - name:/ {exit} on && /^        run: \|$/ {r=1; next} r && ($0 == "" || /^          /) {print; next} r {exit}' "$ag" | sed 's/^          //'
}
if [ ! -f "$ag" ]; then
  fail "behaviour: teamwright-agent.yml exists"
else
  astep "The task fits this stage" >"$tmp/fits.sh"
  astep "Task branch, git hooks, the kit" >"$tmp/branch.sh"
  # adrive <script> <ls-remote exit> <fetch exit>; sets $agot, $acalls, $aout.
  adrive() {
    local d="$tmp/adrive"
    rm -rf "$d"
    mkdir -p "$d/bin" "$d/scripts" "$d/.git/info" "$d/rt" "$d/.teamwright"
    : >"$d/calls"
    : >"$d/env"
    : >"$d/output"
    printf '#!/usr/bin/env bash\nexit 0\n' >"$d/scripts/install-hooks.sh"
    cat >"$d/bin/git" <<'FAKE'
#!/usr/bin/env bash
echo "git $*" >>"$FAKE_DIR/calls"
case "$1" in
  # As real git: "no branch" is exit 2 only with --exit-code; without it ls-remote exits 0 (T-243).
  ls-remote)
    rc="$FAKE_LS_RC"
    if [ "$rc" = 2 ] && [[ " $* " != *" --exit-code "* ]]; then rc=0; fi
    exit "$rc" ;;
  fetch) exit "$FAKE_FETCH_RC" ;;
  show) printf 'status: IN_PROGRESS\nstage: implement\n' ;;
  rev-parse) echo 0123456789abcdef0123456789abcdef01234567 ;;
esac
exit 0
FAKE
    printf '#!/usr/bin/env bash\necho "jq $*" >>"$FAKE_DIR/calls"\necho 1.0.0\n' >"$d/bin/jq"
    chmod +x "$d/bin/"*
    (cd "$d" && PATH="$d/bin:$PATH" FAKE_DIR="$d" FAKE_LS_RC="$2" FAKE_FETCH_RC="$3" TASK_ID=T-777 STAGE=implement MODEL=opus HOP=1 \
      ISSUE="" REPO=example/repo MAIN=main OUT=.teamwright-agent AUTH_VAR="${T_AUTH-subscription}" OAUTH_SET="${T_OAUTH-true}" ZAI_SET="${T_ZAI-false}" TEAMWRIGHT_CONTOUR_PAUSE="" \
      KIT_SHA=0000000000000000000000000000000000000000 RUNNER_TEMP="$d/rt" GITHUB_ENV="$d/env" GITHUB_OUTPUT="$d/output" \
      bash "$1") >"$d/out" 2>&1
    agot=$?
    acalls="$(cat "$d/calls")" aout="$(cat "$d/out")" aenv="$(cat "$d/env")"
  }
  ahas() { grep -q -E -e "$1" <<<"$acalls"; }
  if grep -q 'ls-remote' "$tmp/fits.sh"; then
    pass "behaviour: agent 'The task fits this stage' can be extracted (it asks ls-remote)"
    adrive "$tmp/fits.sh" 128 0
    if [ "$agot" != 0 ] && ! ahas '^git show' && ! ahas '^git fetch'; then
      pass "behaviour: agent 'The task fits this stage', ls-remote exits 128: non-zero, no git show, no fetch"
    else
      fail "behaviour: agent 'The task fits this stage', ls-remote exits 128: non-zero, no git show, no fetch" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/fits.sh" 2 0
    if [ "$agot" = 0 ] && ahas '^git show ' && ! ahas '^git fetch'; then
      pass "behaviour: agent 'The task fits this stage', ls-remote exits 2 (no branch): the record of main is read, exit 0"
    else
      fail "behaviour: agent 'The task fits this stage', ls-remote exits 2 (no branch): the record of main is read, exit 0" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/fits.sh" 0 0
    if [ "$agot" = 0 ] && ahas '^git fetch -q origin task/T-777' && ahas '^git show FETCH_HEAD:docs/tasks/T-777\.md'; then
      pass "behaviour: agent 'The task fits this stage', ls-remote exits 0: fetched, the record of FETCH_HEAD is read, exit 0"
    else
      fail "behaviour: agent 'The task fits this stage', ls-remote exits 0: fetched, the record of FETCH_HEAD is read, exit 0" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/fits.sh" 0 1
    if [ "$agot" != 0 ] && ! ahas '^git show'; then
      pass "behaviour: agent 'The task fits this stage', the fetch fails: non-zero, no git show"
    else
      fail "behaviour: agent 'The task fits this stage', the fetch fails: non-zero, no git show" "exit $agot; $acalls; $aout"
    fi
  else
    fail "behaviour: agent 'The task fits this stage' can be extracted (it asks ls-remote)"
  fi
  if grep -q 'ls-remote' "$tmp/branch.sh"; then
    pass "behaviour: agent 'Task branch, git hooks, the kit' can be extracted (it asks ls-remote)"
    adrive "$tmp/branch.sh" 128 0
    if [ "$agot" != 0 ] && ! ahas '^git checkout' && ! ahas '^git fetch -q origin task/' && ! ahas '^git show'; then
      pass "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 128: non-zero, no checkout (-b or -B), no fetch, no git show"
    else
      fail "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 128: non-zero, no checkout (-b or -B), no fetch, no git show" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/branch.sh" 2 0
    if [ "$agot" = 0 ] && ahas '^git checkout -q -b task/T-777$' && ! ahas '^git fetch -q origin task/'; then
      pass "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 2 (no branch): task/<ID> created from main, exit 0"
    else
      fail "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 2 (no branch): task/<ID> created from main, exit 0" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/branch.sh" 0 0
    if [ "$agot" = 0 ] && ahas '^git fetch -q origin task/T-777$' && ahas '^git checkout -q -B task/T-777 FETCH_HEAD$' && ! ahas '^git checkout -q -b '; then
      pass "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 0: fetched and checked out from FETCH_HEAD, exit 0"
    else
      fail "behaviour: agent 'Task branch, git hooks, the kit', ls-remote exits 0: fetched and checked out from FETCH_HEAD, exit 0" "exit $agot; $acalls; $aout"
    fi
    adrive "$tmp/branch.sh" 0 1
    if [ "$agot" != 0 ] && ! ahas '^git checkout'; then
      pass "behaviour: agent 'Task branch, git hooks, the kit', the fetch fails: non-zero, no checkout"
    else
      fail "behaviour: agent 'Task branch, git hooks, the kit', the fetch fails: non-zero, no checkout" "exit $agot; $acalls; $aout"
    fi
  else
    fail "behaviour: agent 'Task branch, git hooks, the kit' can be extracted (it asks ls-remote)"
  fi

  # ---- T-292 (decisions #445): the engine of the stage session is chosen by TEAMWRIGHT_AUTH ---------------------
  # Contract between the steps (the developer matches these names): the preflight 'The task fits this stage' gets
  # AUTH_VAR (vars.TEAMWRIGHT_AUTH), OAUTH_SET and ZAI_SET (booleans, secret != ''), and writes the validated mode as
  # the line TEAMWRIGHT_AUTH_MODE=<subscription|glm> to $GITHUB_ENV; 'The stage' reads TEAMWRIGHT_AUTH_MODE from the
  # job environment, gets CLAUDE_CODE_OAUTH_TOKEN and ZAI_API_KEY in its step env, and refuses any other mode.
  if grep -q 'ls-remote' "$tmp/fits.sh"; then
    # characterization (green today): subscription and a foreign value behave as before.
    T_AUTH=subscription T_OAUTH=true adrive "$tmp/fits.sh" 2 0
    if [ "$agot" = 0 ]; then pass "T-292 characterization: preflight subscription + OAUTH_SET=true: exit 0"; else fail "T-292 characterization: preflight subscription + OAUTH_SET=true: exit 0" "exit $agot; $aout"; fi
    T_AUTH=subscription T_OAUTH=false adrive "$tmp/fits.sh" 2 0
    if [ "$agot" != 0 ] && grep -q 'CLAUDE_CODE_OAUTH_TOKEN' <<<"$aout"; then pass "T-292 characterization: preflight subscription without the OAuth secret: non-zero, names CLAUDE_CODE_OAUTH_TOKEN"; else fail "T-292 characterization: preflight subscription without the OAuth secret: non-zero, names CLAUDE_CODE_OAUTH_TOKEN" "exit $agot; $aout"; fi
    T_AUTH=other T_OAUTH=true T_ZAI=true adrive "$tmp/fits.sh" 2 0
    if [ "$agot" != 0 ] && ! ahas '^git show'; then pass "T-292 characterization: preflight AUTH_VAR=other: non-zero, no git show"; else fail "T-292 characterization: preflight AUTH_VAR=other: non-zero, no git show" "exit $agot; $acalls; $aout"; fi
    # red today: the glm mode.
    T_AUTH=glm T_OAUTH=false T_ZAI=true adrive "$tmp/fits.sh" 2 0
    if [ "$agot" = 0 ] && ahas '^git show '; then pass "T-292 AC1/AC2: preflight glm + ZAI_SET=true + OAUTH_SET=false: exit 0, the record is read"; else fail "T-292 AC1/AC2: preflight glm + ZAI_SET=true + OAUTH_SET=false: exit 0, the record is read" "exit $agot; $acalls; $aout"; fi
    if grep -q -x 'TEAMWRIGHT_AUTH_MODE=glm' <<<"$aenv"; then pass "T-292 AC3: preflight glm writes TEAMWRIGHT_AUTH_MODE=glm to GITHUB_ENV"; else fail "T-292 AC3: preflight glm writes TEAMWRIGHT_AUTH_MODE=glm to GITHUB_ENV" "env file: $aenv"; fi
    T_AUTH=glm T_OAUTH=false T_ZAI=false adrive "$tmp/fits.sh" 2 0
    if [ "$agot" != 0 ] && grep -q 'ZAI_API_KEY' <<<"$aout" && ! ahas '^git show' && ! grep -q 'TEAMWRIGHT_AUTH_MODE' <<<"$aenv"; then
      pass "T-292 AC2: preflight glm without ZAI_API_KEY: non-zero, the message names ZAI_API_KEY, no git show, no mode written"
    else
      fail "T-292 AC2: preflight glm without ZAI_API_KEY: non-zero, the message names ZAI_API_KEY, no git show, no mode written" "exit $agot; $acalls; $aout; env: $aenv"
    fi
    T_AUTH=glm T_OAUTH=true T_ZAI=false adrive "$tmp/fits.sh" 2 0
    if [ "$agot" != 0 ] && grep -q 'ZAI_API_KEY' <<<"$aout"; then pass "T-292 AC2: preflight glm with only the OAuth secret set is refused (the OAuth secret does not count)"; else fail "T-292 AC2: preflight glm with only the OAuth secret set is refused (the OAuth secret does not count)" "exit $agot; $aout"; fi
    T_AUTH=subscription T_OAUTH=true adrive "$tmp/fits.sh" 2 0
    if grep -q -x 'TEAMWRIGHT_AUTH_MODE=subscription' <<<"$aenv"; then pass "T-292 AC3/AC6: preflight subscription writes TEAMWRIGHT_AUTH_MODE=subscription to GITHUB_ENV"; else fail "T-292 AC3/AC6: preflight subscription writes TEAMWRIGHT_AUTH_MODE=subscription to GITHUB_ENV" "env file: $aenv"; fi
    for bad in other GLM "glm " ""; do
      T_AUTH="$bad" T_OAUTH=true T_ZAI=true adrive "$tmp/fits.sh" 2 0
      if [ "$agot" != 0 ] && ! grep -q 'TEAMWRIGHT_AUTH_MODE' <<<"$aenv"; then pass "T-292 AC1: preflight AUTH_VAR='$bad' (both secrets set): refused, no mode written"; else fail "T-292 AC1: preflight AUTH_VAR='$bad' (both secrets set): refused, no mode written" "exit $agot; env: $aenv"; fi
    done
  fi

  # The Next stage dispatcher accepts the same two values (one line of teamwright-next.yml).
  if [ -s "$tmp/step.sh" ]; then
    T_AUTH=glm drive x IN_PROGRESS free 1 "" yes 1
    if [ "$bgot" = 0 ] && has 'gh workflow run teamwright-agent\.yml .*stage=implement'; then pass "T-292 AC1: Next stage with AUTH_VAR=glm dispatches the stage"; else fail "T-292 AC1: Next stage with AUTH_VAR=glm dispatches the stage" "exit $bgot; $bcalls; $bout"; fi
    for bad in other GLM ""; do
      T_AUTH="$bad" drive x IN_PROGRESS free 1 "" yes 1
      if [ "$bgot" != 0 ] && ! has 'gh workflow run teamwright-agent'; then pass "T-292 characterization: Next stage with AUTH_VAR='$bad': non-zero, no stage"; else fail "T-292 characterization: Next stage with AUTH_VAR='$bad': non-zero, no stage" "exit $bgot; $bcalls; $bout"; fi
    done
    T_AUTH=subscription drive x IN_PROGRESS free 1 "" yes 1
    if [ "$bgot" = 0 ] && has 'gh workflow run teamwright-agent\.yml .*stage=implement'; then pass "T-292 characterization: Next stage with AUTH_VAR=subscription dispatches the stage"; else fail "T-292 characterization: Next stage with AUTH_VAR=subscription dispatches the stage" "exit $bgot; $bcalls; $bout"; fi
  fi

  # 'The stage' body against a fake claude on PATH that dumps its environment and argv.
  astep "The stage" >"$tmp/stage.sh"
  # sdrive <mode> <oauth value|-> <zai value|->: '-' leaves the variable out. Sets $sgot, $scalled, $senv, $sargv.
  fake_oauth='oauth-fake-value-for-test-0001'
  fake_zai='zai-fake-value-for-test-0002'
  sdrive() {
    local d="$tmp/sdrive"
    rm -rf "$d"
    mkdir -p "$d/bin" "$d/out" "$d/rt" "$d/plugin"
    : >"$d/called"
    cat >"$d/bin/claude" <<'FAKE'
#!/usr/bin/env bash
echo called >>"$FAKE_DIR/called"
env >"$FAKE_DIR/env.dump"
printf '%s\n' "$@" >"$FAKE_DIR/argv.dump"
exit 0
FAKE
    chmod +x "$d/bin/claude"
    local -a vars=(PATH="$d/bin:/usr/bin:/bin" HOME="$d" FAKE_DIR="$d" TASK_ID=T-777 STAGE=implement MODEL=opus OUT="$d/out" RUNNER_TEMP="$d/rt"
      TEAMWRIGHT_PLUGIN_DIR="$d/plugin" SYSTEM_PROMPT=fake MCP_TIMEOUT=120000 GITHUB_ENV="$d/genv" GITHUB_PATH="$d/gpath" GITHUB_OUTPUT="$d/gout" GITHUB_STATE="$d/gstate")
    [ "$1" = - ] || vars+=(TEAMWRIGHT_AUTH_MODE="$1")
    [ "$2" = - ] || vars+=(CLAUDE_CODE_OAUTH_TOKEN="$2")
    [ "$3" = - ] || vars+=(ZAI_API_KEY="$3")
    (cd "$d" && env -i "${vars[@]}" bash "$tmp/stage.sh") >"$d/out.txt" 2>&1
    sgot=$?
    scalled="$(wc -l <"$d/called" | tr -d ' ')"
    senv="$(cat "$d/env.dump" 2>/dev/null || true)" sargv="$(cat "$d/argv.dump" 2>/dev/null || true)" sout="$(cat "$d/out.txt")"
  }
  svar() { local l; l="$(grep -x -e "$1=.*" <<<"$senv")" || return 0; l="${l%%$'\n'*}"; printf '%s\n' "${l#*=}"; }
  shas() { grep -q -x -e "$1" <<<"$senv"; }
  sunset() { ! grep -q -e "^$1=" <<<"$senv"; }
  if [ ! -s "$tmp/stage.sh" ] || ! grep -q 'claude -p' "$tmp/stage.sh"; then
    fail "T-292 behaviour: the 'The stage' script can be extracted (it runs claude -p)"
  else
    pass "T-292 behaviour: the 'The stage' script can be extracted (it runs claude -p)"
    # characterization (green today): subscription, only the OAuth secret in the step env.
    sdrive subscription "$fake_oauth" -
    if [ "$sgot" = 0 ] && [ "$scalled" = 1 ] && shas "CLAUDE_CODE_OAUTH_TOKEN=$fake_oauth" && sunset ANTHROPIC_AUTH_TOKEN && sunset ANTHROPIC_BASE_URL && sunset ZAI_API_KEY; then
      pass "T-292 characterization: stage in subscription mode: claude called once, OAuth token present, no ANTHROPIC_AUTH_TOKEN / ANTHROPIC_BASE_URL / ZAI_API_KEY"
    else
      fail "T-292 characterization: stage in subscription mode: claude called once, OAuth token present, no ANTHROPIC_AUTH_TOKEN / ANTHROPIC_BASE_URL / ZAI_API_KEY" "exit $sgot; calls $scalled; $sout; env: $(grep -E 'OAUTH|ANTHROPIC|ZAI' <<<"$senv")"
    fi
    if grep -q -x -e '--model' <<<"$sargv" && grep -q -x opus <<<"$(grep -A1 -x -e '--model' <<<"$sargv")"; then pass "T-292 characterization: stage subscription: --model is the dispatcher alias opus"; else fail "T-292 characterization: stage subscription: --model is the dispatcher alias opus" "$sargv"; fi
    # red today: subscription with the ZAI secret present in the step env (the job holds both secrets).
    sdrive subscription "$fake_oauth" "$fake_zai"
    if [ "$sgot" = 0 ] && [ "$scalled" = 1 ] && shas "CLAUDE_CODE_OAUTH_TOKEN=$fake_oauth" && sunset ZAI_API_KEY && sunset ANTHROPIC_AUTH_TOKEN && sunset ANTHROPIC_BASE_URL && sunset API_TIMEOUT_MS && sunset ANTHROPIC_DEFAULT_OPUS_MODEL && ! grep -q "$fake_zai" <<<"$senv$sargv"; then
      pass "T-292 AC6: stage subscription with ZAI_API_KEY in the step env: OAuth only, the z.ai key and the glm variables are not in the session"
    else
      fail "T-292 AC6: stage subscription with ZAI_API_KEY in the step env: OAuth only, the z.ai key and the glm variables are not in the session" "exit $sgot; calls $scalled; $sout; env: $(grep -E 'OAUTH|ANTHROPIC|ZAI|API_TIMEOUT' <<<"$senv")"
    fi
    # red today: glm.
    sdrive glm "$fake_oauth" "$fake_zai"
    if [ "$sgot" = 0 ] && [ "$scalled" = 1 ] \
      && shas 'ANTHROPIC_BASE_URL=https://api.z.ai/api/anthropic' && shas "ANTHROPIC_AUTH_TOKEN=$fake_zai" && shas 'API_TIMEOUT_MS=3000000' \
      && shas 'ANTHROPIC_DEFAULT_OPUS_MODEL=glm-5.4' && shas 'ANTHROPIC_DEFAULT_SONNET_MODEL=glm-5.4' && shas 'ANTHROPIC_DEFAULT_HAIKU_MODEL=glm-5.3-flash'; then
      pass "T-292 AC3: stage in glm mode: base URL, ANTHROPIC_AUTH_TOKEN = the ZAI value, API_TIMEOUT_MS, the three model mappings"
    else
      fail "T-292 AC3: stage in glm mode: base URL, ANTHROPIC_AUTH_TOKEN = the ZAI value, API_TIMEOUT_MS, the three model mappings" "exit $sgot; calls $scalled; $sout; env: $(grep -E 'OAUTH|ANTHROPIC|ZAI|API_TIMEOUT' <<<"$senv")"
    fi
    if [ "$scalled" = 1 ] && sunset CLAUDE_CODE_OAUTH_TOKEN && sunset ZAI_API_KEY && ! grep -q "$fake_oauth" <<<"$senv$sargv"; then
      pass "T-292 AC3: stage in glm mode (both secrets in the step env): no CLAUDE_CODE_OAUTH_TOKEN, no ZAI_API_KEY in the session"
    else
      fail "T-292 AC3: stage in glm mode (both secrets in the step env): no CLAUDE_CODE_OAUTH_TOKEN, no ZAI_API_KEY in the session" "calls $scalled; env: $(grep -E 'OAUTH|ZAI' <<<"$senv")"
    fi
    sdrive glm - "$fake_zai"
    if [ "$sgot" = 0 ] && [ "$scalled" = 1 ] && sunset CLAUDE_CODE_OAUTH_TOKEN && shas "ANTHROPIC_AUTH_TOKEN=$fake_zai"; then
      pass "T-292 AC3: stage in glm mode with no OAuth secret at all: runs, ANTHROPIC_AUTH_TOKEN set"
    else
      fail "T-292 AC3: stage in glm mode with no OAuth secret at all: runs, ANTHROPIC_AUTH_TOKEN set" "exit $sgot; calls $scalled; $sout"
    fi
    if ! grep -q "$fake_zai" <<<"$sargv"; then pass "T-292 AC3: stage glm: the ZAI value is in no argv"; else fail "T-292 AC3: stage glm: the ZAI value is in no argv" "$sargv"; fi
    if grep -q -x opus <<<"$(grep -A1 -x -e '--model' <<<"$sargv")" && ! grep -q -x -e 'glm-5.4' <<<"$sargv"; then pass "T-292 AC3: stage glm: --model is still the dispatcher alias opus"; else fail "T-292 AC3: stage glm: --model is still the dispatcher alias opus" "$sargv"; fi
    # unknown or missing mode: claude is never called (red today: it runs whatever the mode).
    for badmode in other GLM ""; do
      sdrive "$badmode" "$fake_oauth" "$fake_zai"
      if [ "$sgot" != 0 ] && [ "$scalled" = 0 ]; then pass "T-292 AC1: stage with TEAMWRIGHT_AUTH_MODE='$badmode': non-zero, claude never called"; else fail "T-292 AC1: stage with TEAMWRIGHT_AUTH_MODE='$badmode': non-zero, claude never called" "exit $sgot; calls $scalled; $sout"; fi
    done
    sdrive - "$fake_oauth" "$fake_zai"
    if [ "$sgot" != 0 ] && [ "$scalled" = 0 ]; then pass "T-292 AC1: stage with TEAMWRIGHT_AUTH_MODE unset: non-zero, claude never called"; else fail "T-292 AC1: stage with TEAMWRIGHT_AUTH_MODE unset: non-zero, claude never called" "exit $sgot; calls $scalled; $sout"; fi
  fi
fi

check "Makefile: check-contour-label runs this test and is part of check" \
  bash -c 'grep -q -x "check-contour-label:" "$1" && grep -q "scripts/ci/contour-label.test.sh" <<<"$(grep -A1 -x "check-contour-label:" "$1")" && grep -q "check-contour-label" <<<"$(grep -E "^check:" "$1")"' _ "$root/Makefile"

echo "contour-label.test: $passed passed, $failed failed"
[ "$failed" = 0 ]
