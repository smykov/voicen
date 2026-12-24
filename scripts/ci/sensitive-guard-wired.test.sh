#!/usr/bin/env bash
# T-301 (decisions #496; docs/tasks/T-301.md; P-020 decides_on: literal + switch): host test of
# scripts/ci/sensitive-guard-wired.sh, the check that .claude/settings.json still wires
# scripts/hooks/sensitive-guard.sh. Red first: the checker does not exist yet, so every case fails.
#
# Contract of sensitive-guard-wired.sh [settings-path]   (default: .claude/settings.json under the repo root)
#   Exit 0: the file parses as JSON, has no top-level disableAllHooks true, and some hooks.PreToolUse
#     entry whose matcher covers Read, Grep and Bash holds a hook of type "command" whose command is
#     byte-equal to: bash "$CLAUDE_PROJECT_DIR/scripts/hooks/sensitive-guard.sh"
#   Matcher: '*', '' and an absent key cover all; a list is split on '|' or ',' (blanks stripped) and
#     must name Read, Grep and Bash (a superset is fine); any other character makes it a regex, which
#     never counts (the check does not model regex).
#   Exit 1: not wired, a file that is missing or not JSON included; the output names sensitive-guard.sh.
#   Exit 3: the checker cannot run (python3 missing). Never the verdict for a file problem.
#
# The cases are temporary copies of the real settings, built with python3 -I; nothing is checked in.
# SENSITIVE_GUARD_WIRED_CHECKER overrides the checker's path (bite checks only).
#
# Usage: scripts/ci/sensitive-guard-wired.test.sh   (host bash, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
checker="${SENSITIVE_GUARD_WIRED_CHECKER:-$root/scripts/ci/sensitive-guard-wired.sh}"
real="$root/.claude/settings.json"
for t in python3 timeout; do
  command -v "$t" >/dev/null 2>&1 || { echo "sensitive-guard-wired.test: cannot run: $t missing" >&2; exit 3; }
done
[ -f "$real" ] || { echo "sensitive-guard-wired.test: cannot run: $real missing" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "sensitive-guard-wired.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT
export PYTHONDONTWRITEBYTECODE=1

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

# mk <name> <python code>: writes $tmp/<name>.json from the real settings. The code sees s (the
# parsed settings), e (the sensitive-guard PreToolUse entry) and h (its hook), and may change them.
mk() {
  REAL="$real" OUT="$tmp/$1.json" CODE="$2" python3 -I -c '
import json, os
s = json.load(open(os.environ["REAL"], encoding="utf-8"))
e = h = None
for x in s["hooks"]["PreToolUse"]:
    for y in x.get("hooks", []):
        if "sensitive-guard.sh" in y.get("command", ""):
            e, h = x, y
if e is None:
    raise SystemExit("fixture: the real settings hold no sensitive-guard entry")
exec(os.environ["CODE"])
json.dump(s, open(os.environ["OUT"], "w", encoding="utf-8"), indent=2)' || fail "fixture $1" "could not build the case from $real"
}

# run_checker <file>: sets $out, $got.
run_checker() {
  out="$(timeout 60 bash "$checker" "$1" 2>&1 </dev/null)"
  got=$?
}

checker_present() {
  [ -f "$checker" ]
}

# want_ok <case> <file>: exit 0.
want_ok() {
  if ! checker_present; then fail "$1: the checker $checker is missing"; return; fi
  run_checker "$2"
  if [ "$got" -eq 0 ]; then pass "$1"; else fail "$1: exit $got (want 0)" "$out"; fi
}

# want_red <case> <file>: exit 1 and the output names sensitive-guard.sh.
want_red() {
  if ! checker_present; then fail "$1: the checker $checker is missing"; return; fi
  run_checker "$2"
  if [ "$got" -ne 1 ]; then
    fail "$1: exit $got (want 1)" "$out"
  elif ! grep -q 'sensitive-guard\.sh' <<<"$out"; then
    fail "$1: the output does not name sensitive-guard.sh" "$out"
  else
    pass "$1"
  fi
}

# ---- Acceptance 1: passes on the real settings, and on every equivalent shape ------------------
want_ok "real settings as they are" "$real"
mk m-star 'e["matcher"] = "*"'
want_ok "matcher * covers all" "$tmp/m-star.json"
mk m-empty 'e["matcher"] = ""'
want_ok "matcher empty string covers all" "$tmp/m-empty.json"
mk m-omitted 'e.pop("matcher", None)'
want_ok "matcher omitted covers all" "$tmp/m-omitted.json"
mk m-reorder 'e["matcher"] = "Bash|Grep|Read"'
want_ok "matcher Bash|Grep|Read (order is free)" "$tmp/m-reorder.json"
mk m-comma 'e["matcher"] = "Read, Grep, Bash"'
want_ok "matcher 'Read, Grep, Bash' (comma list, blanks)" "$tmp/m-comma.json"
mk m-superset 'e["matcher"] = "Read|Grep|Glob|Bash"'
want_ok "matcher Read|Grep|Glob|Bash (superset)" "$tmp/m-superset.json"
mk m-blanks 'e["matcher"] = " Read | Grep | Bash "'
want_ok "matcher with blanks around the names" "$tmp/m-blanks.json"
mk bare-template 'e.pop("_x", None); s.clear(); s["hooks"] = {"PreToolUse": [{"matcher": "Read|Grep|Bash", "hooks": [{"type": "command", "command": h["command"]}]}]}'
want_ok "the bare kit-template entry alone" "$tmp/bare-template.json"
mk only-others-too 'x = {"matcher": "Edit", "hooks": [{"type": "command", "command": "true"}]}; s["hooks"]["PreToolUse"].insert(0, x)'
want_ok "another entry in front does not matter" "$tmp/only-others-too.json"
mk disable-false 's["disableAllHooks"] = False'
want_ok "disableAllHooks false" "$tmp/disable-false.json"
mk second-hook 'e["hooks"].insert(0, {"type": "command", "command": "true"})'
want_ok "the hook is not first in its entry" "$tmp/second-hook.json"

# ---- Acceptance 2: not wired -> exit 1 naming sensitive-guard.sh -------------------------------
mk removed-entry 's["hooks"]["PreToolUse"].remove(e)'
want_red "entry removed" "$tmp/removed-entry.json"
mk removed-hook 'e["hooks"].remove(h)'
want_red "hook removed from its entry" "$tmp/removed-hook.json"
mk no-pretooluse 'del s["hooks"]["PreToolUse"]'
want_red "no PreToolUse key" "$tmp/no-pretooluse.json"
mk no-hooks 'del s["hooks"]'
want_red "no hooks key" "$tmp/no-hooks.json"
mk m-read-grep 'e["matcher"] = "Read|Grep"'
want_red "matcher Read|Grep (no Bash)" "$tmp/m-read-grep.json"
mk m-read-bash 'e["matcher"] = "Read|Bash"'
want_red "matcher Read|Bash (no Grep)" "$tmp/m-read-bash.json"
mk m-grep-bash 'e["matcher"] = "Grep|Bash"'
want_red "matcher Grep|Bash (no Read)" "$tmp/m-grep-bash.json"
mk m-bash 'e["matcher"] = "Bash"'
want_red "matcher Bash alone" "$tmp/m-bash.json"
mk m-regex-all 'e["matcher"] = ".*"'
want_red "regex matcher .* never counts" "$tmp/m-regex-all.json"
mk m-regex-group 'e["matcher"] = "(Read|Grep|Bash)"'
want_red "regex matcher (Read|Grep|Bash) never counts" "$tmp/m-regex-group.json"
mk m-regex-anchor 'e["matcher"] = "^Read|Grep|Bash$"'
want_red "regex matcher with anchors never counts" "$tmp/m-regex-anchor.json"
mk m-case 'e["matcher"] = "read|grep|bash"'
want_red "tool names are case-sensitive" "$tmp/m-case.json"
mk m-split 's["hooks"]["PreToolUse"].remove(e); a = json.loads(json.dumps(e)); b = json.loads(json.dumps(e)); a["matcher"] = "Read"; b["matcher"] = "Grep|Bash"; s["hooks"]["PreToolUse"] += [a, b]'
want_red "Read in one entry, Grep|Bash in another (no single entry covers)" "$tmp/m-split.json"
mk cmd-path 'h["command"] = "bash \"$CLAUDE_PROJECT_DIR/scripts/hooks/other-guard.sh\""'
want_red "command path changed" "$tmp/cmd-path.json"
mk cmd-dir 'h["command"] = "bash \"$CLAUDE_PROJECT_DIR/hooks/sensitive-guard.sh\""'
want_red "command directory changed" "$tmp/cmd-dir.json"
mk cmd-blank 'h["command"] = h["command"] + " "'
want_red "command not byte-equal (trailing blank)" "$tmp/cmd-blank.json"
mk cmd-noquote 'h["command"] = "bash $CLAUDE_PROJECT_DIR/scripts/hooks/sensitive-guard.sh"'
want_red "command not byte-equal (quotes dropped)" "$tmp/cmd-noquote.json"
mk type-other 'h["type"] = "prompt"'
want_red "hook type not command" "$tmp/type-other.json"
mk type-missing 'del h["type"]'
want_red "hook type missing" "$tmp/type-missing.json"
mk disabled 's["disableAllHooks"] = True'
want_red "top-level disableAllHooks true" "$tmp/disabled.json"
mk wrong-event 's["hooks"]["PostToolUse"] = [e]; s["hooks"]["PreToolUse"].remove(e)'
want_red "entry moved to another event" "$tmp/wrong-event.json"

# A file problem is the gate's verdict (exit 1), not "cannot run" (exit 3).
want_red "file missing" "$tmp/does-not-exist.json"
printf '{ "hooks": ' >"$tmp/invalid.json"
want_red "invalid JSON (truncated)" "$tmp/invalid.json"
: >"$tmp/empty.json"
want_red "empty file" "$tmp/empty.json"
printf '[]\n' >"$tmp/array.json"
want_red "JSON that is not an object" "$tmp/array.json"
printf '{"hooks": {"PreToolUse": "x"}}\n' >"$tmp/shape.json"
want_red "PreToolUse of the wrong shape" "$tmp/shape.json"

# ---- The default path: no argument reads .claude/settings.json under the repo root -------------
if ! checker_present; then
  fail "default path: the checker $checker is missing"
else
  out="$(cd "$root" && timeout 60 bash "$checker" 2>&1 </dev/null)"
  got=$?
  if [ "$got" -eq 0 ]; then pass "default path: the real settings pass"; else fail "default path: exit $got (want 0)" "$out"; fi
fi

echo "sensitive-guard-wired.test: $passed passed, $failed failed"
[ "$failed" -eq 0 ] || exit 1
