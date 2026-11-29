"""_ci.py - the state of a CI workflow's runs at one commit, read from GitHub (stdlib only).

One reader for two callers that must agree on what "green" means:
  - scripts/tw-gate: a green run of the area's `ci_gate` workflow at HEAD stands in for the
    local gate (docs/process/gates.md, "A green CI run in place of the gate");
  - the router (tw-next.py) and tw-github.py: a task whose record says `ci_wait:` is not
    offered to its stage while the run it waits for is alive.

  state(project, workflow, sha, gh=None) -> {"state", "url", "reason", "conclusion"}

state is one of
  running    a run of the workflow at that commit has not finished
  success    the latest finished run at that commit concluded success (and none is running)
  failure    it concluded failure, timed_out or startup_failure
  cancelled  it was cancelled, skipped or neutral: no result either way
  missing    no run of the workflow at that commit
  unknown    gh is missing, not logged in, did not answer, or the workflow is not found

Never raises. `gh` is the binary to call; the default is `gh`.
"""
import json
import subprocess

TIMEOUT = 20
FAILED = ("failure", "timed_out", "startup_failure", "action_required")


def parse_wait(value):
    """`ci_wait: <workflow>@<sha>` -> (workflow, sha), or None when it is not that shape."""
    if not isinstance(value, str) or "@" not in value:
        return None
    wf, _, sha = value.strip().rpartition("@")
    wf, sha = wf.strip(), sha.strip().lower()
    if not wf or len(sha) < 7 or any(ch not in "0123456789abcdef" for ch in sha):
        return None
    return wf, sha


def _out(state, url="", reason="", conclusion=""):
    return {"state": state, "url": url or "", "reason": reason or "", "conclusion": conclusion or ""}


def state(project, workflow, sha, gh=None):
    if not workflow or not sha:
        return _out("unknown", reason="no workflow or commit given")
    cmd = [gh or "gh", "run", "list", "--workflow", workflow, "--commit", sha, "--limit", "20",
           "--json", "databaseId,status,conclusion,url,headSha,createdAt"]
    try:
        p = subprocess.run(cmd, cwd=project, capture_output=True, text=True, timeout=TIMEOUT)
    except FileNotFoundError:
        return _out("unknown", reason="gh is not installed")
    except (OSError, subprocess.TimeoutExpired) as e:
        return _out("unknown", reason="gh did not answer: %s" % e)
    if p.returncode != 0:
        lines = (p.stderr or p.stdout or "gh failed").strip().splitlines()
        return _out("unknown", reason=(lines[0] if lines else "gh failed")[:200])
    try:
        runs = json.loads(p.stdout or "[]")
    except ValueError:
        return _out("unknown", reason="gh returned something other than JSON")
    if not isinstance(runs, list):
        return _out("unknown", reason="gh returned something other than a list")
    sha = sha.lower()
    runs = [r for r in runs if isinstance(r, dict) and str(r.get("headSha") or "").lower().startswith(sha)]
    if not runs:
        return _out("missing", reason="no run of %s at %s" % (workflow, sha[:10]))
    live = [r for r in runs if r.get("status") != "completed"]
    if live:
        return _out("running", live[0].get("url"), "%s at %s is %s" % (workflow, sha[:10], live[0].get("status")))
    last = sorted(runs, key=lambda r: str(r.get("createdAt") or ""))[-1]
    c = str(last.get("conclusion") or "").lower()
    if c == "success":
        return _out("success", last.get("url"), "%s at %s: success" % (workflow, sha[:10]), c)
    if c in FAILED:
        return _out("failure", last.get("url"), "%s at %s: %s" % (workflow, sha[:10], c), c)
    return _out("cancelled", last.get("url"), "%s at %s: %s" % (workflow, sha[:10], c or "no conclusion"), c)


if __name__ == "__main__":   # scripts/tw-gate: python3 _ci.py <project> <workflow> <sha> [gh]
    import sys
    a = sys.argv[1:]
    if len(a) < 3:
        sys.stderr.write("usage: _ci.py <project> <workflow> <sha> [gh]\n")
        sys.exit(2)
    print(json.dumps(state(a[0], a[1], a[2], a[3] if len(a) > 3 else None)))
