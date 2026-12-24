#!/usr/bin/env bash
# T-301 (decisions #496; T-296 v1#1; P-020 decides_on: literal + switch): check that
# .claude/settings.json still wires the PreToolUse hook scripts/hooks/sensitive-guard.sh.
#
#   Wired: the file parses as JSON (json.load decides) into an object, has no top-level
#   disableAllHooks true, and some entry of hooks.PreToolUse (that event key only) whose matcher
#   covers Read, Grep and Bash holds a hook with type "command" and a command byte-equal to
#     bash "$CLAUDE_PROJECT_DIR/scripts/hooks/sensitive-guard.sh"
#   Matcher (code.claude.com/docs/en/hooks, Matcher patterns): '*', '' and an absent key match all;
#   a value of only letters, digits, '_', '-', blanks, ',', '|' is a list, split on '|' or ','
#   with blanks stripped, and must name Read, Grep and Bash (exact, case-sensitive; a superset is
#   fine); any other character makes it a regex, which never counts (the check does not model regex).
#   Position, other entries, other hooks and formatting are not pinned.
#
# Usage: scripts/ci/sensitive-guard-wired.sh [settings-path]
#        (default: .claude/settings.json under the repository root)
# Exit 0: "sensitive-guard-wired: ok". Exit 1: not wired, a missing or unparsable file included; the
# message names sensitive-guard.sh. Exit 3: cannot run (python3 missing).
# Self-test: scripts/ci/sensitive-guard-wired.test.sh (make check-sensitive-guard-wired).
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)" || {
  echo "sensitive-guard-wired: cannot run: repository root not found" >&2
  exit 3
}
settings="${1:-$root/.claude/settings.json}"
command -v python3 >/dev/null 2>&1 || {
  echo "sensitive-guard-wired: cannot run: python3 missing" >&2
  exit 3
}

PYTHONDONTWRITEBYTECODE=1 python3 -I - "$settings" <<'PY'
import json
import re
import sys

path = sys.argv[1]
WANT_CMD = 'bash "$CLAUDE_PROJECT_DIR/scripts/hooks/sensitive-guard.sh"'
WANT_TOOLS = {"Read", "Grep", "Bash"}
LIST_RE = re.compile(r"[A-Za-z0-9_ ,|-]*")


def red(why):
    print(
        "sensitive-guard-wired: scripts/hooks/sensitive-guard.sh is not wired in %s: %s"
        % (path, why),
        file=sys.stderr,
    )
    sys.exit(1)


def covers(entry):
    if "matcher" not in entry:
        return True
    m = entry["matcher"]
    if not isinstance(m, str):
        return False
    if m in ("*", ""):
        return True
    if not LIST_RE.fullmatch(m):
        return False
    names = {p.strip() for p in re.split(r"[|,]", m)}
    return WANT_TOOLS <= names


try:
    with open(path, encoding="utf-8") as f:
        s = json.load(f)
except FileNotFoundError:
    red("the file is missing")
except (OSError, UnicodeDecodeError) as e:
    red("the file cannot be read (%s)" % type(e).__name__)
except ValueError as e:
    red("the file is not valid JSON (%s)" % e)

if not isinstance(s, dict):
    red("the top level is not a JSON object")
if s.get("disableAllHooks") is True:
    red("top-level disableAllHooks is true")
hooks = s.get("hooks")
if not isinstance(hooks, dict):
    red("no hooks object")
pre = hooks.get("PreToolUse")
if not isinstance(pre, list):
    red("no hooks.PreToolUse list")

for entry in pre:
    if not isinstance(entry, dict) or not covers(entry):
        continue
    inner = entry.get("hooks")
    if not isinstance(inner, list):
        continue
    for h in inner:
        if isinstance(h, dict) and h.get("type") == "command" and h.get("command") == WANT_CMD:
            print("sensitive-guard-wired: ok")
            sys.exit(0)

red(
    "no hooks.PreToolUse entry whose matcher covers Read, Grep and Bash holds "
    "{type: command, command: %s}" % WANT_CMD
)
PY
rc=$?
case "$rc" in
  0 | 1) exit "$rc" ;;
  *)
    echo "sensitive-guard-wired: scripts/hooks/sensitive-guard.sh: the check failed unexpectedly (python3 exit $rc)" >&2
    exit 1
    ;;
esac
