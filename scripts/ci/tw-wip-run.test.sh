#!/usr/bin/env bash
# T-199 (decisions #228, #241; docs/tasks/T-199.md): host test of the only CI read of a stage session,
# scripts/tw-wip-run [<commit>].
#
# THE CONTRACT THE DEVELOPER IMPLEMENTS (every line below is pinned by a case):
#
#   Branch. Run in a git working tree on branch tw/<ID>; <ID> comes from the branch, never from an
#   argument or the environment. <commit> (default HEAD) is the pushed commit, resolved with git to a
#   full sha. At most one argument: no option, no refspec, no empty word, no second word, a commit git
#   knows (the same shape as scripts/tw-wip-push [<commit>]).
#
#   gh argv. The program runs no gh command but these two templates, byte-exact (decides_on: literal):
#     LIST  run list --branch wip/<ID> --workflow ci.yml --json databaseId,headSha,status,conclusion,url,createdAt,startedAt --limit 20
#     VIEW  run view <databaseId> --json jobs,status,conclusion,headSha,url
#   LIST answers a JSON array, newest first; the run of the commit is the first element whose headSha
#   equals the full sha (a run of another sha is never taken). Its createdAt is ISO 8601 UTC
#   (2026-11-04T10:00:00Z). Its startedAt is ISO 8601 UTC too, or absent, null or empty; a present
#   startedAt that is not a timestamp (a word such as yesterday, a number, 0 included) is not the JSON
#   shape (exit 5).
#   VIEW is called only for a completed run that is not green, with the databaseId of that run; its
#   "jobs" array holds {name, conclusion}.
#
#   Wait. TW_WIP_RUN_WINDOW seconds (whole seconds) (default 540: under the 10-minute Bash limit) is the time one call
#   waits; TW_WIP_RUN_POLL seconds (default 30; a fraction is allowed) is the time between two LISTs.
#   Within the window the program lists again while there is no run for the sha or the run is not
#   completed; a completed run ends the wait at once.
#
#   Ceiling. TW_WIP_RUN_CEILING minutes (whole minutes) is the overall wait for one run, across calls;
#   the program holds no state, it reads the run's age from every listing: the younger of its startedAt
#   and its createdAt (T-254: a re-run that started gets its own window). A startedAt that is absent,
#   null, empty or not younger than createdAt (gh's zero time 0001-01-01T00:00:00Z included) leaves the
#   createdAt clock. On every LIST, when the run of the sha is not completed and its age is at least
#   CEILING minutes, the program exits 6 at once (no further LIST, no VIEW). A completed run is green
#   or red at any age. The default is the launch sentence's number, the one source: with
#   TW_WIP_RUN_CEILING unset, a run N-1 minutes old is pending (3) and one N minutes 30 s old is past
#   the ceiling (6), N read from the sentence (below).
#
#   Exit codes and output:
#     0  completed, conclusion success. stdout holds the line  CI: <url> @ <full sha>
#     1  completed, conclusion not success (failure, cancelled, timed_out, ...). stdout holds one line
#        FAILED JOB: <name>  for each job whose conclusion is failure, cancelled, timed_out or
#        startup_failure (FAILED JOB: <unnamed job>  when its name is missing or empty), and no job
#        that did not fail; <name> is on one line whatever the name holds (each run of spaces, tabs or
#        newlines inside it is one space, its ends trimmed), so a name holding a newline is still one
#        FAILED JOB: line; stdout holds no line that starts with  CI:
#     2  refused (branch, argument, pause, not a commit, not a git tree, a TW_WIP_RUN_CEILING that is
#        not whole minutes); gh is never called
#     3  the window ended with the run of the sha not completed (queued, in_progress, ...) and under
#        the ceiling; the output holds the run's url, and no line that starts with  CI:
#     4  the window ended with no run for the sha; the output holds the full sha
#     5  gh failed (non-zero exit) on either call, or its answer is not the JSON shape above (a run of
#        the sha with a missing or unparsable createdAt included, or with a startedAt that is present
#        and not a timestamp; an absent, null or empty startedAt is the createdAt clock, never 5)
#     6  the run of the sha is not completed and passed the ceiling; the output holds the run's url
#        and the word "ceiling", and no line that starts with  CI:
#   TEAMWRIGHT_PAUSE (the tree's root, the main tree's root, $TEAMWRIGHT_PAUSE_FILE) refuses with 2.
#
#   Launch sentence (scripts/tw-launch, byte-exact in scripts/ci/tw-wip-push.test.sh section D; its
#   90-minute is the ceiling's one source, see Ceiling: scripts/tw-launch --print-args run against a
#   fake kit holds 'exit 6: the run passed the <N>-minute wait ceiling' exactly once, and the program's
#   default equals N):
#     CI is read only through scripts/tw-wip-run, run from this worktree; gh itself stays denied. It
#     waits for the run of the pushed commit and exits 3 while the run is still pending: call it again
#     in the same stage. End the stage only with a CI: <run> @ <sha> line in ## Tests, a red run with
#     its failed jobs named, or an escalation that names why no result came (exit 4: no run for the
#     sha; exit 5: gh failed; exit 6: the run passed the 90-minute wait ceiling); never with a note
#     that CI is unread.
#
#   Environment (T-254). No repository or config override reaches gh: GIT_DIR, GIT_WORK_TREE,
#   GIT_COMMON_DIR, GIT_INDEX_FILE, GIT_PREFIX, GIT_CONFIG_PARAMETERS, GIT_CONFIG_COUNT and GH_REPO are
#   unset before the first gh call, whatever the caller's environment holds (the fake gh logs these
#   eight names per call: a planted value turns up there, and GIT_DIR alone turns the run into exit 2).
#
# T-205 (decisions #350) adds, pinned by the cases of section (7) to (9) below:
#   Contour mode. Branch task/<ID> is accepted only when GITHUB_ACTIONS is exactly 'true' and TASK_ID is
#   byte-equal to the <ID> of the branch; otherwise exit 2, gh never called. Branch tw/<ID> is accepted
#   always, GITHUB_ACTIONS and TASK_ID ignored. Every other branch shape stays refused (exit 2).
#   LOG template (third, byte-exact, no --repo):  run view <databaseId> --log-failed
#   On red: calls are LIST, VIEW <id>, LOG <id> in that order, LOG once. Nothing reaches stdout until LOG
#   has answered. Then RED, FAILED JOB lines, and the last 200 lines of LOG's stdout, each as
#   'LOG: <line>' (so no line of a red answer starts with 'CI:'). An empty log is not an error (exit 1).
#   LOG exits non-zero: exit 5, no FAILED JOB and no LOG line. LOG is never called for green, pending,
#   no run, ceiling, or when VIEW failed.
#
# Safety: the script under test is COPIED into a temporary git repository (no remote) and run from
# there; `gh` is a fake first on PATH that records its argv, logs the eight environment names above
# and prints canned JSON; nothing reaches the network and the real gh is never run. scripts/tw-launch
# runs once, dry (--print-args) against a fake kit under the temporary directory: no session starts.
#
# Outside the contract: the wording of messages, stderr versus stdout for refusals, how often the
# program lists beyond what each case pins.
#
# Usage: scripts/ci/tw-wip-run.test.sh   (host bash, git)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/tw-wip-run"
for t in git timeout date; do
  command -v "$t" >/dev/null 2>&1 || { echo "tw-wip-run.test: cannot run: $t missing" >&2; exit 3; }
done
tmp="$(mktemp -d)" || { echo "tw-wip-run.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX TEAMWRIGHT_PAUSE_FILE
unset TW_WIP_RUN_POLL TW_WIP_RUN_WINDOW TW_WIP_RUN_CEILING GH_REPO GH_TOKEN CEILING GITHUB_ACTIONS TASK_ID
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@example.com
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@example.com
export GIT_TERMINAL_PROMPT=0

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

# ---- The fake gh: records its argv (one line per call) and its environment (one file per call), answers
# from files -----------------------------------------------------------------------------------------
# $FAKE_GH_DIR/list.<n>.json and view.<id>.<n>.json: the n-th call of that kind prints file n, or the
# last one below n. $FAKE_GH_DIR/fail.list and fail.view: that kind exits 1 (once per call, always).
# 'run view <id> --log-failed' (exactly four words) is kind log: log.<id>.<n>.txt, fail.log (prints a
# partial stdout line before it exits 1). Any other argv exits 64.
# T-254: $FAKE_GH_DIR/env.<n> (the n-th call of any kind) holds one line per name of the eight the
# program unsets: NAME when it is absent, NAME=<value> when it is set (a targeted log, no env dump).
mkdir -p "$tmp/fake"
cat >"$tmp/fake/gh" <<'FAKE'
#!/usr/bin/env bash
d="${FAKE_GH_DIR:?}"
printf '%s\n' "$*" >>"$d/calls"
e=$(( $(cat "$d/n.env" 2>/dev/null || echo 0) + 1 ))
echo "$e" >"$d/n.env"
{
  for v in GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GH_REPO; do
    if [ -z "${!v+x}" ]; then printf '%s\n' "$v"; else printf '%s=%s\n' "$v" "${!v}"; fi
  done
} >>"$d/env.$e"
case "$1 $2" in
  "run list") pre=list ;;
  "run view") if [ "$#" -eq 4 ] && [ "$4" = "--log-failed" ]; then pre="log.$3"; ext=txt; else pre="view.$3"; fi ;;
  *) echo "fake gh: unexpected command: $*" >&2; exit 64 ;;
esac
kind="${pre%%.*}"
ext="${ext:-json}"
if [ -e "$d/fail.$kind" ]; then
  [ "$kind" != log ] || echo "partial log line"
  echo "gh: simulated failure" >&2
  exit 1
fi
n=$(( $(cat "$d/n.$pre" 2>/dev/null || echo 0) + 1 ))
echo "$n" >"$d/n.$pre"
while [ "$n" -ge 1 ]; do
  if [ -f "$d/$pre.$n.$ext" ]; then cat "$d/$pre.$n.$ext"; exit 0; fi
  n=$((n - 1))
done
echo "fake gh: no canned answer for $pre" >&2
exit 65
FAKE
chmod +x "$tmp/fake/gh"

# repo <case> [branch]: a temporary repository on the branch, two commits; sets $repo $ghd $bin $sha
# (HEAD) $sha1 (HEAD~1) $wipid. The script is copied in; a missing script stays missing.
repo() {
  local d="$tmp/$1" br="${2:-tw/T-999}"
  mkdir -p "$d/bin" "$d/gh" "$d/repo/scripts"
  repo="$d/repo"
  ghd="$d/gh"
  bin="$d/bin"
  wipid="${br#*/}"
  cp -p "$tmp/fake/gh" "$bin/gh"
  git init -q -b main "$repo"
  printf 'one\n' >"$repo/file"
  git -C "$repo" add file
  git -C "$repo" commit -q -m "chore: one"
  git -C "$repo" switch -q -c "$br"
  printf 'two\n' >"$repo/file"
  git -C "$repo" commit -q -am "T-999 two"
  sha="$(git -C "$repo" rev-parse HEAD)"
  sha1="$(git -C "$repo" rev-parse HEAD~1)"
  [ ! -e "$script" ] || cp -p "$script" "$repo/scripts/tw-wip-run"
}

# ago <seconds>: the ISO 8601 UTC time that many seconds before now (gh's createdAt form).
ago() { date -u -d "@$(($(date +%s) - $1))" +%Y-%m-%dT%H:%M:%SZ; }

# obj <id> <sha> <status> <conclusion> [<createdAt> [<startedAt raw JSON>]]: one run object (createdAt
# default: a minute ago, well under the ceiling). T-254: the sixth argument is raw JSON (null, "" or a
# quoted timestamp: pass the quotes), appended as "startedAt":<raw>; not given, the key is absent, so
# every case written before keeps the createdAt clock. list <obj>...: the array.
obj() {
  local started=""
  [ "$#" -lt 6 ] || started=',"startedAt":'"$6"
  printf '{"databaseId":%s,"headSha":"%s","status":"%s","conclusion":"%s","url":"https://example.com/runs/%s","createdAt":"%s"%s}' \
    "$1" "$2" "$3" "$4" "$1" "${5:-$(ago 60)}" "$started"
}
list() {
  local out="[" sep=""
  for o in "$@"; do out="$out$sep$o"; sep=","; done
  printf '%s]' "$out"
}
put_list() { printf '%s' "$2" >"$ghd/list.$1.json"; } # <n> <json>
put_view() { printf '%s' "$3" >"$ghd/view.$1.$2.json"; } # <id> <n> <json>
put_log() { printf '%s' "$3" >"$ghd/log.$1.$2.txt"; } # <id> <n> <text> (the caller adds the final newline)

# run_it [args...]: runs the copied script in $repo with the fake gh first on PATH, a short window.
# $CEILING, when set, becomes TW_WIP_RUN_CEILING; $CGHA / $CTID, when set (even empty), become
# GITHUB_ACTIONS / TASK_ID (the contour's marker and job id). Sets $out (stdout), $err (stderr), $got, $took
# (whole seconds the run took).
run_it() {
  local t0=$SECONDS
  out="$(cd "$repo" && { [ -z "${CEILING+x}" ] || export TW_WIP_RUN_CEILING="$CEILING"; } \
    && { [ -z "${CGHA+x}" ] || export GITHUB_ACTIONS="$CGHA"; } \
    && { [ -z "${CTID+x}" ] || export TASK_ID="$CTID"; } \
    && PATH="$bin:$PATH" FAKE_GH_DIR="$ghd" TW_WIP_RUN_POLL="${POLL:-0.1}" \
    TW_WIP_RUN_WINDOW="${WINDOW:-2}" timeout 30 scripts/tw-wip-run "$@" 2>"$tmp/err" </dev/null)"
  got=$?
  took=$((SECONDS - t0))
  err="$(cat "$tmp/err")"
}

bad=""
need() { [ "$2" = "$3" ] || bad="$bad${bad:+; }$1: got [$2] want [$3]"; } # <what> <got> <want>
verdict() {
  if [ -z "$bad" ]; then pass "$1"; else fail "$1" "$bad"$'\n'"stdout: $out"$'\n'"stderr: $err"; fi
  bad=""
}
has_line() { grep -qxF -- "$1" <<<"$out"; }
all_text() { printf '%s\n%s\n' "$out" "$err"; }
# has_text <fixed string>: the combined output holds it. T-234 / F-035: the text check must not pipe the
# writer into an early-exit reader (a reader that stops at the match gives the writer SIGPIPE, and pipefail
# fails the check although the text is there); the padded round below pins it.
has_text() { grep -qF -- "$1" <<<"$(all_text)"; }
ncalls() { # <prefix>: lines of the calls file starting with it
  local n
  n="$({ grep -c -- "^$1" "$ghd/calls" 2>/dev/null || :; })"
  echo "${n:-0}"
}

# argv_ok: every recorded gh call is one of the three owned templates (byte-exact, decides_on: literal).
argv_ok() {
  if [ ! -f "$ghd/calls" ]; then bad="$bad${bad:+; }gh was never called"; return; fi
  local line stray=""
  local tmpl_list="run list --branch wip/$wipid --workflow ci.yml --json databaseId,headSha,status,conclusion,url,createdAt,startedAt --limit 20"
  while IFS= read -r line; do
    [ "$line" = "$tmpl_list" ] && continue
    [[ "$line" =~ ^run\ view\ [0-9]+\ --json\ jobs,status,conclusion,headSha,url$ ]] && continue
    [[ "$line" =~ ^run\ view\ [0-9]+\ --log-failed$ ]] && continue
    stray="$stray[$line] "
  done <"$ghd/calls"
  [ -z "$stray" ] || bad="$bad${bad:+; }gh argv outside the three templates: $stray"
}
no_ci_line() { # stdout has no line that starts with "CI:"
  if grep -q '^CI:' <<<"$out"; then bad="$bad${bad:+; }a CI: line was printed"; fi
}

# ==== (2) green: the run of the pushed sha, not another one ======================================
repo g-green
put_list 1 "$(list "$(obj 201 "$sha1" completed success)" "$(obj 202 "$sha" completed success)")"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no line 'CI: <url> @ <sha>' for the run of HEAD"
argv_ok
need "view calls on a green run" "$(ncalls 'run view')" 0
verdict "green: completed success for HEAD prints CI: <url> @ <sha>, exit 0, only the list template"

# The ID in the argv comes from the branch.
repo g-green-other-id tw/T-998
put_list 1 "$(list "$(obj 301 "$sha" completed success)")"
run_it
need "exit" "$got" 0
argv_ok
verdict "argv names wip/<ID> of the current branch (tw/T-998 -> wip/T-998)"

# An explicit commit selects that commit's run, as the full sha.
repo g-arg-commit
put_list 1 "$(list "$(obj 302 "$sha" in_progress "")" "$(obj 301 "$sha1" completed success)")"
run_it HEAD~1
need "exit" "$got" 0
has_line "CI: https://example.com/runs/301 @ $sha1" || bad="$bad${bad:+; }no CI: line for the explicit commit"
argv_ok
verdict "green: an explicit commit argument selects the run of that commit"

# ==== (3) red: exit 1, the failed jobs named, no CI: line ==========================================
repo r-red
put_list 1 "$(list "$(obj 201 "$sha1" completed success)" "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"windows","status":"completed","conclusion":"failure","steps":[{"name":"Build","conclusion":"failure"}]},{"name":"core-linux","status":"completed","conclusion":"failure"},{"name":"lint","status":"completed","conclusion":"success"},{"name":"smoke","status":"completed","conclusion":"skipped"},{"name":"msi","status":"completed","conclusion":"timed_out"},{"name":"setup","status":"completed","conclusion":"startup_failure"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }failed job windows not named"
has_line "FAILED JOB: core-linux" || bad="$bad${bad:+; }failed job core-linux not named"
has_line "FAILED JOB: msi" || bad="$bad${bad:+; }timed_out job msi not named"
has_line "FAILED JOB: setup" || bad="$bad${bad:+; }startup_failure job setup not named"
has_line "FAILED JOB: lint" && bad="$bad${bad:+; }a green job named as failed"
has_line "FAILED JOB: smoke" && bad="$bad${bad:+; }a skipped job named as failed"
no_ci_line
argv_ok
grep -qxF "run view 202 --json jobs,status,conclusion,headSha,url" "$ghd/calls" 2>/dev/null \
  || bad="$bad${bad:+; }no 'run view 202 --json jobs,status,conclusion,headSha,url' (the run of HEAD)"
need "exit differs from green and pending" "$([ "$got" -ne 0 ] && [ "$got" -ne 3 ] && echo ok)" ok
verdict "red: completed failure exits 1 and names each failed job, none other, view of the run of HEAD"

repo r-cancelled
put_list 1 "$(list "$(obj 202 "$sha" completed cancelled)")"
put_view 202 1 '{"status":"completed","conclusion":"cancelled","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"windows","conclusion":"cancelled"},{"name":"lint","conclusion":"success"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }cancelled job windows not named"
no_ci_line
argv_ok
verdict "red: a cancelled run is red (exit 1), not green"

# T-262 (AC 2, characterization: green on today's script, pinned so the job split cannot change it): on wip/<ID> the
# gate job is skipped (its if: is false there) and the job gate-wip runs make check. A red gate-wip turns the run's
# conclusion red, so the answer is exit 1, the failed job named is the wip gate, the skipped gate and the green
# windows job are not named, and no CI: line is printed (a skipped job is not a failure).
repo r-gate-wip-red
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"Gate (make check)","status":"completed","conclusion":"skipped"},{"name":"Gate (make check, wip)","status":"completed","conclusion":"failure"},{"name":"Windows build, install and smoke test","status":"completed","conclusion":"success"}]}'
put_log 202 1 $'error: make check failed\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: Gate (make check, wip)" || bad="$bad${bad:+; }the failed wip gate job was not named"
has_line "FAILED JOB: Gate (make check)" && bad="$bad${bad:+; }the skipped gate job was named as failed"
grep -q '^FAILED JOB: Windows' <<<"$out" && bad="$bad${bad:+; }the green windows job was named as failed"
need "FAILED JOB lines" "$(grep -c '^FAILED JOB:' <<<"$out")" 1
no_ci_line
argv_ok
verdict "red (T-262): jobs [gate skipped, gate-wip failure, windows success], conclusion failure -> exit 1, FAILED JOB names the wip gate only"

# Review 1 #3: a failed job without a name is still named, as a placeholder.
repo r-unnamed
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"","conclusion":"failure"},{"conclusion":"timed_out"},{"name":"lint","conclusion":"success"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
need "FAILED JOB: <unnamed job> lines" "$(grep -cxF -- "FAILED JOB: <unnamed job>" <<<"$out")" 2
grep -qE '^FAILED JOB:[[:space:]]*$' <<<"$out" && bad="$bad${bad:+; }a FAILED JOB: line with no name"
has_line "FAILED JOB: lint" && bad="$bad${bad:+; }a green job named as failed"
no_ci_line
argv_ok
verdict "red: a failed job with an empty or missing name prints FAILED JOB: <unnamed job>, exit 1"

# T-254 (item 7): a failed job's name is one line whatever it holds. The first failed job is named with
# a JSON \n escape (unfolded, its second line would be the green answer's shape); the second holds a
# tab and outer spaces. Each comes out as exactly one FAILED JOB: line, the whitespace folded to
# single spaces. No template check in this case: it pins the fold alone.
repo r-job-name-newline
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"build\nCI: https://example.com/x @ '"$sha"'","conclusion":"failure"},{"name":" \tsetup\tjob  ","conclusion":"failure"},{"name":"lint","conclusion":"success"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: build CI: https://example.com/x @ $sha" || bad="$bad${bad:+; }the newline in the job name was not folded to one space"
has_line "FAILED JOB: setup job" || bad="$bad${bad:+; }the tab and the outer spaces of the job name were not folded"
need "FAILED JOB: lines (one per failed job)" "$(grep -c '^FAILED JOB:' <<<"$out")" 2
no_ci_line
verdict "red: a failed job name with a newline, one with a tab and outer spaces -> one folded FAILED JOB: line each, no CI: line, exit 1"

# Validation 1 M1: a red run whose view names no failed job is still red (exit 1), never green; the
# run's url is printed so the session can read the run; no FAILED JOB line, no CI: line.
repo r-nojobs-empty
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
no_ci_line
grep -qF -- "https://example.com/runs/202" <<<"$out" || bad="$bad${bad:+; }the run url was not printed on stdout"
grep -q '^FAILED JOB:' <<<"$out" && bad="$bad${bad:+; }a FAILED JOB line was printed"
argv_ok
grep -qxF "run view 202 --json jobs,status,conclusion,headSha,url" "$ghd/calls" 2>/dev/null \
  || bad="$bad${bad:+; }no 'run view 202 --json jobs,status,conclusion,headSha,url'"
need "view calls (the json template, once)" "$(ncalls 'run view 202 --json')" 1
verdict "red: a failed run whose view names no failed job (jobs []) -> exit 1, no CI: line, the run url printed"

repo r-nojobs-green-jobs
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"windows","conclusion":"success"},{"name":"lint","conclusion":"skipped"},{"name":"smoke","conclusion":"neutral"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
no_ci_line
grep -qF -- "https://example.com/runs/202" <<<"$out" || bad="$bad${bad:+; }the run url was not printed on stdout"
grep -q '^FAILED JOB:' <<<"$out" && bad="$bad${bad:+; }a green or skipped job named as failed"
argv_ok
grep -qxF "run view 202 --json jobs,status,conclusion,headSha,url" "$ghd/calls" 2>/dev/null \
  || bad="$bad${bad:+; }no 'run view 202 --json jobs,status,conclusion,headSha,url'"
verdict "red: a failed run whose jobs are all success/skipped/neutral -> exit 1, no CI: line, the run url printed"

# ==== (4) in_progress then success: waits, no early exit ===========================================
repo w-wait
WINDOW=8 # a long window: the run succeeds inside it, so the case ends early
put_list 1 "$(list "$(obj 202 "$sha" in_progress "")")"
put_list 2 "$(list "$(obj 202 "$sha" in_progress "")")"
put_list 3 "$(list "$(obj 202 "$sha" completed success)")"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line after the wait"
need "list calls" "$(ncalls 'run list')" 3
argv_ok
verdict "wait: in_progress, in_progress, success -> three lists, exit 0 with the CI: line"
unset WINDOW

# The run of the commit appears late (the push has just happened).
repo w-late-run
WINDOW=8 # a long window: the run succeeds inside it, so the case ends early
put_list 1 "[]"
put_list 2 "$(list "$(obj 201 "$sha1" completed success)")"
put_list 3 "$(list "$(obj 202 "$sha" queued "")" "$(obj 201 "$sha1" completed success)")"
put_list 4 "$(list "$(obj 202 "$sha" completed success)" "$(obj 201 "$sha1" completed success)")"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line for the late run"
argv_ok
verdict "wait: no run, then only another sha's run, then queued, then success -> exit 0"
unset WINDOW

# ==== (5) after the window: pending (3) and no run (4) are two distinct results ==================
repo p-pending
put_list 1 "$(list "$(obj 202 "$sha" in_progress "")")"
run_it
need "exit" "$got" 3
has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
no_ci_line
[ "$(ncalls 'run list')" -ge 2 ] || bad="$bad${bad:+; }it did not poll again inside the window"
argv_ok
verdict "pending: the run is in_progress at the window's end -> exit 3 naming the run, polled more than once"

# T-234 / F-035: the padded round. The text check (has_text) runs 30 times on the real outputs of the case
# above with ~400 KB after the match; the verdict must not depend on how much follows the match. Red
# through `all_text | grep -qF` (the reader stops at the match, the writer gets SIGPIPE, pipefail fails
# the check), green through a here-string.
real_out="$out"
real_err="$err"
pad="$(head -c 400000 /dev/zero | tr '\0' 'x')"
err="$real_err"$'\n'"$pad"
misses=0
for _ in $(seq 1 30); do
  has_text "https://example.com/runs/202" || misses=$((misses + 1))
done
out="$real_out"
err="$real_err"
need "padded rounds (of 30) in which the text check missed a present text" "$misses" 0
verdict "padded: has_text finds the run url 30 times with 400 KB after the match (no pipe into an early reader)"

repo p-queued
put_list 1 "$(list "$(obj 202 "$sha" queued "")")"
run_it
need "exit" "$got" 3
no_ci_line
argv_ok
verdict "pending: a queued run is pending (exit 3), not green and not a missing run"

repo n-no-run
put_list 1 "[]"
run_it
need "exit" "$got" 4
has_text "$sha" || bad="$bad${bad:+; }the output does not name the sha"
no_ci_line
[ "$(ncalls 'run list')" -ge 2 ] || bad="$bad${bad:+; }it did not poll again inside the window"
argv_ok
verdict "no run: an empty list for the whole window -> exit 4 naming the sha (the paths-ignore case)"

repo n-other-sha
put_list 1 "$(list "$(obj 201 "$sha1" completed success)")"
run_it
need "exit" "$got" 4
no_ci_line
argv_ok
verdict "no run: a green run of another sha is not the run of HEAD -> exit 4, no CI: line"

# ==== the wait ceiling (review 1 #1): read from the run's createdAt, exit 6 at once ===============
# ceiling_hit <case>: exit 6, the url and "ceiling" in the output, no CI: line, no view, and it
# returned without waiting out the window (WINDOW=8 in these cases: a program that waits would exit 3
# after 8 s).
ceiling_hit() {
  need "exit" "$got" 6
  has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the output does not name the run"
  grep -qi "ceiling" <<<"$(all_text)" || bad="$bad${bad:+; }the output does not say the wait ceiling passed"
  no_ci_line
  need "view calls" "$(ncalls 'run view')" 0
  [ "$took" -lt 5 ] || bad="$bad${bad:+; }it waited ${took}s, not at once"
  argv_ok
}

# T-254: ceiling_at_once <LIST calls> is ceiling_hit without the template check and without the
# wall-clock bound (T-270 r1#5): exit 6, the url and "ceiling" in the output, no CI: line, no view, and
# exactly that many LISTs (1: the first list ended the call).
ceiling_at_once() {
  need "exit" "$got" 6
  has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the output does not name the run"
  grep -qi "ceiling" <<<"$(all_text)" || bad="$bad${bad:+; }the output does not say the wait ceiling passed"
  no_ci_line
  need "view calls" "$(ncalls 'run view')" 0
  need "list calls" "$(ncalls 'run list')" "$1"
}

repo c-old-in-progress
WINDOW=8
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((91 * 60)))")")"
run_it
ceiling_hit
need "list calls" "$(ncalls 'run list')" 1
verdict "ceiling: in_progress, created 91 min ago (default ceiling 90) -> exit 6 at the first list, url named, no view"
unset WINDOW

repo c-old-queued
WINDOW=8
put_list 1 "$(list "$(obj 202 "$sha" queued "" "$(ago $((3 * 3600)))")")"
run_it
ceiling_hit
verdict "ceiling: queued, created 3 h ago -> exit 6, not pending"
unset WINDOW

# On every listing, not only the first: the run of the sha appears on the second list, already old.
repo c-later-list
WINDOW=8
put_list 1 "[]"
put_list 2 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((2 * 3600)))")")"
run_it
ceiling_hit
need "list calls" "$(ncalls 'run list')" 2
verdict "ceiling: no run, then an in_progress run created 2 h ago -> exit 6 at the second list"
unset WINDOW

# The run of the sha is judged, not another sha's old run.
repo c-other-sha-old
put_list 1 "$(list "$(obj 202 "$sha" in_progress "")" "$(obj 201 "$sha1" in_progress "" "$(ago $((5 * 3600)))")")"
run_it
need "exit" "$got" 3
has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
no_ci_line
argv_ok
verdict "ceiling: another sha's run is 5 h old, the run of HEAD 1 min -> exit 3, not 6"

repo c-under
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((89 * 60)))")")"
run_it
need "exit" "$got" 3
has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
no_ci_line
argv_ok
verdict "ceiling: in_progress, created 89 min ago -> still pending at the window's end (exit 3)"

repo c-old-green
put_list 1 "$(list "$(obj 202 "$sha" completed success "$(ago $((4 * 3600)))")")"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line for an old green run"
argv_ok
verdict "ceiling: completed success created 4 h ago -> green (exit 0), age does not matter"

repo c-old-red
put_list 1 "$(list "$(obj 202 "$sha" completed failure "$(ago $((4 * 3600)))")")"
put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"windows","conclusion":"failure"}]}'
put_log 202 1 $'error: a failed step\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }failed job windows not named"
no_ci_line
argv_ok
verdict "ceiling: completed failure created 4 h ago -> red (exit 1) with the job named, not 6"

# A custom ceiling is honoured, both ways.
repo c-custom-hit
WINDOW=8
CEILING=1
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago 120)")")"
run_it
ceiling_hit
verdict "ceiling: TW_WIP_RUN_CEILING=1, created 2 min ago -> exit 6"
unset WINDOW CEILING

repo c-custom-under
CEILING=1
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago 10)")")"
run_it
need "exit" "$got" 3
no_ci_line
argv_ok
verdict "ceiling: TW_WIP_RUN_CEILING=1, created 10 s ago -> exit 3"
unset CEILING

repo c-custom-high
CEILING=300
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((91 * 60)))")")"
run_it
need "exit" "$got" 3
no_ci_line
argv_ok
verdict "ceiling: TW_WIP_RUN_CEILING=300, created 91 min ago -> exit 3 (the default 90 is not used)"
unset CEILING

# T-254 (decisions #432; items 5 and 6): the clock and the ceiling's one source. A run ages from the
# younger of its startedAt and its createdAt (createdAt is kept by a re-run, so a re-run asked more
# than 90 min after the first attempt's creation used to read 6 at once; T-199 r2#5). The cases from
# here to the end of this section check the exit code, the output and the LIST count only
# (ceiling_at_once: no template check, no wall-clock bound): the ones that are green before the clock
# changes stay attributable to it. The template's startedAt is pinned by every argv_ok, calls_are and
# ceiling_hit case above.
repo c-rerun-started-inside
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((3 * 3600)))" "\"$(ago 300)\"")")"
run_it
need "exit" "$got" 3
has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
no_ci_line
[ "$(ncalls 'run list')" -ge 2 ] || bad="$bad${bad:+; }it did not poll again inside the window"
verdict "clock: created 3 h ago, startedAt 5 min ago, in_progress -> exit 3 (a started re-run gets its own window), not 6"

# A null startedAt ages as createdAt: never 5, and an old run still ends at once.
repo c-started-null
put_list 1 "$(list "$(obj 202 "$sha" queued "" "$(ago $((3 * 3600)))" null)")"
run_it
ceiling_at_once 1
verdict "clock: startedAt null on a queued run created 3 h ago -> exit 6 (the createdAt clock), not 5"

# An empty startedAt ages as createdAt too: never 5.
repo c-started-empty
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((91 * 60)))" '""')")"
run_it
ceiling_at_once 1
verdict "clock: startedAt \"\" on an in_progress run created 91 min ago -> exit 6 (the createdAt clock), not 5"

# gh's zero time (its Go structs hold a non-pointer time.Time, which marshals as 0001-01-01T00:00:00Z)
# is a timestamp whose age always loses to createdAt's: it must not end a queued run at once.
repo c-started-zero
put_list 1 "$(list "$(obj 202 "$sha" queued "" "$(ago 60)" '"0001-01-01T00:00:00Z"')")"
run_it
need "exit" "$got" 3
has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
no_ci_line
[ "$(ncalls 'run list')" -ge 2 ] || bad="$bad${bad:+; }it did not poll again inside the window"
verdict "clock: startedAt 0001-01-01T00:00:00Z on a queued run created 1 min ago -> exit 3 (the zero time leaves the createdAt clock), not 6"

# The ceiling applies to the startedAt clock: a re-run started 100 min ago is past it at the first list.
repo c-rerun-started-past
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((5 * 3600)))" "\"$(ago $((100 * 60)))\"")")"
run_it
ceiling_at_once 1
verdict "clock: created 5 h ago, startedAt 100 min ago, in_progress -> exit 6 at the first list (the ceiling applies to the startedAt clock)"

# T-254 (item 5): the ceiling has one source, the launch sentence's number. scripts/tw-launch
# --print-args runs for real against a fake kit this test builds (there is no installed kit here and the
# gate job installs none); N is the number of the fragment below, which must occur exactly once on the
# raw output. Then two runs with TW_WIP_RUN_CEILING unset prove the program's default equal to N by
# behaviour: N-1 minutes old is pending (a default of N-1 would end it), N minutes 30 s old is past the
# ceiling at the first list (a default of N+1 would keep it pending; a slow harness only raises the
# age). Nothing reads a program's text.
kit="$tmp/kit"
mkdir -p "$kit/scripts"
cat >"$kit/scripts/tw-parallel.py" <<'KIT'
DEFAULT_ARGS = ["--permission-mode", "acceptEdits", "--allowedTools", "Bash Read",
                "--disallowedTools", "Bash(git push:*) Bash(git merge:*) Bash(gh:*)",
                "--append-system-prompt", "AUTONOMOUS RUN. Stop on a question. Do not push, do not merge. The end."]
KIT
lout="$(TEAMWRIGHT_KIT_DIR="$kit" timeout 30 "$root/scripts/tw-launch" --print-args 2>"$tmp/launch.err" </dev/null)"
lgot=$?
lerr="$(cat "$tmp/launch.err")"
mapfile -t frags < <(grep -oE 'exit 6: the run passed the [0-9]+-minute wait ceiling' <<<"$lout")
need "exit of scripts/tw-launch --print-args against a fake kit" "$lgot" 0
[ "$lgot" -eq 0 ] || bad="$bad${bad:+; }its stderr: $lerr"
need "occurrences of 'exit 6: the run passed the <N>-minute wait ceiling' in its output" "${#frags[@]}" 1
N=""
[ "${#frags[@]}" -eq 1 ] && [[ "${frags[0]}" =~ ([0-9]+)-minute ]] && N="${BASH_REMATCH[1]}"
verdict "launch sentence: scripts/tw-launch --print-args (fake kit) holds 'exit 6: the run passed the <N>-minute wait ceiling' exactly once"
if [ -n "$N" ]; then
  repo s-ceiling-default-under
  put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((N * 60 - 60)))")")"
  run_it
  need "exit" "$got" 3
  has_text "https://example.com/runs/202" || bad="$bad${bad:+; }the pending output does not name the run"
  no_ci_line
  verdict "ceiling default: TW_WIP_RUN_CEILING unset, created $((N - 1)) min ago -> exit 3 (the default equals the sentence's N = $N, not N-1)"

  repo s-ceiling-default-over
  put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((N * 60 + 30)))")")"
  run_it
  ceiling_at_once 1
  verdict "ceiling default: TW_WIP_RUN_CEILING unset, created ${N} min 30 s ago -> exit 6 at the first list (the default equals the sentence's N = $N, not N+1)"
else
  fail "ceiling default: TW_WIP_RUN_CEILING unset, created N-1 min ago -> exit 3" "no N: the launch sentence's fragment was not found exactly once above"
  fail "ceiling default: TW_WIP_RUN_CEILING unset, created N min 30 s ago -> exit 6" "no N: the launch sentence's fragment was not found exactly once above"
fi

# ==== gh failed or answered something else: exit 5, never a result ================================
repo e-list-fails
: >"$ghd/fail.list"
run_it
need "exit" "$got" 5
no_ci_line
verdict "gh failure: run list exits non-zero -> exit 5"

repo e-list-garbage
put_list 1 'this is not json'
run_it
need "exit" "$got" 5
no_ci_line
verdict "gh failure: run list prints no JSON -> exit 5"

repo e-list-not-array
put_list 1 '{"databaseId":202}'
run_it
need "exit" "$got" 5
no_ci_line
verdict "gh failure: run list prints an object, not an array -> exit 5"

repo e-view-fails
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
: >"$ghd/fail.view"
run_it
need "exit" "$got" 5
no_ci_line
has_line "FAILED JOB: windows" && bad="$bad${bad:+; }jobs named without a view answer"
verdict "gh failure: run view exits non-zero on a red run -> exit 5, not a red result without jobs"

repo e-view-garbage
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_view 202 1 'not json'
run_it
need "exit" "$got" 5
no_ci_line
verdict "gh failure: run view prints no JSON on a red run -> exit 5"

# A run id that is not a non-negative integer is not the JSON shape: no run view with it.
repo e-list-bad-id
put_list 1 "$(list "$(obj -1 "$sha" completed failure)")"
run_it
need "exit" "$got" 5
no_ci_line
need "view calls with a bad run id" "$(ncalls 'run view')" 0
verdict "gh failure: run list answers a negative databaseId -> exit 5, no run view"

# The run of the sha without a createdAt the ceiling can be read from is not the JSON shape.
repo e-created-missing
WINDOW=8
put_list 1 '[{"databaseId":202,"headSha":"'"$sha"'","status":"in_progress","conclusion":"","url":"https://example.com/runs/202"}]'
run_it
need "exit" "$got" 5
no_ci_line
[ "$took" -lt 5 ] || bad="$bad${bad:+; }it waited ${took}s on a bad answer"
verdict "gh failure: the run of HEAD has no createdAt -> exit 5"
unset WINDOW

repo e-created-garbage
WINDOW=8
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "yesterday")")"
run_it
need "exit" "$got" 5
no_ci_line
[ "$took" -lt 5 ] || bad="$bad${bad:+; }it waited ${took}s on a bad answer"
verdict "gh failure: the run of HEAD has createdAt 'yesterday' -> exit 5"
unset WINDOW

repo e-created-null
WINDOW=8
put_list 1 '[{"databaseId":202,"headSha":"'"$sha"'","status":"in_progress","conclusion":"","url":"https://example.com/runs/202","createdAt":null}]'
run_it
need "exit" "$got" 5
no_ci_line
verdict "gh failure: the run of HEAD has createdAt null -> exit 5"
unset WINDOW

# T-254 (item 6): a startedAt that is present and is not a timestamp is not the JSON shape: exit 5 at
# the first list, no view, no wait. (Absent, null or empty is not an error: c-started-null and
# c-started-empty pin the createdAt clock there.)
repo e-started-garbage
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago 60)" '"yesterday"')")"
run_it
need "exit" "$got" 5
no_ci_line
need "view calls" "$(ncalls 'run view')" 0
need "list calls" "$(ncalls 'run list')" 1
verdict "gh failure: the run of HEAD has startedAt 'yesterday' -> exit 5 at the first list, no view, no wait"

repo e-started-number
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago 60)" 123)")"
run_it
need "exit" "$got" 5
no_ci_line
need "view calls" "$(ncalls 'run view')" 0
need "list calls" "$(ncalls 'run list')" 1
verdict "gh failure: the run of HEAD has startedAt 123 (a number) -> exit 5 at the first list, no view, no wait"

# Failure-branch bite (T-254): absent, null or empty is not "falsy". A startedAt of 0 is a number
# (present, not a string), so it is exit 5 like 123: a rule read as `if started:` would take it for
# absent and age the run from createdAt (exit 3 here).
repo e-started-zero-number
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago 60)" 0)")"
run_it
need "exit" "$got" 5
no_ci_line
need "view calls" "$(ncalls 'run view')" 0
need "list calls" "$(ncalls 'run list')" 1
verdict "gh failure: the run of HEAD has startedAt 0 (a falsy number, present) -> exit 5 at the first list, no view, no wait"

# ==== the environment gh runs in: no repository or config override reaches it (T-254, item 8) =======
# The eight names the program unsets are planted with fake values on run_it's command line: they are
# in the program's environment only (run_it runs it inside its command substitution; the harness's own
# git ran in repo() before). The fake gh logs what reached it per call ($FAKE_GH_DIR/env.<n>): each
# name must be in the absent form. With the unset gone, GIT_DIR=/nonexistent alone turns the run into
# exit 2; a name the program lets through (GH_REPO, GIT_INDEX_FILE, ...) is caught by the log alone.
# No template check in this case.
repo g-clean-env
put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
GIT_DIR=/nonexistent GIT_WORK_TREE=/nonexistent GIT_COMMON_DIR=/nonexistent GIT_INDEX_FILE=/nonexistent/index \
  GIT_PREFIX=/nonexistent/ GIT_CONFIG_PARAMETERS="'core.hooksPath=/nonexistent'" GIT_CONFIG_COUNT=1 GH_REPO=evil/repo \
  run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line with GIT_* and GH_REPO planted"
if [ -f "$ghd/env.1" ]; then
  for name in GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GH_REPO; do
    line="$(grep -F -- "$name" "$ghd/env.1" </dev/null || :)"
    [ "$line" = "$name" ] || bad="$bad${bad:+; }$name reached gh: [$line]"
  done
else
  bad="$bad${bad:+; }the fake gh wrote no env log (env.1) for its first call"
fi
verdict "environment: GIT_DIR, GIT_WORK_TREE, GIT_COMMON_DIR, GIT_INDEX_FILE, GIT_PREFIX, GIT_CONFIG_PARAMETERS, GIT_CONFIG_COUNT and GH_REPO planted -> none reaches gh (exit 0 with the CI: line; the fake gh's env log holds all eight absent)"

# ==== (6) refusals: exit 2, gh never called =======================================================
# Each fixture holds a green answer, so a program that went on would print a CI: line.
refused() { # <name> then the arguments of the run
  local c="$1"
  shift
  put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
  run_it "$@"
  need "exit" "$got" 2
  [ ! -e "$ghd/calls" ] || bad="$bad${bad:+; }gh was called: $(cat "$ghd/calls")"
  no_ci_line
  verdict "$c"
}

repo f-main
git -C "$repo" switch -q main
refused "refused: on main"

repo f-feature feature/T-999
refused "refused: on feature/T-999"

repo f-wip wip/T-999
refused "refused: on wip/T-999"

repo f-not-an-id tw/not-an-id
refused "refused: on tw/not-an-id"

repo f-prefix xtw/T-999
refused "refused: on xtw/T-999"

repo f-detached
git -C "$repo" switch -q --detach HEAD
refused "refused: detached HEAD"

repo f-two-args
refused "refused: two arguments" HEAD HEAD~1
repo f-opt-watch
refused "refused: option --watch" --watch
repo f-opt-repo
refused "refused: option --repo=other/repo" --repo=other/repo
repo f-opt-branch
refused "refused: option --branch main" --branch main
repo f-opt-json
refused "refused: option --json" --json
repo f-opt-short
refused "refused: option -R" -R
repo f-opt-after-commit
refused "refused: HEAD --watch" HEAD --watch
repo f-double-dash
refused "refused: --" --
repo f-empty-arg
refused "refused: an empty argument" ""
repo f-refspec
refused "refused: a refspec HEAD:refs/heads/main" HEAD:refs/heads/main
repo f-not-a-commit
refused "refused: a revision git does not know" no-such-revision
repo f-word
refused "refused: a run id as the argument (a word, not a commit)" 12345678

repo f-ceiling-fraction
CEILING=1.5 refused "refused: TW_WIP_RUN_CEILING=1.5 (not whole minutes)"
repo f-ceiling-word
CEILING=x refused "refused: TW_WIP_RUN_CEILING=x"
repo f-ceiling-negative
CEILING=-5 refused "refused: TW_WIP_RUN_CEILING=-5"

repo f-pause-root
touch "$repo/TEAMWRIGHT_PAUSE"
refused "refused: TEAMWRIGHT_PAUSE at the tree's root"

repo f-pause-file
touch "$tmp/f-pause-file/pause"
TEAMWRIGHT_PAUSE_FILE="$tmp/f-pause-file/pause" refused "refused: TEAMWRIGHT_PAUSE_FILE exists"

repo f-pause-main-tree
git -C "$repo" switch -q main
git -C "$repo" worktree add -q "$tmp/f-pause-main-tree/wt" tw/T-999
mkdir -p "$tmp/f-pause-main-tree/wt/scripts"
[ ! -e "$script" ] || cp -p "$script" "$tmp/f-pause-main-tree/wt/scripts/tw-wip-run"
touch "$repo/TEAMWRIGHT_PAUSE"
repo_main="$repo"
repo="$tmp/f-pause-main-tree/wt"
refused "refused: TEAMWRIGHT_PAUSE in the main tree, run from a linked worktree"
repo="$repo_main"

# Not in a git tree at all.
repo f-no-git
mkdir -p "$tmp/f-no-git/plain"
put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
out="$(cd "$tmp/f-no-git/plain" && PATH="$bin:$PATH" FAKE_GH_DIR="$ghd" TW_WIP_RUN_POLL=0.1 TW_WIP_RUN_WINDOW=2 \
  GIT_CEILING_DIRECTORIES="$tmp" timeout 30 "$repo/scripts/tw-wip-run" 2>"$tmp/err" </dev/null)"
got=$?
err="$(cat "$tmp/err")"
need "exit" "$got" 2
[ ! -e "$ghd/calls" ] || bad="$bad${bad:+; }gh was called"
verdict "refused: outside a git working tree"

# A linked worktree is where the stage sessions run: the same green result there.
repo g-linked
git -C "$repo" switch -q main
git -C "$repo" worktree add -q "$tmp/g-linked/wt" tw/T-999
mkdir -p "$tmp/g-linked/wt/scripts"
[ ! -e "$script" ] || cp -p "$script" "$tmp/g-linked/wt/scripts/tw-wip-run"
put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
repo="$tmp/g-linked/wt"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line from a linked worktree"
verdict "green: from a linked worktree"

# ==== T-205 (decisions #350): contour mode (task/<ID>) and the bounded failed-step log =============
list_tmpl() { echo "run list --branch wip/$1 --workflow ci.yml --json databaseId,headSha,status,conclusion,url,createdAt,startedAt --limit 20"; }
view_tmpl() { echo "run view $1 --json jobs,status,conclusion,headSha,url"; }
log_tmpl() { echo "run view $1 --log-failed"; }
red202() { # a red run 202 of $sha with the failed job "windows"; the log text is the argument ("" = none)
  put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
  put_view 202 1 '{"status":"completed","conclusion":"failure","headSha":"'"$sha"'","url":"https://example.com/runs/202","jobs":[{"name":"windows","conclusion":"failure"},{"name":"lint","conclusion":"success"}]}'
  [ "$#" -eq 0 ] || put_log 202 1 "$1"
}
numbered() { seq "$1" "$2" | sed 's/^/step line /'; } # <from> <to>: "step line k" per line
log_lines() { grep '^LOG: ' <<<"$out" || :; }
calls_are() { # the calls file holds exactly these lines (arguments), in this order
  local want got_calls
  want="$(printf '%s\n' "$@")"
  got_calls="$(cat "$ghd/calls" 2>/dev/null || echo '<no calls>')"
  [ "$got_calls" = "$want" ] || bad="$bad${bad:+; }calls differ: got [$(tr '\n' '|' <<<"$got_calls")] want [$(tr '\n' '|' <<<"$want")]"
}
contour() { CGHA=true CTID="${1:-T-999}"; }
uncontour() { unset CGHA CTID; }

# ---- (1) contour green --------------------------------------------------------------------------
repo k-green task/T-999
contour
put_list 1 "$(list "$(obj 201 "$sha1" completed success)" "$(obj 202 "$sha" completed success)")"
run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no line 'CI: <url> @ <sha>' for the run of HEAD"
calls_are "$(list_tmpl T-999)"
need "view calls on a green run" "$(ncalls 'run view')" 0
verdict "contour: task/T-999, GITHUB_ACTIONS=true, TASK_ID=T-999, green -> CI: line, exit 0, the wip/T-999 list only"
uncontour

# ---- (2) contour red: order LIST, VIEW, LOG; same id; stdout --------------------------------------
repo k-red task/T-999
contour
red202 $'error: test shell failed\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }failed job windows not named"
has_line "FAILED JOB: lint" && bad="$bad${bad:+; }a green job named as failed"
has_line "LOG: error: test shell failed" || bad="$bad${bad:+; }the log line is not printed as 'LOG: <line>'"
no_ci_line
calls_are "$(list_tmpl T-999)" "$(view_tmpl 202)" "$(log_tmpl 202)"
verdict "contour: red -> exit 1, FAILED JOB lines and the LOG: line, calls exactly LIST, VIEW 202, LOG 202 in that order"
uncontour

# the worktree path: tw/<ID> red also reads the log (any gh login, no contour env)
repo k-tw-red
red202 $'error: test shell failed\n'
run_it
need "exit" "$got" 1
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }failed job windows not named"
has_line "LOG: error: test shell failed" || bad="$bad${bad:+; }the log line is not printed as 'LOG: <line>'"
no_ci_line
calls_are "$(list_tmpl T-999)" "$(view_tmpl 202)" "$(log_tmpl 202)"
verdict "red on tw/T-999 (no contour env): LIST, VIEW 202, LOG 202, the LOG: line"

# ---- (3) the 200-line bound ------------------------------------------------------------------------
repo k-bound-250 task/T-999
contour
red202 "$(numbered 1 250)"$'\n'
run_it
need "exit" "$got" 1
want="$(numbered 51 250 | sed 's/^/LOG: /')"
need "LOG lines (last 200 of 250, in order)" "$(log_lines)" "$want"
need "stdout lines that hold log text" "$(grep -c 'step line' <<<"$out")" 200
need "log lines from the first 50" "$(grep -cE 'step line ([1-9]|[1-4][0-9]|50)$' <<<"$out")" 0
need "LOG calls" "$(ncalls 'run view 202 --log-failed')" 1
verdict "log bound: a 250-line log -> exactly lines 51..250, each prefixed 'LOG: ', none of 1..50"
uncontour

repo k-bound-200
red202 "$(numbered 1 200)"$'\n'
run_it
need "exit" "$got" 1
need "LOG lines (all 200)" "$(log_lines)" "$(numbered 1 200 | sed 's/^/LOG: /')"
verdict "log bound: a 200-line log -> all 200 lines"

repo k-bound-201
red202 "$(numbered 1 201)"$'\n'
run_it
need "exit" "$got" 1
need "LOG lines (2..201)" "$(log_lines)" "$(numbered 2 201 | sed 's/^/LOG: /')"
verdict "log bound: a 201-line log -> lines 2..201, not 1"

# ---- (4) short and empty logs ----------------------------------------------------------------------
repo k-short
red202 "$(numbered 1 3)"$'\n'
run_it
need "exit" "$got" 1
need "LOG lines (all 3)" "$(log_lines)" "$(numbered 1 3 | sed 's/^/LOG: /')"
verdict "log: a 3-line log -> all 3 lines, in order"

repo k-empty
red202 ""
run_it
need "exit" "$got" 1
need "LOG lines" "$(log_lines)" ""
has_line "FAILED JOB: windows" || bad="$bad${bad:+; }failed job windows not named"
need "LOG calls" "$(ncalls 'run view 202 --log-failed')" 1
no_ci_line
verdict "log: an empty log -> no LOG line, FAILED JOB lines, exit 1 (not an error)"

# ---- (5) a log line shaped like the green answer ---------------------------------------------------
repo k-ci-in-log task/T-999
contour
red202 "CI: https://example.com/runs/1 @ $sha"$'\n'"CI: not a result"$'\n'
run_it
need "exit" "$got" 1
no_ci_line
has_line "LOG: CI: https://example.com/runs/1 @ $sha" || bad="$bad${bad:+; }the CI:-shaped log line is not printed as 'LOG: CI: ...'"
need "stdout lines that start with CI:" "$(grep -c '^CI:' <<<"$out")" 0
verdict "log: a log line 'CI: <url> @ <sha>' never starts a stdout line (printed as 'LOG: CI: ...')"
uncontour

# ---- (6) LOG and VIEW failures: exit 5, nothing of the red answer ------------------------------------
repo k-log-fails task/T-999
contour
red202 $'error: test shell failed\n'
: >"$ghd/fail.log"
run_it
need "exit" "$got" 5
no_ci_line
grep -q '^FAILED JOB:' <<<"$out" && bad="$bad${bad:+; }a FAILED JOB line was printed without a log answer"
grep -q '^LOG:' <<<"$out" && bad="$bad${bad:+; }a LOG line was printed from a failed log call"
grep -q '^RED:' <<<"$out" && bad="$bad${bad:+; }a RED line was printed without a log answer"
need "LOG calls" "$(ncalls 'run view 202 --log-failed')" 1
verdict "gh failure: the log call exits non-zero on a red run -> exit 5, no FAILED JOB, RED or LOG line"
uncontour

repo k-view-fails task/T-999
contour
put_list 1 "$(list "$(obj 202 "$sha" completed failure)")"
put_log 202 1 $'error: test shell failed\n'
: >"$ghd/fail.view"
run_it
need "exit" "$got" 5
no_ci_line
need "LOG calls" "$(ncalls 'run view 202 --log-failed')" 0
grep -q '^LOG:' <<<"$out" && bad="$bad${bad:+; }a LOG line was printed"
verdict "gh failure: the view call fails -> exit 5 and the log call is never made"
uncontour

# ---- (7) no LOG call unless the run is completed and not green ---------------------------------------
repo k-pending task/T-999
contour
put_list 1 "$(list "$(obj 202 "$sha" in_progress "")")"
put_log 202 1 $'error: unused\n'
run_it
need "exit" "$got" 3
no_ci_line
need "run view calls on a pending run" "$(ncalls 'run view')" 0
argv_ok
verdict "contour: a pending run -> exit 3, no view and no log call"
uncontour

repo k-no-run task/T-999
contour
put_list 1 "[]"
put_log 202 1 $'error: unused\n'
run_it
need "exit" "$got" 4
no_ci_line
need "run view calls with no run" "$(ncalls 'run view')" 0
argv_ok
verdict "contour: no run for the sha -> exit 4, no view and no log call"
uncontour

repo k-ceiling task/T-999
contour
WINDOW=8
put_list 1 "$(list "$(obj 202 "$sha" in_progress "" "$(ago $((91 * 60)))")")"
put_log 202 1 $'error: unused\n'
run_it
ceiling_hit
verdict "contour: a run past the ceiling -> exit 6, no view and no log call"
unset WINDOW
uncontour

repo k-green-nolog
put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
put_log 202 1 $'error: unused\n'
run_it
need "exit" "$got" 0
need "run view calls on a green run" "$(ncalls 'run view')" 0
verdict "green on tw/T-999: no view and no log call"

# ---- (8) refusals: exit 2, gh never called ---------------------------------------------------------
repo q-nomode task/T-999
refused "refused: task/T-999 with GITHUB_ACTIONS and TASK_ID unset"

repo q-gha-unset task/T-999
CTID=T-999 refused "refused: task/T-999 with TASK_ID=T-999 and GITHUB_ACTIONS unset"
unset CTID

repo q-gha-one task/T-999
CGHA=1 CTID=T-999 refused "refused: task/T-999 with GITHUB_ACTIONS=1 (not exactly 'true')"
unset CGHA CTID

repo q-gha-upper task/T-999
CGHA=TRUE CTID=T-999 refused "refused: task/T-999 with GITHUB_ACTIONS=TRUE (not exactly 'true')"
unset CGHA CTID

repo q-gha-empty task/T-999
CGHA="" CTID=T-999 refused "refused: task/T-999 with GITHUB_ACTIONS empty"
unset CGHA CTID

repo q-tid-unset task/T-999
CGHA=true refused "refused: task/T-999 with GITHUB_ACTIONS=true and TASK_ID unset"
unset CGHA

repo q-tid-empty task/T-999
CGHA=true CTID="" refused "refused: task/T-999 with GITHUB_ACTIONS=true and TASK_ID empty"
unset CGHA CTID

repo q-tid-other task/T-999
CGHA=true CTID=T-998 refused "refused: task/T-999 with TASK_ID=T-998 (another task)"
unset CGHA CTID

repo q-tid-longer task/T-999
CGHA=true CTID=T-9990 refused "refused: task/T-999 with TASK_ID=T-9990 (not byte-equal)"
unset CGHA CTID

repo q-tid-space task/T-999
CGHA=true CTID="T-999 " refused "refused: task/T-999 with TASK_ID='T-999 ' (not byte-equal)"
unset CGHA CTID

repo q-wip-contour wip/T-999
CGHA=true CTID=T-999 refused "refused: wip/T-999 under the contour env"
unset CGHA CTID

repo q-main-contour
git -C "$repo" switch -q main
CGHA=true CTID=T-999 refused "refused: main under the contour env"
unset CGHA CTID

repo q-feature-contour feature/T-999
CGHA=true CTID=T-999 refused "refused: feature/T-999 under the contour env"
unset CGHA CTID

repo q-prefix-contour xtask/T-999
CGHA=true CTID=T-999 refused "refused: xtask/T-999 under the contour env"
unset CGHA CTID

repo q-nested-contour feature/refs/heads/task/T-999
CGHA=true CTID=T-999 refused "refused: feature/refs/heads/task/T-999 under the contour env (left anchor)"
unset CGHA CTID

repo q-nested-tw feature/refs/heads/tw/T-999
refused "refused: feature/refs/heads/tw/T-999 (left anchor)"

repo q-notid-contour task/not-an-id
CGHA=true CTID=not-an-id refused "refused: task/not-an-id under the contour env"
unset CGHA CTID

repo q-detached-contour task/T-999
git -C "$repo" switch -q --detach HEAD
CGHA=true CTID=T-999 refused "refused: detached HEAD under the contour env"
unset CGHA CTID

repo q-contour-two-args task/T-999
CGHA=true CTID=T-999 refused "refused: task/T-999 in contour mode with two arguments" HEAD HEAD~1
unset CGHA CTID

# ---- (9) tw/<ID> ignores the contour env -------------------------------------------------------------
repo t-other-id
CGHA=true CTID=T-998 put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
CGHA=true CTID=T-998 run_it
need "exit" "$got" 0
has_line "CI: https://example.com/runs/202 @ $sha" || bad="$bad${bad:+; }no CI: line"
calls_are "$(list_tmpl T-999)"
verdict "tw/T-999 with GITHUB_ACTIONS=true TASK_ID=T-998 works as without them (wip/T-999, exit 0)"

repo t-no-env-red
CGHA=0 CTID="" red202 $'error: x\n'
CGHA=0 CTID="" run_it
need "exit" "$got" 1
has_line "LOG: error: x" || bad="$bad${bad:+; }the log line is not printed"
calls_are "$(list_tmpl T-999)" "$(view_tmpl 202)" "$(log_tmpl 202)"
verdict "tw/T-999 with GITHUB_ACTIONS=0 TASK_ID empty: red as without them"

# A contour tree: the ID in the argv is the branch's, not another task's.
repo k-argv-id task/T-123
contour T-123
put_list 1 "$(list "$(obj 202 "$sha" completed success)")"
run_it
need "exit" "$got" 0
calls_are "$(list_tmpl T-123)"
verdict "contour: task/T-123 with TASK_ID=T-123 lists wip/T-123"
uncontour

echo "tw-wip-run.test: $passed passed, $failed failed"
[ "$failed" -eq 0 ] || exit 1
