"""change_kind: which evidence a task owes instead of a red test (docs/process/lifecycle.md,
Kinds of change). The field is a claim; this module checks it against the changed files.

  behaviour   (or no field) a red test first, a review: nothing here applies
  refactor    the tests are green before and after and are not edited; review
  infra       lint, plan or policy output, `## Rollback`; review always, never skipped
  dependency  manifests and lockfiles only; a patch or minor update may go without a review
  docs        texts only, their links resolve; may go without a review

Two answers, with opposite defaults when git or tw-gate cannot tell what changed:
  problems()     what keeps the task out of review - unknown means nothing to say (fail open)
  waiver()       whether it may close without a review and without the owner - unknown means no
"""
import json
import os
import re
import subprocess
import sys

import _config
import _deps
import _task

KINDS = ("behaviour", "refactor", "infra", "dependency", "docs")
SKIPPABLE = ("dependency", "docs")       # process.review.always takes kinds out of here

# Texts that steer the agents or say what is built: a change there is not "only documentation".
STEERING = re.compile(
    r"(^|/)(AGENTS|CLAUDE|CLAUDE\.local|GEMINI|SKILL|PRINCIPLES|copilot-instructions)\.md$"
    r"|(^|/)(\.claude|\.cursor|\.teamwright|\.serena|\.specify|agents|skills|commands|prompts|instructions)/"
    r"|^(docs/)?specs?/|^openspec/|^docs/(process|decisions)/"
    r"|^docs/(requirements|plan|day0|failures)[^/]*\.md$", re.I)
DOC_FILE = re.compile(r"\.(md|markdown|rst|adoc)$", re.I)                      # anywhere
DOC_ASSET = re.compile(r"^docs/.*\.(txt|png|jpe?g|gif|webp|svg|drawio|puml|mmd)$", re.I)
TEST_FILE = re.compile(
    r"(^|/)(tests?|spec|__tests__|__mocks__|fixtures?|testdata|test_data|integration_test|e2e|cypress|playwright)/"
    r"|(^|/)(test_[^/]*|conftest\.py|[^/]*[._-](test|tests|spec)\.[^/]+|[^/]*Tests?\.(java|kt|cs|swift|php|scala))$")
REQUIREMENTS = re.compile(r"(^|/)requirements[^/]*\.(txt|in)$")
LINK = re.compile(r"\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
VERSION = re.compile(r"(?<![\w.])v?(\d+)\.(\d+)(?:\.(\d+))?([-+.\w]*)")
SOURCE = re.compile(r"[a-z][a-z0-9+.\-]*://[^/\s\"'#]+", re.I)


def value(rec):
    """The task's `change_kind`, "" without one. An incident has its own rules."""
    if not isinstance(rec, dict) or rec.get("type") == "incident":
        return ""
    v = rec.get("change_kind")
    return v.split("#", 1)[0].strip().strip("'\"").lower() if isinstance(v, str) else ""


def _run(root, *cmd, timeout=30):
    try:
        p = subprocess.run(cmd, cwd=root, capture_output=True, text=True, errors="replace", timeout=timeout)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return p.stdout if p.returncode == 0 else None


def _gate(root, *args):
    tool = os.path.join(root, "scripts", "tw-gate")
    return _run(root, "bash", tool, *args) if os.path.isfile(tool) else None


def changed(root, tid):
    """The task's changed files without the process records; None when nobody can tell."""
    out = _gate(root, "--changed", tid)
    if out is None:
        return None
    return sorted({l.strip() for l in out.splitlines() if l.strip() and not _task.is_record(l.strip())})


def _config_of(root):
    try:
        cfg = _config.parse_yaml(open(os.path.join(root, _config.CONFIG), encoding="utf-8").read())
    except (OSError, ValueError):
        return {}
    return cfg if isinstance(cfg, dict) else {}


def _old(root, base, path):
    return _run(root, "git", "show", "%s:%s" % (base, path)) if base else None


def _new(root, path):
    try:
        return open(os.path.join(root, path), encoding="utf-8", errors="replace").read()
    except OSError:
        return None


def is_doc(path):
    return bool(DOC_FILE.search(path) or DOC_ASSET.search(path)) and not STEERING.search(path) \
        and not TEST_FILE.search(path) and not REQUIREMENTS.search(path)


def is_dependency(path):
    return _deps.is_manifest(path) or _deps.is_lockfile(path) or bool(REQUIREMENTS.search(path))


def _test_file(cfg, path):
    dirs = []
    for a in cfg.get("areas") or []:
        d = a.get("test_dirs") if isinstance(a, dict) else None
        dirs += [str(x) for x in d] if isinstance(d, list) else [str(d)] if d else []
    return bool(TEST_FILE.search(path)) or any(
        path.startswith(os.path.normpath(d).strip("/") + "/") for d in dirs if d.strip("/. "))


def _names(files):
    return ", ".join(files[:5]) + (" and %d more" % (len(files) - 5) if len(files) > 5 else "")


def broken_links(root, files):
    """`file -> target` for relative links of the changed Markdown files that lead nowhere."""
    out = []
    for f in files:
        text = _new(root, f) if f.lower().endswith((".md", ".markdown")) else None
        fenced = False
        for line in (text or "").splitlines():
            if re.match(r"^\s*(```|~~~)", line):
                fenced = not fenced
                continue
            for t in [] if fenced else LINK.findall(re.sub(r"`[^`]*`", "", line)):
                t = t.strip("<>").split("#", 1)[0].split("?", 1)[0].replace("%20", " ")
                if not t or re.match(r"^([a-z][a-z0-9+.\-]*:|//)", t, re.I) or "<" in t:
                    continue
                at = os.path.join(root, t.lstrip("/")) if t.startswith("/") else \
                    os.path.join(root, os.path.dirname(f), t)
                if not os.path.exists(at):
                    out.append("%s -> %s" % (f, t))
    return out


def problems(root, tid, kind, text):
    """Why the task's files or record do not fit its kind; [] when they do or when unknown."""
    if kind in ("", "behaviour") or kind not in KINDS:
        return []
    out = []
    if kind == "infra" and not _task.rollback(text)["filled"]:
        out.append("`change_kind: infra` needs a filled `## Rollback` section: how to back the change out")
    files = changed(root, tid)
    if files is None:
        return out
    cfg = _config_of(root)
    if kind == "docs":
        wrong = [f for f in files if not is_doc(f)]
        if wrong:
            out.append("`change_kind: docs` covers texts only, and the task changes %s (files that steer "
                       "agents, requirements and specs are not documentation)" % _names(wrong))
        dead = broken_links(root, files)
        if dead:
            out.append("links that lead nowhere: %s" % _names(dead))
    elif kind == "dependency":
        wrong = [f for f in files if not is_dependency(f)]
        if wrong:
            out.append("`change_kind: dependency` covers manifests and lockfiles only, and the task "
                       "changes %s" % _names(wrong))
    elif kind == "infra":
        wrong = [f for f in files if not (_config.is_infra(cfg, f) or is_doc(f))]
        if wrong:
            out.append("`change_kind: infra` covers infrastructure files (`infra_paths`) and their "
                       "documentation, and the task changes %s" % _names(wrong))
    elif kind == "refactor":
        base = _task.task_base(root, tid)
        edited = [f for f in files if _test_file(cfg, f)
                  and (lambda old: old is not None and old != _new(root, f))(_old(root, base, f))]
        if edited:
            out.append("`change_kind: refactor` keeps the existing tests as they are, and the task edits "
                       "%s" % _names(edited))
    return out


def _update_problem(root, tid, files):
    """Why this is not a plain patch or minor update; None when it is."""
    base = _task.task_base(root, tid)
    if not base:
        return "the versions before the task are unknown"
    declared = False
    for f in files:
        old, new = _old(root, base, f), _new(root, f)
        if old is None or new is None:
            return "%s was added or removed" % f
        if _deps.is_lockfile(f):
            fresh = sorted({s.lower() for s in SOURCE.findall(new)} - {s.lower() for s in SOURCE.findall(old)})
            if fresh:
                return "%s takes packages from a new source (%s)" % (f, _names(fresh))
            continue
        if not _deps.is_manifest(f):
            return "%s is not a manifest the audit reads" % f
        if VERSION.sub("#", old) != VERSION.sub("#", new):
            return "%s changes more than version numbers" % f
        for a, b in zip(VERSION.findall(old), VERSION.findall(new)):
            if a == b:
                continue
            x, y = ([int(n or 0) for n in v[:3]] for v in (a, b))
            if a[3] != b[3] or y < x or x[0] != y[0] or (x[0] == 0 and x[1] != y[1]):
                return "%s: %s -> %s is not a patch or minor update" % (
                    f, ".".join(n for n in a[:3] if n) + a[3], ".".join(n for n in b[:3] if n) + b[3])
        declared = declared or _deps.deps_changed(f, old, new)
    return None if declared else "no manifest declares a new version"


def _gate_problem(root, tid):
    """Which gate of the task has no green run on exactly this content; None when all have."""
    names = _gate(root, "--for-task", tid)
    if names is None:
        return "scripts/tw-gate cannot name the task's gates"
    logs = os.path.join(os.environ.get("TEAMWRIGHT_LOG_DIR") or os.path.join(root, ".teamwright", "logs"), "gate")
    for name in names.split():
        key = (_gate(root, name, "--_key") or "").split("\0")
        try:
            rec = json.load(open(os.path.join(logs, ("_top" if name == "--top" else name) + ".json"), encoding="utf-8"))
        except (OSError, ValueError):
            rec = {}
        if len(key) < 2 or not key[1] or rec.get("exit") != 0 or rec.get("key") != key[1] \
                or rec.get("key_after") != key[1]:
            return "no green `scripts/tw-gate %s` on the present content: run it" % name
    return None


def _audit_problem(root, tid):
    if not _config.sca_settings(_config_of(root)):
        return "the dependency audit is off (`tools.sca`), so nothing checks the new version"
    tool = os.path.join(root, "scripts", "tw-sec")
    if not os.path.isfile(tool) or _run(root, sys.executable or "python3", tool, "--for-task", tid,
                                        timeout=int(os.environ.get("TW_SEC_GATE_TIMEOUT", "45"))) is None:
        return "`scripts/tw-sec --for-task %s` is not clean" % tid
    return None


def waiver(root, tid, kind, text):
    """None when the kind lets this task close without a review, else why not."""
    if kind not in SKIPPABLE:
        return "no `change_kind` that may go without a review (%s)" % ", ".join(SKIPPABLE)
    proc = _config.process_of(_config_of(root))
    if kind in proc["review"]["always"]:
        return "the project reviews every `%s` change (`process.review.always`)" % kind
    files = changed(root, tid)
    if not files:
        return "no changed file of %s is known, so its kind cannot be checked" % tid
    bad = problems(root, tid, kind, text)
    if bad:
        return "; ".join(bad)
    if kind == "docs":
        return None
    return _update_problem(root, tid, files) or _audit_problem(root, tid) or _gate_problem(root, tid)
