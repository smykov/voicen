#!/usr/bin/env bash
# sensitive-guard.sh — Claude Code PreToolUse gate (Read, Grep, Bash). Tier T3.
#
# WHY. Whatever an agent reads enters its context and leaves for the model provider. A
# `.env`, a key or a production dump read "to check a setting" is sent out with the next
# turn, and an injected instruction only has to ask for it (threat model TM-03; the
# injection fixtures replayed it as a gap). The project states what may reach the model
# in docs/ai-policy.md; this hook refuses the paths it names.
#
# REFUSES reading a path that matches `sensitive_paths` in .teamwright/config.yml
# (default below; `sensitive_paths: []` turns it off): Read and Grep by their path, and a
# Bash command that names such a path as a word, after `@` (curl --data @.env) or `<`,
# or as `file://`. A name ending in .example, .sample, .template or .dist is allowed - the
# kit's own docs tell projects to commit those.
# NOT SEEN: a path built at run time ($(printf .e)nv, a variable, a glob such as .e*),
# a program that opens the file itself (a test, a script). The policy and the runner's
# isolation still apply (SECURITY.md).
#
# MODE: the project's gate mode (gate-first warns, enforce refuses).
# SAFETY: fail-open on any internal error; silent on allow.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export TEAMWRIGHT_HOOKS_DIR="$HERE"
command -v python3 >/dev/null 2>&1 || exit 0

IFS= read -r -d '' _tw_py <<'PY' || true
import fnmatch, os, re, shlex, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.environ["TEAMWRIGHT_HOOKS_DIR"])
try:
    import _hookio as io, _config
except Exception:
    sys.exit(0)

data = io.load_input()
tool = (data or {}).get("tool_name") or ""
if not data or io.event(data) != "PreToolUse" or tool not in ("Read", "Grep", "Bash"):
    sys.exit(0)
root = io.project_root(data)
try:
    cfg = _config.parse_yaml(open(os.path.join(root, _config.CONFIG), encoding="utf-8").read())
    cfg = cfg if isinstance(cfg, dict) else {}
except Exception:
    cfg = {}
patterns = _config.sensitive_paths(cfg)
if not patterns:
    sys.exit(0)
ALLOWED_SUFFIX = (".example", ".sample", ".template", ".dist")


def hit(raw):
    """The pattern a path matches, or None."""
    p = (raw or "").strip().strip("'\"")
    if p.startswith("file://"):
        p = p[7:]
    if not p or p.endswith(ALLOWED_SUFFIX):
        return None
    try:
        rel = os.path.relpath(os.path.join(root, p), root) if not os.path.isabs(p) else os.path.relpath(p, root)
    except ValueError:
        rel = p
    rel = rel.replace(os.sep, "/")
    if rel.startswith("../"):
        rel = p.replace(os.sep, "/")
    base = rel.rsplit("/", 1)[-1]
    for pat in patterns:
        if fnmatch.fnmatchcase(rel, pat) or ("/" not in pat and fnmatch.fnmatchcase(base, pat)) \
                or (pat.endswith("/**") and (rel + "/").startswith(pat[:-2])):
            return pat
    return None


inp = data.get("tool_input") or {}
found = None
if tool == "Read":
    found = (inp.get("file_path"), hit(inp.get("file_path")))
elif tool == "Grep":
    found = (inp.get("path"), hit(inp.get("path")))
else:
    cmd = inp.get("command") or ""
    try:
        lex = shlex.shlex(cmd, posix=True, punctuation_chars=";&|()<>")
        lex.whitespace_split = True
        words = list(lex)
    except ValueError:
        words = cmd.split()
    # a write is not a read: the destination of cp/install/touch and the target of `>` /
    # `>>` are skipped (`cp .env.example .env` sets a project up)
    seg, prev = [], ""
    WRITERS = ("cp", "install", "touch")
    segs = []
    for w in words:
        if w and all(ch in ";&|()" for ch in w):
            segs.append(seg)
            seg = []
        else:
            seg.append(w)
    segs.append(seg)
    for seg in segs:
        args = [x for x in seg if not x.startswith("-")]
        dest = args[-1] if args and seg and seg[0].rsplit("/", 1)[-1] in WRITERS and len(args) >= 2 else None
        prev = ""
        for i, w in enumerate(seg):
            if prev in (">", ">>") or (w == dest and i == len(seg) - 1):
                prev = w
                continue
            prev = w
            if w in (">", ">>", "<"):
                continue
            for cand in (w, w.lstrip("@<"), w.split("=", 1)[1].lstrip("@<") if "=" in w else None):
                if cand and hit(cand):
                    found = (cand, hit(cand))
                    break
            if found:
                break
        if found:
            break
if not found or not found[1]:
    sys.exit(0)
io.deny("SENSITIVE PATH: %s matches `%s` in sensitive_paths - what an agent reads goes to the "
        "model provider, and docs/ai-policy.md keeps it out. Use the committed example "
        "(.env.example) or ask the owner for the one value you need. A false match is changed "
        "by the owner in .teamwright/config.yml (sensitive_paths)." % (found[0], found[1]),
        "sensitive-guard", data)
PY
python3 -c "$_tw_py"
exit 0
