#!/usr/bin/env python3
"""Minimal task-record reader shared by the teamwright hooks (stdlib only).

A task record is docs/tasks/<ID>.md with YAML-like front matter between two
`---` lines. Only the subset the hooks need is parsed: top-level `key: value`
pairs and one level of nested keys (e.g. the `analysis:` block). Values may
continue on deeper-indented lines (block scalars `|` / `>`).

CLI (used by the shell hooks):
    _task.py get <file|-> <key>          print a top-level value ('' if absent)
    _task.py analysis-ok <file|->        exit 0 if the analysis block is complete
"""
import os
import re
import sys

REQUIRED_ANALYSIS = os.environ.get(
    "TEAMWRIGHT_ANALYSIS_FIELDS", "root_cause evidence invariant seam approach"
).split()

# An rca task's deliverable is the analysis itself, so it cannot be exempt from it:
# root cause + evidence + the decision that removes the class.
REQUIRED_RCA = os.environ.get(
    "TEAMWRIGHT_RCA_FIELDS", "root_cause evidence decision"
).split()

PLACEHOLDER = re.compile(r"^(\.\.\.|…|todo|tbd|n/?a|none|-|<[^>]*>|\?+)$", re.I)
TASK_ID = os.environ.get("TEAMWRIGHT_TASK_ID_RE", r"[A-Z][A-Z0-9]*-\d+")


def is_task_file(name):
    """True for a task record's file name, `<ID>.md` (T-12.md) - not a template (_*.md) and
    not a side file such as T-089.history.md or T-12.notes.md."""
    return bool(re.fullmatch(r"(?:%s)\.md" % TASK_ID, name or ""))


def front_matter(text):
    """Return the front-matter lines (without the --- fences)."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return []
    for i in range(1, len(lines)):
        if lines[i].strip() == "---":
            return lines[1:i]
    return []


def _clean(value):
    value = value.strip()
    if value in ("|", ">", "|-", ">-"):
        return ""
    if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
        value = value[1:-1]
    return value.strip()


def parse(text):
    """-> dict: top-level key -> str value, or dict for nested blocks."""
    out = {}
    cur_key = None      # current top-level key with a nested/continued body
    cur_sub = None      # current nested key
    sub_indent = None
    for raw in front_matter(text):
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        line = raw.strip()
        m = re.match(r"^([A-Za-z_][\w-]*):(?:\s+(.*))?$", line)
        if indent == 0 and m:
            cur_key, cur_sub, sub_indent = m.group(1), None, None
            out[cur_key] = _clean(m.group(2) or "")
            continue
        if cur_key is None:
            continue
        val = out.get(cur_key)
        if m and (sub_indent is None or indent == sub_indent) and (
            isinstance(val, dict) or val == ""
        ):
            if not isinstance(val, dict):
                out[cur_key] = val = {}
            sub_indent = indent
            cur_sub = m.group(1)
            val[cur_sub] = _clean(m.group(2) or "")
            continue
        # continuation line
        if isinstance(val, dict) and cur_sub is not None:
            val[cur_sub] = (val[cur_sub] + " " + line).strip()
        elif isinstance(val, str):
            out[cur_key] = (val + " " + line).strip()
    return out


def status(rec):
    raw = rec.get("status") or ""
    return raw.split()[0] if isinstance(raw, str) and raw.split() else ""


def is_rca(rec):
    return bool(rec) and (rec.get("type") or "").strip() == "rca"


def _str(rec, key):
    v = rec.get(key) if rec else None
    return v.strip() if isinstance(v, str) else ""


def is_incident(rec):
    return _str(rec, "type") == "incident"


def when(value):
    """A record's time (`2026-01-31T14:05Z`, an offset, or no zone = UTC) as an aware
    datetime; None when it is not a date with a time."""
    import datetime
    v = (value or "").strip().replace(" ", "T", 1)
    if not re.match(r"^\d{4}-\d\d-\d\dT\d\d:\d\d", v):
        return None
    try:
        t = datetime.datetime.fromisoformat(re.sub(r"Z$", "+00:00", v))
    except ValueError:
        return None
    return t if t.tzinfo else t.replace(tzinfo=datetime.timezone.utc)


def restoring(rec):
    """An incident that is still on: detected, P0 or P1, not restored. Only then may its
    task be IN_PROGRESS and its code be edited without an analysis: the service comes back
    first. A filled `restored_at` (whatever it says) ends it."""
    return (is_incident(rec) and when(_str(rec, "detected_at")) is not None
            and _str(rec, "priority").upper() in ("P0", "P1") and not _str(rec, "restored_at"))


POSTMORTEM = ("Timeline", "Cause", "Why the gates missed it", "Follow-up")


def postmortem(text):
    """{field: text} of the record's `## Postmortem` (`- **Cause**: ...`)."""
    out, cur = {}, None
    names = {n.lower(): n for n in POSTMORTEM}
    for line in section(text, "Postmortem").splitlines():
        m = re.match(r"^\s*(?:[-*]\s+)?\*\*([^*]+?):?\*\*\s*:?\s*(.*)$", line)
        if m:
            cur = names.get(m.group(1).strip().lower())
            if cur:
                out[cur] = m.group(2).strip()
        elif cur and line.strip():
            out[cur] = (out[cur] + " " + line.strip()).strip()
    return out


def incident_gaps(root, rec, text):
    """What an incident still lacks before DONE; [] for any other task."""
    if not is_incident(rec):
        return []
    gaps = []
    a, b = when(_str(rec, "detected_at")), when(_str(rec, "restored_at"))
    if a is None:
        gaps.append("`detected_at:` (date and time, e.g. 2026-01-31T14:05Z)")
    if b is None:
        gaps.append("`restored_at:` (date and time)")
    if a and b and b < a:
        gaps.append("`restored_at:` is earlier than `detected_at:`")
    if _str(rec, "severity").lower() not in ("critical", "high", "medium", "low"):
        gaps.append("`severity:` critical | high | medium | low")
    cause = _str(rec, "caused_by")
    if not cause or PLACEHOLDER.match(cause):
        gaps.append("`caused_by:` (a task id, a commit, `external: <what>` or `unknown: <why>`)")
    pm = postmortem(text)
    lack = [n for n in POSTMORTEM if not pm.get(n) or PLACEHOLDER.match(pm[n])]
    if lack:
        gaps.append("`## Postmortem`: " + ", ".join("**%s**" % n for n in lack))
    if "Follow-up" not in lack:
        try:
            with open(os.path.join(root, "docs", "failures.md"), encoding="utf-8", errors="replace") as fh:
                rows = {m.group(1) for m in (re.match(r"^\|\s*(F-\d+)\s*\|", ln) for ln in fh if "<" not in ln) if m}
        except OSError:
            rows = set()
        if not rows & set(re.findall(r"\bF-\d+\b", pm["Follow-up"])):
            gaps.append("**Follow-up** names no `F-NNN` that is a filled row of docs/failures.md")
    return gaps


def required_fields(rec):
    return REQUIRED_RCA if is_rca(rec) else REQUIRED_ANALYSIS


def analysis_missing(rec):
    """List of missing analysis fields; [] when complete or legitimately exempt.

    `analysis: skipped:trivial` is the only exemption, and never for an rca task or an
    incident (declaring a task rca must not be a way around the analysis). An incident that
    is still on has none missing yet: it is asked for once `restored_at` is set."""
    if restoring(rec):
        return []
    a = rec.get("analysis")
    fields = required_fields(rec)
    if (isinstance(a, str) and a.replace(" ", "").startswith("skipped:trivial")
            and not is_rca(rec) and not is_incident(rec)):
        return []
    if not isinstance(a, dict):
        return list(fields)
    return [f for f in fields
            if not a.get(f) or PLACEHOLDER.match(a.get(f, "").strip())]


def first_word(value):
    return value.split()[0] if isinstance(value, str) and value.split() else ""


def body(text):
    """Text after the front matter ('' when there is none)."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return text
    for i in range(1, len(lines)):
        if lines[i].strip() == "---":
            return "\n".join(lines[i + 1:])
    return ""


def section(text, name):
    """Body of the `## <name>` section of a task record ('' when absent), up to the next
    `## ` heading."""
    out, inside = [], False
    for line in body(text).splitlines():
        if re.match(r"^##\s", line):
            if inside:
                break
            inside = line[2:].strip().lower() == name.lower()
            continue
        if inside:
            out.append(line)
    return "\n".join(out)


def _without_placeholders(text):
    """Text with HTML comments and template placeholder blocks removed - a block that
    starts a line with `<` and ends a line with `>` (`<test-writer: ...>`)."""
    text = re.sub(r"(?s)<!--.*?-->", "", text)
    return re.sub(r"(?ms)^<[^<\n][^\n]*?(\n[^\n]*?)*?>[ \t]*$", "", text)


def tests_written(text):
    """True when the record's `## Tests` section holds something besides the template
    placeholder: the test-writer's first spawn wrote the red tests down."""
    return bool(_without_placeholders(section(text, "Tests")).strip())


def tests_none(text):
    """True when `## Tests` starts with `none`: the record says the task has no tests."""
    lines = [l for l in _without_placeholders(section(text, "Tests")).splitlines() if l.strip()]
    return bool(lines) and bool(re.match(r"^\W*none\b", lines[0], re.I))


def failure_branches(text):
    """True when `## Tests` has a `### Failure branches` heading followed by a table row
    (the test-writer's second spawn, in the implement stage)."""
    sec = section(text, "Tests")
    m = re.search(r"(?im)^###\s+failure branches\b.*$", sec)
    if not m:
        return False
    rows = [l for l in sec[m.end():].splitlines() if l.strip().startswith("|")
            and not set(l.strip().strip("|").replace("|", "")) <= set("-: ")]
    return len(rows) >= 2  # header + one row


HANDOFF_CAUSES = ("missing-decision", "access", "evidence", "too-large", "escalation", "other")


def handoffs(text):
    """Entries of the `## Handoff` section, oldest first: a stage that had to stop left the
    question and what is established (docs/process/handoff.md). Each {n, stage,
    cause, question, answer}; no `answer` = the task waits for the owner."""
    out = []
    for line in re.sub(r"(?s)<!--.*?-->", "", section(text, "Handoff")).splitlines():
        m = re.match(r"^###\s+(\d+)\s*(?:-|\u2013|\u2014)\s*([\w-]+)\s*(?:-|\u2013|\u2014)\s*([\w-]+)", line)
        if m:
            cause = m.group(3).lower()
            out.append({"n": int(m.group(1)), "stage": m.group(2).lower(),
                        "cause": cause if cause in HANDOFF_CAUSES else "other", "question": "", "answer": ""})
            continue
        m = re.match(r"^\W*(question|answer)\W*:\W*(.*)$", line, re.I)
        if m and out:
            out[-1][m.group(1).lower()] = m.group(2).strip()
    return out


def open_handoff(text):
    """The last handoff when nobody has answered it, else None."""
    h = handoffs(text)
    return h[-1] if h and not h[-1]["answer"] else None


def _cells(line):
    return [c.strip().strip("`").strip() for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]


def branch_areas(text, areas):
    """[(guarantee, {area, ...})] for the rows of `### Failure branches` whose area can be
    told: the row's `Area` column, else the area that owns the file its `Mutation` cell
    names (`file::symbol`; the longest matching source_dirs / test_dirs / workdir wins, two
    areas on the same directory both count). Rows marked `not runnable locally` have no
    catalog entry by design and are left out, like rows that name no known area."""
    sec = section(text, "Tests")
    m = re.search(r"(?im)^###\s+failure branches\b.*$", sec)
    if not m:
        return []
    rest = re.split(r"(?m)^#{1,3}\s", sec[m.end():], maxsplit=1)[0]
    rows = [_cells(l) for l in rest.splitlines() if l.strip().startswith("|")]
    if len(rows) < 3:
        return []
    head = [c.lower() for c in rows[0]]
    col = lambda name: next((i for i, c in enumerate(head) if c.startswith(name)), None)  # noqa: E731
    c_area, c_mut = col("area"), col("mutation")
    dirs = []
    for a in areas or []:
        if not (isinstance(a, dict) and a.get("name")):
            continue
        for k in ("source_dirs", "test_dirs", "workdir"):
            v = a.get(k)
            for d in v if isinstance(v, list) else [v] if v else []:
                d = os.path.normpath(str(d)).strip("/")
                if d not in ("", "."):
                    dirs.append((d, str(a["name"])))
    names = {str(a["name"]) for a in areas or [] if isinstance(a, dict) and a.get("name")}
    out = []
    for r in rows[1:]:
        if set("".join(r)) <= set("-: ") or "not runnable locally" in " ".join(r).lower():
            continue
        cell = lambda i: r[i] if i is not None and i < len(r) else ""  # noqa: E731
        owners = {cell(c_area)} & names
        if not owners:
            f = re.match(r"[`\s]*([^\s`:]+)", cell(c_mut))
            path = os.path.normpath(f.group(1)) if f else ""
            hits = [(len(d), n) for d, n in dirs if path == d or path.startswith(d + "/")]
            owners = {n for size, n in hits if size == max(h[0] for h in hits)}
        if owners:
            out.append((r[0], owners))
    return out


def missing_catalogs(root, tid, text, areas):
    """[(area, guarantee)]: areas of the task's failure branches without a catalog
    docs/tasks/<ID>.<area>.mutants/ holding a .mutant file. Empty when one area covers every
    branch: the shared docs/tasks/<ID>.mutants/ serves a one-area task."""
    rows = branch_areas(text, areas)
    if not rows or set.intersection(*(o for _, o in rows)):
        return []

    def has(area):
        d = os.path.join(root, "docs", "tasks", "%s.%s.mutants" % (tid, area))
        return os.path.isdir(d) and any(f.endswith(".mutant") for f in os.listdir(d))

    out, seen = [], set()
    for guarantee, owners in rows:
        if any(has(a) for a in owners):
            continue
        area = sorted(owners)[0]
        if area not in seen:
            seen.add(area)
            out.append((area, guarantee))
    return out


def task_stage(rec):
    """The `stage:` field of a task record, lower-case ('' when absent)."""
    v = rec.get("stage") if isinstance(rec.get("stage"), str) else ""
    return v.strip().lower()


# A code file, as the analysis gate's check 2 reads it: anything outside docs/, .teamwright/,
# .claude/, .github/ and top-level Markdown files ($TEAMWRIGHT_NONCODE_RE overrides).
NONCODE_RE = os.environ.get("TEAMWRIGHT_NONCODE_RE",
                            r"^(docs/|\.teamwright/|\.claude/|\.github/|[^/]*\.md$)")


def is_code(path):
    return bool(path) and not path.startswith("..") and not re.search(NONCODE_RE, path)


def code_changed(root, tid):
    """True when the task changes code: a commit whose message names the task id (subject,
    body or trailer - the commit convention), or a tracked uncommitted change in the tree,
    touches a code file (is_code). An rca exit (b)/(c) or a docs-only task does not. False
    when git is unavailable (nothing to check against)."""
    import subprocess

    def git(*args):
        try:
            p = subprocess.run(("git",) + args, cwd=root, capture_output=True, text=True, timeout=20)
        except Exception:
            return ""
        return p.stdout if p.returncode == 0 else ""

    pat = r"(^|[^A-Za-z0-9_-])" + re.escape(tid) + r"([^A-Za-z0-9_]|$)"
    files = git("log", "--format=", "--name-only", "-E", "--grep=" + pat, "HEAD").splitlines()
    files += git("diff", "--name-only", "HEAD").splitlines()
    return any(is_code(f.strip()) for f in files)


def task_base(root, tid):
    """The parent of the oldest commit whose subject names the task first (on a task branch:
    among the branch's own commits); HEAD when the task has no commit yet."""
    import subprocess

    def git(_root, *args):
        try:
            p = subprocess.run(("git",) + args, cwd=root, capture_output=True, text=True, timeout=20)
        except Exception:
            return None
        return p.stdout if p.returncode == 0 else None

    rng = []
    head_branch = (git(root, "rev-parse", "--abbrev-ref", "HEAD") or "").strip()
    default = (git(root, "symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD") or "").strip()
    if not default:
        for b in ("origin/main", "origin/master", "main", "master"):
            if git(root, "rev-parse", "--verify", "-q", b + "^{commit}") is not None:
                default = b
                break
    if default and head_branch != default.split("/", 1)[-1]:
        mb = (git(root, "merge-base", "HEAD", default) or "").strip()
        if mb and mb != (git(root, "rev-parse", "HEAD") or "").strip():
            rng = ["%s..HEAD" % mb]
    log = git(root, "log", "--format=%H %s", *rng) or ""
    oldest = None
    for line in log.splitlines():
        sha, _, subject = line.partition(" ")
        ids = re.findall(r"(?<![A-Za-z0-9_-])([A-Z][A-Z0-9]*-[0-9]+)(?![A-Za-z0-9_])", subject)
        if ids and ids[0] == tid:
            oldest = sha
    if not oldest:
        return "HEAD"
    parent = git(root, "rev-parse", "-q", "--verify", oldest + "^")
    return parent.strip() if parent else None  # None: the task's commit is the root commit


def _rounds(root, tid, suffix, with_body=False):
    d = os.path.join(root, "docs", "tasks", tid + suffix)
    try:
        names = [f for f in os.listdir(d) if re.match(r"^\d+\.md$", f)]
    except OSError:
        return []
    out = []
    for n in sorted(int(f[:-3]) for f in names):
        try:
            with open(os.path.join(d, "%d.md" % n), encoding="utf-8", errors="replace") as fh:
                text = fh.read()
        except OSError:
            text = ""
        rec = parse(text)
        if with_body:
            rec["_body"] = body(text)
        out.append((n, rec))
    return out


def verify_rounds(root, tid):
    """[(round, record)] for docs/tasks/<tid>.verify/<n>.md, sorted by round.
    Each record also carries its body under the key `_body`."""
    return _rounds(root, tid, ".verify", with_body=True)


def validation_rounds(root, tid):
    """[(round, record)] for docs/tasks/<tid>.validation/<n>.md: task-validator's
    acceptance verdicts (`verdict:`, `commit:`), sorted by round."""
    return _rounds(root, tid, ".validation")


def review_rounds(root, tid):
    """[(round, record)] for docs/tasks/<tid>.reviews/<n>.md, sorted by round.
    The count of these files IS review_rounds; the task field is never trusted."""
    return _rounds(root, tid, ".reviews")



# Process records, not code: task, review, verify and validation records, sprints,
# process reviews, decisions and open questions. A commit that touches only these
# (a decision naming a task, a status change) does not make the task's checks stale.
# Same set as scripts/tw-ci-changes and scripts/tw-next.py (RECORD_RE).
RECORD_RE = re.compile(r"^docs/tasks/|^docs/sprints/|^docs/process-reviews/"
                       r"|^docs/(decisions|open-questions)\.md$")


def is_record(path):
    return bool(RECORD_RE.search(path or ""))


def findings(text, lines=False):
    """[(severity, category)] from the findings table of a review record: the first table
    with a Severity column (Category optional) under a heading that starts with "Findings"
    at any level, or - when no heading says so - the first such table in the record.
    Reviewers often put the table straight under `### Review round N`; reading only
    `## Findings` saw no findings there, so the blocking-threshold rule refused honest
    send-backs and let an APPROVE with blocking rows through. Rows without a severity
    are skipped. lines=True: (severity, category, the row's text)."""
    tables, cols, under, current = [], None, False, None
    for line in text.splitlines():
        m = re.match(r"^(#{1,6})\s+(.*)$", line)
        if m:
            under = m.group(2).strip().lower().startswith("findings")
            cols, current = None, None
            continue
        if not line.strip().startswith("|"):
            cols, current = None, None
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if cols is None:
            if current is not None:
                continue
            low = [c.lower() for c in cells]
            current = []
            if "severity" in low:
                cols = (low.index("severity"), low.index("category") if "category" in low else None)
                tables.append((under, current))
            continue
        if all(set(c) <= set("-: ") for c in cells):
            continue
        sev = cells[cols[0]] if cols[0] < len(cells) else ""
        if sev:
            cat = cells[cols[1]] if cols[1] is not None and cols[1] < len(cells) else ""
            current.append((sev, cat, line) if lines else (sev, cat))
    for under, rows in tables:
        if under:
            return rows
    return tables[0][1] if tables else []

_ROLLBACK = re.compile(r"^## Rollback\s*$(.*?)(?=^## |\Z)", re.M | re.S)
_COMPATIBLE = re.compile(r"^\s*[-*]?\s*\**Compatible\**\s*:\s*\**\s*(yes|no)\b", re.I | re.M)


def rollback(text):
    """The task record's `## Rollback` section: {"filled": bool, "compatible": "yes" | "no" |
    None}. Filled = a line that is not empty, a comment or a `<placeholder>`."""
    m = _ROLLBACK.search(text or "")
    if not m:
        return {"filled": False, "compatible": None}
    body = m.group(1)
    lines = [l.strip() for l in body.splitlines()
             if l.strip() and not l.strip().startswith(("<!--", "<", "#"))]
    c = _COMPATIBLE.search(body)
    return {"filled": bool(lines), "compatible": c.group(1).lower() if c else None}


FOLLOW_UP_SUFFIX = ".follow-ups"
FOLLOW_UP_CLASS = "review-follow-up"    # the older shared sprint task: its lines already sit in a task
FROM_FOLLOW_UP_CLASS = "from-follow-up"  # a task made from a follow-up: its own stay lines
_FU_SEVERITY = re.compile(r"\b(critical|high|medium|low)\b", re.I)
_FU_LINK = re.compile(r"(?:\u2192|->)\s*(%s)\s*$" % TASK_ID)
_FU_MUTANT = re.compile(r"^\S+\s+v\d+\s+mutant\b")
_FU_SECTION = re.compile(r"^## Follow-ups\s*$(.*?)(?=^## |\Z)", re.M | re.S)


def _fu_items(text, task, where, statuses, no_task=False):
    out = []
    for line in text.splitlines():
        m = re.match(r"\s*- \[ \]\s+(.+)$", line)
        if not m:
            continue
        item = m.group(1).strip()
        sev = None if _FU_MUTANT.match(item) else _FU_SEVERITY.search(item.split(":", 1)[0])
        severity = sev.group(1).capitalize() if sev else None
        linked = _FU_LINK.search(item)
        target = linked.group(1) if linked else None
        if target and statuses.get(target) in ("DONE", "DEFERRED"):
            continue                        # the task that took it over is closed
        tracked = bool(target and target in statuses)
        out.append({"task": task, "file": where, "text": item, "severity": severity,
                    "linked": target, "link_broken": bool(target and not tracked),
                    "needs_task": severity in ("Medium", "High", "Critical") and not tracked and not no_task})
    return out


def follow_ups(tasks_dir):
    """Open follow-ups: each task's own docs/tasks/<ID>.follow-ups/*.md, a `## Follow-ups`
    section left in a task record by an older kit, and the unchecked lines of older
    review-follow-up tasks. `- [x] ... - closed: <why>` is closed. A line ending in `-> T-NNN`
    is tracked while that task is open and closed with it; a link to no task counts as none.
    A Medium or higher finding with no task waits for the owner's decision, except in an older
    review-follow-up task and in a task itself made from a follow-up."""
    items = []
    try:
        names = sorted(os.listdir(tasks_dir))
    except OSError:
        return items
    records = {}
    for name in names:
        if is_task_file(name):
            text = read(os.path.join(tasks_dir, name)) or ""
            records[name[:-3]] = (text, parse(text))
    statuses = {tid: status(rec) for tid, (_t, rec) in records.items()}
    for name in names:
        path = os.path.join(tasks_dir, name)
        if name.endswith(FOLLOW_UP_SUFFIX) and os.path.isdir(path):
            tid = name[:-len(FOLLOW_UP_SUFFIX)]
            own = records.get(tid, ("", {}))[1]
            quiet = str(own.get("class") or "").strip() == FROM_FOLLOW_UP_CLASS
            for f in sorted(os.listdir(path)):
                if f.endswith(".md"):
                    items += _fu_items(read(os.path.join(path, f)) or "", tid,
                                       "docs/tasks/%s/%s" % (name, f), statuses, quiet)
        elif is_task_file(name):
            tid = name[:-3]
            text, rec = records[tid]
            cls = str(rec.get("class") or "").strip()
            if cls == FOLLOW_UP_CLASS:
                if status(rec) not in ("DONE", "DEFERRED"):
                    items += _fu_items(text, tid, "docs/tasks/" + name, statuses, True)
            else:
                sec = _FU_SECTION.search(text)
                if sec:
                    items += _fu_items(sec.group(1), tid, "docs/tasks/" + name, statuses,
                                       cls == FROM_FOLLOW_UP_CLASS)
    return items


def read(path):
    if path == "-":
        return sys.stdin.read()
    with open(path, encoding="utf-8", errors="replace") as fh:
        return fh.read()


def main(argv):
    if len(argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    cmd, src = argv[1], argv[2]
    try:
        rec = parse(read(src))
    except OSError:
        return 3
    if cmd == "get" and len(argv) > 3:
        v = rec.get(argv[3], "")
        print(v if isinstance(v, str) else "<block>")
        return 0
    if cmd == "analysis-ok":
        missing = analysis_missing(rec)
        if missing:
            print(" ".join(missing))
            return 1
        return 0
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
