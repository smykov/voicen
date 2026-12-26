#!/usr/bin/env bash
# owner-answer.sh — Claude Code PreToolUse + PostToolUse hook (AskUserQuestion). Tier T3.
#
# WHY. The review gate lets a blocking finding ship "as is" on the owner's decision, and the
# decision was a row of docs/decisions.md that the session itself writes: nothing told the
# owner's row from one an agent made up (threat model TM-39). What the person chose is known
# to Claude Code, not to the agent, so this hook takes it from there.
#
# RECORDS (PostToolUse): the person's answer to every question that names a task id, one line
# in .teamwright/sessions/owner-answers.jsonl - {ts, session_id, tasks, question, answer}.
# Local and gitignored; agents cannot write it (state guard). The review gate reads it
# (io.owner_choice): `accepted: decisions.md #<n>` counts only with a "ship as is" there.
# The owner-only fields read it too (io.owner_opened): `tail_code: ratified` needs "Push as is",
# `review: skipped:trivial` needs "Skip review".
# Questions that name no task are not kept.
#
# REFUSES (PreToolUse, every mode): a call that already carries `answers` - the agent would
# be answering for the owner.
#
# SAFETY: fail-open on any internal error; silent on allow. No answer recorded = the finding
# keeps blocking and the owner-only fields stay closed.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export TEAMWRIGHT_HOOKS_DIR="$HERE"
command -v python3 >/dev/null 2>&1 || exit 0

IFS= read -r -d '' _tw_py <<'PY' || true
import os, re, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.environ["TEAMWRIGHT_HOOKS_DIR"])
try:
    import _hookio as io, _task as task
except Exception:
    sys.exit(0)

data = io.load_input()
if not isinstance(data, dict) or data.get("tool_name") != "AskUserQuestion":
    sys.exit(0)
if io.event(data) == "PreToolUse":
    if (data.get("tool_input") or {}).get("answers"):
        io.deny("OWNER ANSWER: this AskUserQuestion call already carries `answers`. Only the "
                "person answers: send the questions without that field.", "owner-answer", data, hard=True)
    sys.exit(0)
if io.event(data) != "PostToolUse":
    sys.exit(0)
# the tool's result only, never tool_input: the input is what the agent wrote
resp = data.get("tool_response")
answers = resp.get("answers") if isinstance(resp, dict) else None
if not isinstance(answers, dict):
    sys.exit(0)
ids = re.compile(r"(?<![A-Za-z0-9_-])(?:%s)(?![A-Za-z0-9_])" % task.TASK_ID)
for question, answer in answers.items():
    named = sorted(set(ids.findall(str(question))))
    if named and isinstance(answer, str) and answer.strip():
        io.append_jsonl(os.path.join(io.state_dir(data, "sessions"), "owner-answers.jsonl"),
                        {"ts": io.now(), "session_id": io.actor(data)["session_id"], "tasks": named,
                         "question": str(question)[:300], "answer": answer.strip()[:300]})
PY
python3 -c "$_tw_py"
exit 0
