#!/usr/bin/env python3
"""Reader for .teamwright/config.yml, shared by the gates and tw-install.py (stdlib only).

One parsing rule for both, so the mode the installer reports is the mode the gates
apply. The file is a small YAML subset or JSON (see docs/process/plugin.md in the kit).

Mode rule: `gate-first` (gates warn) only when the config says so explicitly;
a missing, unknown or unreadable mode is `enforce` (gates block). Failing towards
blocking is the safe side: a broken config must not silently switch gates off.
"""
import json
import os
import re

CONFIG = os.path.join(".teamwright", "config.yml")
MODES = ("gate-first", "enforce")
DEFAULT_MODE = "enforce"


# ---------------------------------------------------------------- YAML subset
def _scalar(v):
    v = v.strip()
    if not v:
        return ""
    if v[0] in "{[":
        try:
            return json.loads(v)
        except ValueError:
            if v[0] == "[" and v.endswith("]"):
                return [_scalar(x) for x in _split_flow(v[1:-1])]
            raise ValueError("bad flow value: %s" % v)
    if v[0] in "\"'" and v.endswith(v[0]) and len(v) >= 2:
        return json.loads(v) if v[0] == '"' else v[1:-1].replace("''", "'")
    low = v.lower()
    if low in ("true", "yes"):
        return True
    if low in ("false", "no"):
        return False
    if low in ("null", "~"):
        return None
    if re.fullmatch(r"-?\d+", v):
        return int(v)
    return v


def _split_flow(s):
    out, cur, q = [], "", None
    for ch in s:
        if q:
            cur += ch
            if ch == q:
                q = None
        elif ch in "\"'":
            q = ch
            cur += ch
        elif ch == ",":
            out.append(cur)
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur)
    return [x.strip() for x in out]


def _strip_comment(line):
    q = None
    for i, ch in enumerate(line):
        if q:
            if ch == q:
                q = None
        elif ch in "\"'":
            q = ch
        elif ch == "#" and (i == 0 or line[i - 1] in " \t"):
            return line[:i].rstrip()
    return line.rstrip()


def is_json(text):
    return text.lstrip().startswith("{")


def parse_yaml(text):
    """Block maps, `- ` lists (of scalars or maps), flow lists, one-line JSON values.
    A document starting with `{` is read as JSON."""
    if is_json(text):
        return json.loads(text)
    lines = []
    for raw in text.splitlines():
        if raw.strip() in ("---", "..."):
            continue
        line = _strip_comment(raw)
        if line.strip():
            lines.append((len(line) - len(line.lstrip(" ")), line.strip()))
    pos = [0]

    def block(indent):
        if pos[0] >= len(lines):
            return None
        if lines[pos[0]][1].startswith("- ") or lines[pos[0]][1] == "-":
            return seq(lines[pos[0]][0])
        return mapping(lines[pos[0]][0])

    def mapping(indent, into=None):
        out = into if into is not None else {}
        while pos[0] < len(lines):
            ind, s = lines[pos[0]]
            if ind < indent or s.startswith("- "):
                break
            if ind > indent:
                raise ValueError("unexpected indent: %s" % s)
            m = re.match(r"^([^:\s][^:]*?)\s*:(\s+(.*))?$", s)
            if not m:
                raise ValueError("expected key: value, got: %s" % s)
            key, val = m.group(1).strip().strip("\"'"), (m.group(3) or "")
            pos[0] += 1
            if val.strip():
                out[key] = _scalar(val)
            elif pos[0] < len(lines) and (lines[pos[0]][0] > ind or
                                          (lines[pos[0]][0] == ind and lines[pos[0]][1].startswith("- "))):
                out[key] = block(lines[pos[0]][0])
            else:
                out[key] = None
        return out

    def seq(indent):
        out = []
        while pos[0] < len(lines):
            ind, s = lines[pos[0]]
            if ind != indent or not (s.startswith("- ") or s == "-"):
                break
            rest = s[1:].strip()
            if re.match(r"^[^:\s\[{\"'][^:]*?\s*:(\s|$)", rest):
                # "- key: v" -> map whose keys continue at indent + 2
                lines[pos[0]] = (indent + 2, rest)
                out.append(mapping(indent + 2))
            elif rest:
                pos[0] += 1
                out.append(_scalar(rest))
            else:
                pos[0] += 1
                out.append(block(lines[pos[0]][0]) if pos[0] < len(lines) else None)
        return out

    res = block(0)
    if pos[0] < len(lines):
        raise ValueError("could not parse line: %s" % lines[pos[0]][1])
    return res or {}


# ---------------------------------------------------------------- mode
def mode_of(cfg):
    """Effective mode of a parsed config: explicit `gate-first`, otherwise enforce."""
    m = cfg.get("mode") if isinstance(cfg, dict) else None
    return m if m in MODES else DEFAULT_MODE


def read_mode(path):
    """Effective mode of a config file; missing or unreadable -> enforce."""
    try:
        with open(path, encoding="utf-8") as fh:
            return mode_of(parse_yaml(fh.read()))
    except (OSError, ValueError, UnicodeDecodeError):
        return DEFAULT_MODE


def set_mode(text, mode):
    """Config text with the top-level `mode` set to `mode` (JSON or YAML subset).

    JSON: the key is rewritten and the file re-serialised. YAML: an existing top-level
    `mode:` line is replaced (a trailing comment is kept); otherwise the key is inserted
    at the top level, after leading comments and a `version:` line when present."""
    if is_json(text):
        cfg = json.loads(text)
        cfg["mode"] = mode
        return json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"
    if re.search(r"^mode:", text, re.M):
        return re.sub(r"^mode:[ \t]*(\"[^\"\n]*\"|'[^'\n]*'|[^\s#]*)", "mode: " + mode, text,
                      count=1, flags=re.M)
    lines = text.splitlines(True)
    at = 0
    for i, line in enumerate(lines):
        s = line.strip()
        if not s or s.startswith("#") or s == "---":
            at = i + 1
            continue
        if re.match(r"^version:", line):
            at = i + 1
        break
    if at and not lines[at - 1].endswith("\n"):
        lines[at - 1] += "\n"
    lines.insert(at, "mode: %s\n" % mode)
    return "".join(lines)


# ---------------------------------------------------------------- process settings
# Parameters of fixed pipeline steps (`process:` in config.yml). The pipeline itself -
# statuses, roles, gates, records - never depends on them. A missing key means the
# behaviour before settings existed, so updating the kit changes nothing by itself.
SEVERITIES = ("low", "medium", "high")
PRIORITIES = ("P0", "P1", "P2", "P3")
PROCESS_DEFAULTS = {
    "review": {"blocking": "low", "always": []},
    "batch": {"max_tasks": 1, "by_priority": {"P0": 1, "P1": 1, "P2": 3, "P3": 3}, "parallel": 1},
    "autonomy": {"start": "ask", "continue": False},
    # sprint_first: among ready tasks of equal effective priority, those listed in the active
    # sprint file (the highest-numbered docs/sprints/<N>.md, its Tasks table) start first
    "ready": {"after": "verified", "sprint_first": False},
    "test_guard": "block",
    # one stage per session (`/teamwright:router`, the stage commands): how many tasks a
    # stage session takes, and when the router runs a stage whose queue is short
    "stages": {},           # filled below: {stage: {batch, min, max_wait_hours}}
    # model per stage; None = the role files' own `model:` front matter
    "models": {},
    # who picks the tasks of a stage: the router script (tw-next.py, deterministic, no task
    # files read by the model) or the session agent reading the records itself
    "router": {"select": "script"},
    # extra words for a closed question, as regular expressions matched at the start of
    # the Status cell in docs/open-questions.md (English and Russian are built in)
    "questions": {"closed_patterns": []},
    # how many tasks one /teamwright:flow session works before it ends with "continue in a
    # fresh session" (its context is re-read on every turn); 0 = no limit
    "flow": {"max_tasks_per_session": 2},
    # acceptance (task-validator): 0 = no limit, the behaviour before the setting existed.
    # acceptance_rounds N: an acceptance FAIL needs a behaviour defect (`defect:` in the
    # record), and after N FAIL rounds the next verdict is PASS or NEEDS_OWNER - a test gap
    # is a follow-up, not another full round. mutant_catalog_max: entries in a task's catalog
    "verify": {"acceptance_rounds": 0, "mutant_catalog_max": 0},
    # a named set of defaults for the keys below and above (PROFILES); every key set in the
    # config still wins. standard = the defaults as they are
    "profile": "standard",
    # requirements skill: roast rounds before the owner's approval, and the most functional
    # requirements (FR-NN) of a first release; 0 = no limit
    "requirements": {"max_rounds": 2, "max_fr": 0},
    # sprint skill: sprints before the first release; 0 = no limit
    "sprints": {"max": 0},
    # doctor `gate-budget`: the measured gate time an area may take, in seconds; 0 = off
    "gate": {"budget_seconds": 0},
    # the first release. prep: red-tests and implement wait until every item of docs/day0.md
    # is done or n/a (release-prep, "day 0"); deadline_days: calendar days from `start` (default:
    # the first commit) to the first release, shown by status/progress, never a gate; both end
    # with the tag release/first on the released commit
    "release": {"prep": False, "deadline_days": 0, "start": None},
}
RELEASE_TAG = "release/first"
MAX_DEADLINE_DAYS = 365
# Profiles: defaults for a kind of project, never a different pipeline. `fast` is for a first
# release in days (an MVP): blocking findings only, one roast round, few requirements and
# sprints, a gate that fits in a few minutes. A product with exact calculations (money,
# formulas, medicine) stays on `standard` as a whole: the profile is per project, not per task.
PROFILES = {
    "standard": {},
    "fast": {"review": {"blocking": "high"}, "requirements": {"max_rounds": 1, "max_fr": 8},
             "sprints": {"max": 2}, "gate": {"budget_seconds": 300},
             "release": {"prep": True, "deadline_days": 10}},
}
MAX_ROUNDS = 5
MAX_FR = 200
MAX_SPRINTS = 50
MAX_GATE_BUDGET = 7200
MAX_ACCEPTANCE_ROUNDS = 5
MAX_MUTANT_CATALOG = 500
# Recommended for new projects (offered by adopt, init and /teamwright:settings).
PROCESS_RECOMMENDED = {
    "review": {"blocking": "medium"},
    "batch": {"max_tasks": 3, "by_priority": {"P0": 1, "P1": 2, "P2": 3, "P3": 3}, "parallel": 1},
    "autonomy": {"start": "auto", "continue": True},
    "ready": {"after": "verified", "sprint_first": True},
    "models": {"analyze": "opus", "red-tests": "sonnet", "implement": "opus", "review": "opus",
               "verify": "opus"},
}
# A dependency counts as finished at VERIFIED/DONE (`verified`), or already at
# CODE_COMPLETE/DEPLOYED (`code_complete`: the dependent starts while the dependency's
# pipeline, deploy and verification still run; a VERIFY_FAIL there reopens the dependent).
READY_AFTER = ("verified", "code_complete")
# The test guard (scripts/hooks/test-guard.sh) has its own switch, independent of `mode`:
# gate-first projects block direct test runs too unless they say otherwise.
TEST_GUARD = ("block", "warn", "off")
# Kinds of change that may go without a review (_kind.py); `process.review.always` names the
# ones this project reviews anyway. It only makes the table stricter.
REVIEW_ALWAYS = ("dependency", "docs")
# Findings that block whatever the threshold: the threshold saves rounds on style and
# small drift, never on what is dangerous.
ALWAYS_BLOCKING = ("secret-leak", "security", "weakened-test", "done-not-working", "recurrence")
MAX_BATCH = 5
MAX_PARALLEL = 10
MAX_FLOW_TASKS = 50
# Stages of a task, in pipeline order. analyze covers TODO -> ANALYSIS -> IN_PROGRESS (and a
# re-analysis after VERIFY_FAIL); red-tests and implement are the two sub-stages of
# IN_PROGRESS (the task field `stage:`); review covers NEEDS_REVIEW; verify covers
# CODE_COMPLETE / DEPLOYED / VERIFIED. Push (DRAIN) is not a stage: the owner decides it.
STAGES = ("analyze", "red-tests", "implement", "review", "verify")
# The sub-stages stored in a task's `stage:` field while it is IN_PROGRESS.
TASK_STAGES = ("red-tests", "implement")
# Per stage: batch = tasks one stage session takes (one after another), min = tasks waiting
# before the router runs the stage while other work exists, max_wait_hours = the oldest
# waiting task runs the stage anyway after this long (0 = no age rule). P0/P1 tasks and
# "nothing else to do" always run it. Defaults: 1 / 1 / 0, the behaviour before stages.
STAGE_KEYS = ("batch", "min", "max_wait_hours")
# analyze only: `where: local` = the analysis is done with a person, never in the autonomous contour
ANALYZE_WHERE = ("any", "local")
STAGE_DEFAULTS = {"batch": 1, "min": 1, "max_wait_hours": 0}
STAGE_LIMITS = {"batch": (1, 10), "min": (1, 10), "max_wait_hours": (0, 168)}
ROUTER_SELECT = ("script", "agent")
MODEL_ALIASES = ("opus", "sonnet", "haiku", "fable")
MODEL_ID_RE = re.compile(r"^claude-[a-z0-9][a-z0-9.\-]*$")
PROCESS_DEFAULTS["stages"] = {st: dict(STAGE_DEFAULTS) for st in STAGES}
PROCESS_DEFAULTS["stages"]["analyze"]["where"] = "any"
PROCESS_DEFAULTS["models"] = {st: None for st in STAGES}
# Stage thresholds: one task per stage session, run as soon as one waits - the defaults.
# Raise review's batch/min when reviews pile up (fewer, fuller sessions; tasks wait longer).
PROCESS_RECOMMENDED["stages"] = {st: dict(STAGE_DEFAULTS) for st in STAGES}


def model_ok(v):
    """A model alias Claude Code accepts (`opus`, `sonnet`, ...) or a full model id."""
    v = str(v or "").strip()
    return v in MODEL_ALIASES or bool(MODEL_ID_RE.match(v))


def _in_range(v, lo, hi):
    return str(v).strip().isdigit() and lo <= int(v) <= hi


def _bool(v):
    if isinstance(v, bool):
        return v
    return str(v).strip().lower() in ("true", "yes", "on", "1")


def process_errors(cfg):
    """Validation messages for the `process:` block (closed list of keys)."""
    p = cfg.get("process") if isinstance(cfg, dict) else None
    if p is None:
        return []
    if not isinstance(p, dict):
        return ["process must be a mapping"]
    errs = []
    allowed = {"review": ("blocking", "always"), "batch": ("max_tasks", "by_priority", "parallel"),
               "autonomy": ("start", "continue"), "ready": ("after", "sprint_first"), "test_guard": None,
               "stages": STAGES, "models": STAGES, "router": ("select",),
               "questions": ("closed_patterns",), "flow": ("max_tasks_per_session",),
               "verify": ("acceptance_rounds", "mutant_catalog_max"), "profile": None,
               "requirements": ("max_rounds", "max_fr"), "sprints": ("max",), "gate": ("budget_seconds",),
               "release": ("prep", "deadline_days", "start")}
    for k, v in p.items():
        if k not in allowed:
            errs.append("process.%s: unknown key (known: %s)" % (k, ", ".join(allowed)))
            continue
        if k == "profile":
            if str(v).strip().lower() not in PROFILES:
                errs.append("process.profile must be one of %s" % ", ".join(PROFILES))
            continue
        if allowed[k] is None:
            if str(v).strip().lower() not in TEST_GUARD:
                errs.append("process.%s must be one of %s" % (k, ", ".join(TEST_GUARD)))
            continue
        if not isinstance(v, dict):
            errs.append("process.%s must be a mapping" % k)
            continue
        for sk in v:
            if sk not in allowed[k]:
                errs.append("process.%s.%s: unknown key (known: %s)" % (k, sk, ", ".join(allowed[k])))
    s = p.get("review") if isinstance(p.get("review"), dict) else {}
    if "blocking" in s and str(s["blocking"]).lower() not in SEVERITIES:
        errs.append("process.review.blocking must be one of %s" % ", ".join(SEVERITIES))
    if "always" in s and _review_always(s["always"]) is None:
        errs.append("process.review.always must be a list of %s" % ", ".join(REVIEW_ALWAYS))
    b = p.get("batch") if isinstance(p.get("batch"), dict) else {}
    if "max_tasks" in b and not (str(b["max_tasks"]).isdigit() and 1 <= int(b["max_tasks"]) <= MAX_BATCH):
        errs.append("process.batch.max_tasks must be 1..%d" % MAX_BATCH)
    if "parallel" in b and not (str(b["parallel"]).isdigit() and 1 <= int(b["parallel"]) <= MAX_PARALLEL):
        errs.append("process.batch.parallel must be 1..%d" % MAX_PARALLEL)
    bp = b.get("by_priority")
    if bp is not None:
        if not isinstance(bp, dict):
            errs.append("process.batch.by_priority must be a mapping P0..P3 -> 1..%d" % MAX_BATCH)
        else:
            for pk, pv in bp.items():
                if pk not in PRIORITIES or not (str(pv).isdigit() and 1 <= int(pv) <= MAX_BATCH):
                    errs.append("process.batch.by_priority.%s: priority P0..P3, value 1..%d" % (pk, MAX_BATCH))
    a = p.get("autonomy") if isinstance(p.get("autonomy"), dict) else {}
    if "start" in a and str(a["start"]).lower() not in ("ask", "auto"):
        errs.append("process.autonomy.start must be ask or auto")
    if "continue" in a and str(a["continue"]).strip().lower() not in ("true", "false", "yes", "no"):
        errs.append("process.autonomy.continue must be true or false")
    rd = p.get("ready") if isinstance(p.get("ready"), dict) else {}
    if "after" in rd and str(rd["after"]).lower() not in READY_AFTER:
        errs.append("process.ready.after must be one of %s" % ", ".join(READY_AFTER))
    if "sprint_first" in rd and str(rd["sprint_first"]).strip().lower() not in ("true", "false", "yes", "no"):
        errs.append("process.ready.sprint_first must be true or false")
    sg = p.get("stages") if isinstance(p.get("stages"), dict) else {}
    for st, v in sg.items():
        if st not in STAGES:
            continue  # reported above as an unknown key
        if not isinstance(v, dict):
            errs.append("process.stages.%s must be a mapping (%s)" % (st, ", ".join(STAGE_KEYS)))
            continue
        for k, x in v.items():
            if st == "analyze" and k == "where":
                if str(x).strip().lower() not in ANALYZE_WHERE:
                    errs.append("process.stages.analyze.where must be one of %s" % ", ".join(ANALYZE_WHERE))
            elif k not in STAGE_KEYS:
                errs.append("process.stages.%s.%s: unknown key (known: %s)" % (st, k, ", ".join(STAGE_KEYS)))
            elif not _in_range(x, *STAGE_LIMITS[k]):
                errs.append("process.stages.%s.%s must be %d..%d" % ((st, k) + STAGE_LIMITS[k]))
    ro = p.get("router") if isinstance(p.get("router"), dict) else {}
    if "select" in ro and str(ro["select"]).strip().lower() not in ROUTER_SELECT:
        errs.append("process.router.select must be one of %s" % ", ".join(ROUTER_SELECT))
    fl = p.get("flow") if isinstance(p.get("flow"), dict) else {}
    if "max_tasks_per_session" in fl and not _in_range(fl["max_tasks_per_session"], 0, MAX_FLOW_TASKS):
        errs.append("process.flow.max_tasks_per_session must be 0..%d (0 = no limit)" % MAX_FLOW_TASKS)
    vf = p.get("verify") if isinstance(p.get("verify"), dict) else {}
    if "acceptance_rounds" in vf and not _in_range(vf["acceptance_rounds"], 0, MAX_ACCEPTANCE_ROUNDS):
        errs.append("process.verify.acceptance_rounds must be 0..%d (0 = no limit)" % MAX_ACCEPTANCE_ROUNDS)
    if "mutant_catalog_max" in vf and not _in_range(vf["mutant_catalog_max"], 0, MAX_MUTANT_CATALOG):
        errs.append("process.verify.mutant_catalog_max must be 0..%d (0 = no limit)" % MAX_MUTANT_CATALOG)
    for blk, key, lo, hi, what in (("requirements", "max_rounds", 1, MAX_ROUNDS, ""),
                                   ("requirements", "max_fr", 0, MAX_FR, " (0 = no limit)"),
                                   ("sprints", "max", 0, MAX_SPRINTS, " (0 = no limit)"),
                                   ("gate", "budget_seconds", 0, MAX_GATE_BUDGET, " (0 = off)")):
        d = p.get(blk) if isinstance(p.get(blk), dict) else {}
        if key in d and not _in_range(d[key], lo, hi):
            errs.append("process.%s.%s must be %d..%d%s" % (blk, key, lo, hi, what))
    rl = p.get("release") if isinstance(p.get("release"), dict) else {}
    if "prep" in rl and str(rl["prep"]).strip().lower() not in ("true", "false", "yes", "no"):
        errs.append("process.release.prep must be true or false")
    if "deadline_days" in rl and not _in_range(rl["deadline_days"], 0, MAX_DEADLINE_DAYS):
        errs.append("process.release.deadline_days must be 0..%d (0 = no deadline)" % MAX_DEADLINE_DAYS)
    if "start" in rl and not re.match(r"^\d{4}-\d{2}-\d{2}$", str(rl["start"]).strip()):
        errs.append("process.release.start must be a date, YYYY-MM-DD")
    qs = p.get("questions") if isinstance(p.get("questions"), dict) else {}
    if "closed_patterns" in qs and _patterns(qs["closed_patterns"]) is None:
        errs.append("process.questions.closed_patterns must be a list of regular expressions")
    md = p.get("models") if isinstance(p.get("models"), dict) else {}
    for st, v in md.items():
        if st in STAGES and not model_ok(v):
            errs.append("process.models.%s must be a model alias (%s) or a model id (claude-...)"
                        % (st, ", ".join(MODEL_ALIASES)))
    return errs


def _review_always(v):
    """The kinds as a list, None when it is not one of known kinds."""
    v = v if isinstance(v, list) else None
    if v is None or any(str(x).strip().lower() not in REVIEW_ALWAYS for x in v):
        return None
    return [str(x).strip().lower() for x in v]


def _patterns(v):
    """A list of valid regular expressions (a single string is a list of one), else None."""
    if isinstance(v, str):
        v = [v]
    if not isinstance(v, list) or not all(isinstance(x, str) and x.strip() for x in v):
        return None
    try:
        for x in v:
            re.compile(x)
    except re.error:
        return None
    return [x.strip() for x in v]


def process_of(cfg):
    """Effective settings: {review: {blocking}, batch: {max_tasks, by_priority},
    autonomy: {start, continue}, ready: {after, sprint_first}, test_guard, stages: {stage: {batch, min,
    max_wait_hours}}, models: {stage: model or None}, router: {select},
    questions: {closed_patterns}, flow: {max_tasks_per_session}, explicit: [dotted keys set in the config]}.
    Invalid values fall back to the defaults (the installer refuses them on apply)."""
    p = cfg.get("process") if isinstance(cfg, dict) and isinstance(cfg.get("process"), dict) else {}
    out = json.loads(json.dumps(PROCESS_DEFAULTS))
    explicit = []
    prof = str(p.get("profile", "")).strip().lower()
    from_profile = []
    if prof in PROFILES:
        out["profile"] = prof
        explicit.append("profile")
        for blk, vals in PROFILES[prof].items():
            for k, v in vals.items():
                out[blk][k] = v
                from_profile.append("%s.%s" % (blk, k))
    r, b, a, rd = (p.get(k) if isinstance(p.get(k), dict) else {}
                   for k in ("review", "batch", "autonomy", "ready"))
    if str(r.get("blocking", "")).lower() in SEVERITIES:
        out["review"]["blocking"] = str(r["blocking"]).lower()
        explicit.append("review.blocking")
    if _review_always(r.get("always")) is not None:
        out["review"]["always"] = _review_always(r["always"])
        explicit.append("review.always")
    elif "always" in r:
        out["review"]["always"] = list(REVIEW_ALWAYS)   # unreadable: the strict reading
    if str(b.get("max_tasks", "")).isdigit() and 1 <= int(b["max_tasks"]) <= MAX_BATCH:
        out["batch"]["max_tasks"] = int(b["max_tasks"])
        explicit.append("batch.max_tasks")
    if str(b.get("parallel", "")).isdigit() and 1 <= int(b["parallel"]) <= MAX_PARALLEL:
        out["batch"]["parallel"] = int(b["parallel"])
        explicit.append("batch.parallel")
    if isinstance(b.get("by_priority"), dict):
        for pk, pv in b["by_priority"].items():
            if pk in PRIORITIES and str(pv).isdigit() and 1 <= int(pv) <= MAX_BATCH:
                out["batch"]["by_priority"][pk] = int(pv)
                explicit.append("batch.by_priority.%s" % pk)
    if str(a.get("start", "")).lower() in ("ask", "auto"):
        out["autonomy"]["start"] = str(a["start"]).lower()
        explicit.append("autonomy.start")
    if "continue" in a:
        out["autonomy"]["continue"] = _bool(a["continue"])
        explicit.append("autonomy.continue")
    if str(rd.get("after", "")).lower() in READY_AFTER:
        out["ready"]["after"] = str(rd["after"]).lower()
        explicit.append("ready.after")
    if "sprint_first" in rd:
        out["ready"]["sprint_first"] = _bool(rd["sprint_first"])
        explicit.append("ready.sprint_first")
    tg = str(p.get("test_guard", "")).strip().lower()
    if tg in TEST_GUARD:
        out["test_guard"] = tg
        explicit.append("test_guard")
    sg = p.get("stages") if isinstance(p.get("stages"), dict) else {}
    for st in STAGES:
        v = sg.get(st) if isinstance(sg.get(st), dict) else {}
        for k in STAGE_KEYS:
            if k in v and _in_range(v[k], *STAGE_LIMITS[k]):
                out["stages"][st][k] = int(v[k])
                explicit.append("stages.%s.%s" % (st, k))
        if st == "analyze" and str(v.get("where", "")).strip().lower() in ANALYZE_WHERE:
            out["stages"][st]["where"] = str(v["where"]).strip().lower()
            explicit.append("stages.analyze.where")
    md = p.get("models") if isinstance(p.get("models"), dict) else {}
    for st in STAGES:
        if st in md and model_ok(md[st]):
            out["models"][st] = str(md[st]).strip()
            explicit.append("models.%s" % st)
    ro = p.get("router") if isinstance(p.get("router"), dict) else {}
    if str(ro.get("select", "")).strip().lower() in ROUTER_SELECT:
        out["router"]["select"] = str(ro["select"]).strip().lower()
        explicit.append("router.select")
    fl = p.get("flow") if isinstance(p.get("flow"), dict) else {}
    if "max_tasks_per_session" in fl and _in_range(fl["max_tasks_per_session"], 0, MAX_FLOW_TASKS):
        out["flow"]["max_tasks_per_session"] = int(fl["max_tasks_per_session"])
        explicit.append("flow.max_tasks_per_session")
    qs = p.get("questions") if isinstance(p.get("questions"), dict) else {}
    if _patterns(qs.get("closed_patterns")) is not None:
        out["questions"]["closed_patterns"] = _patterns(qs["closed_patterns"])
        explicit.append("questions.closed_patterns")
    vf = p.get("verify") if isinstance(p.get("verify"), dict) else {}
    for k, hi in (("acceptance_rounds", MAX_ACCEPTANCE_ROUNDS), ("mutant_catalog_max", MAX_MUTANT_CATALOG)):
        if k in vf and _in_range(vf[k], 0, hi):
            out["verify"][k] = int(vf[k])
            explicit.append("verify." + k)
    for blk, key, lo, hi in (("requirements", "max_rounds", 1, MAX_ROUNDS), ("requirements", "max_fr", 0, MAX_FR),
                             ("sprints", "max", 0, MAX_SPRINTS), ("gate", "budget_seconds", 0, MAX_GATE_BUDGET)):
        d = p.get(blk) if isinstance(p.get(blk), dict) else {}
        if key in d and _in_range(d[key], lo, hi):
            out[blk][key] = int(d[key])
            explicit.append("%s.%s" % (blk, key))
    rl = p.get("release") if isinstance(p.get("release"), dict) else {}
    if "prep" in rl and str(rl["prep"]).strip().lower() in ("true", "false", "yes", "no"):
        out["release"]["prep"] = _bool(rl["prep"])
        explicit.append("release.prep")
    if "deadline_days" in rl and _in_range(rl["deadline_days"], 0, MAX_DEADLINE_DAYS):
        out["release"]["deadline_days"] = int(rl["deadline_days"])
        explicit.append("release.deadline_days")
    if re.match(r"^\d{4}-\d{2}-\d{2}$", str(rl.get("start") or "").strip()):
        out["release"]["start"] = str(rl["start"]).strip()
        explicit.append("release.start")
    out["explicit"] = explicit
    # keys the profile set and the config did not override
    out["from_profile"] = [k for k in from_profile if k not in explicit]
    return out


# Paths an agent must not read (sensitive-guard.sh): what it reads goes to the model
# provider. `sensitive_paths` in config.yml replaces the list; [] turns the guard off.
DEFAULT_SENSITIVE_PATHS = [".env", ".env.*", "*.pem", "*.key", "*.p12", "*.pfx", "id_rsa*",
                           "id_ed25519*", "*.sql.gz", "*.dump", "dumps/**", "secrets/**"]


def sensitive_paths(cfg):
    v = cfg.get("sensitive_paths") if isinstance(cfg, dict) else None
    if v is None:
        return list(DEFAULT_SENSITIVE_PATHS)
    if isinstance(v, str):
        v = [v]
    return [str(x).strip() for x in v if str(x).strip()] if isinstance(v, list) else list(DEFAULT_SENSITIVE_PATHS)


def mcp_outside_allow(root, cfg):
    """MCP servers in the project's .mcp.json that `mcp_allow` in config.yml does not list;
    None when there is no allow-list (nothing to compare with)."""
    allow = cfg.get("mcp_allow") if isinstance(cfg, dict) else None
    if not isinstance(allow, list):
        return None
    try:
        with open(os.path.join(root, ".mcp.json"), encoding="utf-8") as fh:
            servers = (json.load(fh) or {}).get("mcpServers") or {}
    except (OSError, ValueError, AttributeError):
        servers = {}
    names = {str(x).strip() for x in allow}
    return sorted(n for n in servers if n not in names)


# Changes whose failure outlives a revert of the code (review gate: `## Rollback`).
# `risky_paths: {migration: [...], api: [...], config: [...]}` replaces a kind's list;
# `risky_paths: {}` keeps the defaults, `migration: []` turns a kind off.
RISKY_KINDS = ("migration", "api", "config")
DEFAULT_RISKY_PATHS = {
    "migration": ["**/migrations/**", "**/migrate/**", "**/alembic/versions/**", "**/flyway/**",
                  "**/liquibase/**", "**/changelog/db.*"],
    "api": ["**/openapi*.yaml", "**/openapi*.yml", "**/openapi*.json", "**/swagger*.yaml",
            "**/swagger*.yml", "**/swagger*.json", "**/*.proto", "**/*.graphql", "**/*.graphqls"],
    "config": [],
}


def _glob_hit(path, pat):
    import fnmatch
    pats = [pat] + ([pat[3:]] if pat.startswith("**/") else [])
    return any(fnmatch.fnmatchcase(path, p) for p in pats)


def risky_kind(cfg, path):
    """migration | api | config when the path is a risky change, else None."""
    conf = cfg.get("risky_paths") if isinstance(cfg, dict) and isinstance(cfg.get("risky_paths"), dict) else {}
    for kind in RISKY_KINDS:
        pats = conf.get(kind) if isinstance(conf.get(kind), list) else DEFAULT_RISKY_PATHS[kind]
        if any(_glob_hit(path, str(p)) for p in pats):
            return kind
    return None


# Files a `change_kind: infra` task may change, besides documentation: `infra_paths` in the
# config replaces the list; what `risky_paths.config` names always counts.
DEFAULT_INFRA_PATHS = [
    "**/*.tf", "**/*.tfvars", "**/*.tf.json", "**/terragrunt.hcl", "**/.terraform.lock.hcl",
    "**/k8s/*.yaml", "**/k8s/*.yml", "**/kubernetes/*.yaml", "**/kubernetes/*.yml", "**/kustomization.y*ml",
    "**/helm/*.yaml", "**/helm/*.yml", "**/helm/*.tpl", "**/charts/*.yaml", "**/charts/*.yml", "**/charts/*.tpl",
    "**/ansible/*.yml", "**/ansible/*.yaml", "**/Dockerfile", "**/Dockerfile.*", "**/*.Dockerfile",
    "**/.dockerignore", "**/docker-compose*.y*ml", "**/compose.y*ml", "**/compose.*.y*ml",
    ".github/workflows/*", ".github/actions/*", ".gitlab-ci.yml", ".circleci/*", "Jenkinsfile",
    "azure-pipelines.yml", "bitbucket-pipelines.yml"]


def is_infra(cfg, path):
    own = cfg.get("infra_paths") if isinstance(cfg, dict) else None
    pats = own if isinstance(own, list) else DEFAULT_INFRA_PATHS
    return any(_glob_hit(path, str(p)) for p in pats) or risky_kind(cfg, path) == "config"


# Evals of an area that calls a model (scripts/tw-eval).
EVAL_KEYS = ("eval_command", "eval_paths", "eval_threshold", "eval_repeats", "eval_case_share", "eval_tolerance",
             "latency_p95_ms", "cost_per_case_usd", "eval_env")


def eval_settings(area):
    """The eval settings of one area, None without `eval_command`; ValueError names a bad key."""
    if not isinstance(area, dict) or not any(area.get(k) not in (None, "") for k in EVAL_KEYS):
        return None
    name = area.get("name")

    def bad(key, what):
        raise ValueError("areas[%s].%s %s" % (name, key, what))

    def num(key, default, lo, hi, whole=False):
        v = area.get(key)
        if v in (None, ""):
            return default
        try:
            x = float(v)
        except (TypeError, ValueError):
            x = None
        if isinstance(v, bool) or x is None or not lo <= x <= hi or (whole and x != int(x)):
            bad(key, "must be a %snumber from %s to %s" % ("whole " if whole else "", lo, hi))
        return int(x) if whole else x

    command = str(area.get("eval_command") or "").strip()
    if not command:
        bad("eval_command", "is required with the other eval keys")
    if command.startswith("scripts/tw-run"):
        bad("eval_command", "must be the bare command; tw-run is applied automatically")
    paths = area.get("eval_paths")
    if not (isinstance(paths, list) and paths and all(isinstance(p, str) and p.strip() for p in paths)):
        bad("eval_paths", "must list the prompts, tool schemas, model config, cases and the runner: "
                          "a change there makes the eval required")
    env = area.get("eval_env") or []
    if not (isinstance(env, list) and all(re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", str(e)) for e in env)):
        bad("eval_env", "must list names of environment variables, never their values")
    return {"command": command, "paths": [p.strip() for p in paths], "env": [str(e) for e in env],
            "threshold": num("eval_threshold", 0.9, 0, 1), "repeats": num("eval_repeats", 3, 1, 50, whole=True),
            "case_share": num("eval_case_share", 0.66, 0.01, 1), "tolerance": num("eval_tolerance", 0.02, 0, 1),
            "latency_p95_ms": num("latency_p95_ms", None, 0, 1e9), "cost_per_case_usd": num("cost_per_case_usd", None, 0, 1e6)}


def eval_path_hit(settings, path):
    """Is this file under the area's eval_paths? The results themselves never are."""
    if path.startswith("docs/evals/"):
        return False
    return any(_glob_hit(path, p) or path.startswith(p.rstrip("/") + "/") for p in settings["paths"])


# Dependency audit (scripts/tw-sec). `tools.sca` names the provider; `security.sca_command`
# (with `{dir}`, the directory holding the lockfiles) and `security.sca_format` (osv: the
# OSV-Scanner JSON; lines: `<id><TAB><severity><TAB><package>` per finding) run any other.
SCA_PROVIDERS = {
    "osv-scanner": {"command": "osv-scanner scan source --format json --recursive {dir}", "format": "osv"},
}
SEC_SEVERITIES = ("low", "medium", "high", "critical")   # not SEVERITIES: review findings stop at high
SCA_FORMATS = ("osv", "lines")


def sca_settings(cfg):
    """{"provider", "command", "format", "threshold"} or None when the audit is off."""
    tools = cfg.get("tools") if isinstance(cfg, dict) and isinstance(cfg.get("tools"), dict) else {}
    sec = cfg.get("security") if isinstance(cfg, dict) and isinstance(cfg.get("security"), dict) else {}
    name = str(tools.get("sca") or "none").strip()
    if name == "none":
        return None
    base = SCA_PROVIDERS.get(name, {})
    command = str(sec.get("sca_command") or base.get("command") or "").strip()
    if not command:
        return None
    fmt = str(sec.get("sca_format") or base.get("format") or "lines").strip()
    th = str(sec.get("threshold") or "high").strip().lower()
    return {"provider": name, "command": command, "format": fmt if fmt in SCA_FORMATS else "lines",
            "threshold": th if th in SEC_SEVERITIES else "high"}


# Static analysis of the changed code (scripts/tw-sec). `tools.sast` names the provider;
# `security.sast_command` (with `{dir}`, a directory holding copies of the changed files) and
# `security.sast_format` (semgrep: Semgrep's JSON; lines: `<rule><TAB><severity><TAB><path>:<line>`)
# run any other. The rule pack is the provider's command: a project pins its own with
# `security.sast_command` (a local rules file keeps the audit offline).
SAST_PROVIDERS = {
    "semgrep": {"command": "semgrep scan --json --quiet --metrics=off --disable-version-check "
                           "--config p/default {dir}", "format": "semgrep"},
}
SAST_FORMATS = ("semgrep", "lines")
SECURITY_KEYS = ("threshold", "sca_command", "sca_format", "sast_command", "sast_format")


def sast_settings(cfg):
    """{"provider", "command", "format", "threshold"} or None when static analysis is off."""
    tools = cfg.get("tools") if isinstance(cfg, dict) and isinstance(cfg.get("tools"), dict) else {}
    sec = cfg.get("security") if isinstance(cfg, dict) and isinstance(cfg.get("security"), dict) else {}
    name = str(tools.get("sast") or "none").strip()
    if name == "none":
        return None
    base = SAST_PROVIDERS.get(name, {})
    command = str(sec.get("sast_command") or base.get("command") or "").strip()
    if not command:
        return None
    fmt = str(sec.get("sast_format") or base.get("format") or "lines").strip()
    th = str(sec.get("threshold") or "high").strip().lower()
    return {"provider": name, "command": command, "format": fmt if fmt in SAST_FORMATS else "lines",
            "threshold": th if th in SEC_SEVERITIES else "high"}


def sec_exceptions(text, today):
    """The owner's accepted findings (.teamwright/sec-exceptions.yml): (valid, problems).
    An entry needs `id` (an advisory id or a rule id), `reason` and `expires` (YYYY-MM-DD);
    `path` (a glob of the file, SAST) and `package` (the package name, SCA) narrow it.
    An expired or incomplete entry is not applied: it is reported as a problem."""
    import datetime
    try:
        data = parse_yaml(text) if text and text.strip() else {}
    except ValueError as e:
        return [], ["sec-exceptions.yml cannot be read: %s" % e]
    items = data.get("exceptions") if isinstance(data, dict) else None
    if items is None:
        return [], ([] if not data else ["sec-exceptions.yml: expected `exceptions:`, a list"])
    if not isinstance(items, list):
        return [], ["sec-exceptions.yml: `exceptions` must be a list"]
    valid, problems = [], []
    for n, e in enumerate(items, 1):
        if not isinstance(e, dict):
            problems.append("exception %d is not a mapping" % n)
            continue
        unknown = [k for k in e if k not in ("id", "path", "package", "reason", "expires")]
        missing = [k for k in ("id", "reason", "expires") if not str(e.get(k) or "").strip()]
        label = str(e.get("id") or "#%d" % n)
        if unknown or missing:
            problems.append("exception %s not applied: %s" % (label, "; ".join(
                (["missing " + ", ".join(missing)] if missing else []) +
                (["unknown " + ", ".join(unknown)] if unknown else []))))
            continue
        try:
            exp = datetime.date.fromisoformat(str(e["expires"]).strip())
        except ValueError:
            problems.append("exception %s not applied: expires is not YYYY-MM-DD" % label)
            continue
        if exp < today:
            problems.append("exception %s expired on %s: not applied" % (label, exp.isoformat()))
            continue
        valid.append({k: str(v).strip() for k, v in e.items()})
    return valid, problems


# Model provider of the contour's stage sessions (`llm:` in the config; issue #78). The
# config only SELECTS a provider: its endpoint and its secret are written in the contour
# workflow (docs/usage.md), so no commit can route a repository secret to a host of its
# choosing. What reaches the job's environment from here: the alias -> model mapping, the
# request timeout and the provider's name, each value checked (it is written to $GITHUB_ENV).
LLM_BUILTIN = "claude"
LLM_ALIASES = ("opus", "sonnet", "haiku")      # the aliases Claude Code lets an env var remap
LLM_NAME_RE = re.compile(r"[a-z][a-z0-9_-]{0,31}")
LLM_MODEL_RE = re.compile(r"[A-Za-z0-9._:/-]{1,100}")


def _llm_block(cfg):
    v = cfg.get("llm") if isinstance(cfg, dict) else None
    return v if isinstance(v, dict) else {}


def llm_problems(cfg, models=None):
    """Errors of the `llm:` block; `models` = process.models (a stage on another provider
    needs an alias the provider maps, not a full Claude id)."""
    if not isinstance(cfg, dict) or "llm" not in cfg:
        return []
    llm = cfg.get("llm")
    if not isinstance(llm, dict):
        return ["llm must be a mapping (provider, stages, providers)"]
    errs = []
    for k in llm:
        if k not in ("provider", "stages", "providers"):
            errs.append("llm.%s: unknown key (known: provider, stages, providers)" % k)
    provs = llm.get("providers") if isinstance(llm.get("providers"), dict) else {}
    if "providers" in llm and not isinstance(llm.get("providers"), dict):
        errs.append("llm.providers must map provider names to {models, timeout_ms, prices}")
    for name, p in provs.items():
        if name == LLM_BUILTIN or not LLM_NAME_RE.fullmatch(str(name)):
            errs.append("llm.providers.%s: a name of lower-case letters, digits, - or _ (not %s)" % (name, LLM_BUILTIN))
            continue
        if not isinstance(p, dict):
            errs.append("llm.providers.%s must be a mapping" % name)
            continue
        for k in p:
            if k not in ("models", "timeout_ms", "prices"):
                errs.append("llm.providers.%s.%s: unknown key (models, timeout_ms, prices; the endpoint "
                            "and the key belong in the workflow)" % (name, k))
        m = p.get("models")
        if not isinstance(m, dict) or not m:
            errs.append("llm.providers.%s.models must map %s to model names" % (name, ", ".join(LLM_ALIASES)))
        else:
            for al, v in m.items():
                if al not in LLM_ALIASES:
                    errs.append("llm.providers.%s.models.%s: only %s can be remapped" % (name, al, ", ".join(LLM_ALIASES)))
                elif not LLM_MODEL_RE.fullmatch(str(v)):
                    errs.append("llm.providers.%s.models.%s: %r is not a model name (letters, digits, . _ : / -)"
                                % (name, al, str(v)[:40]))
        if "timeout_ms" in p and not _in_range(p["timeout_ms"], 1000, 86400000):
            errs.append("llm.providers.%s.timeout_ms must be a number of milliseconds (1000-86400000)" % name)
        pr = p.get("prices")
        if pr is not None and not (isinstance(pr, dict) and all(
                LLM_MODEL_RE.fullmatch(str(k)) and isinstance(v, dict) and v and all(
                    kk in ("input", "output", "cache_read", "cache_write") and isinstance(vv, (int, float))
                    for kk, vv in v.items()) for k, v in pr.items())):
            errs.append("llm.providers.%s.prices must map model names to {input, output, cache_read, "
                        "cache_write} in USD per million tokens" % name)
    known = {LLM_BUILTIN} | set(provs)
    sel = [("llm.provider", llm.get("provider"), None)] if "provider" in llm else []
    stages = llm.get("stages")
    if stages is not None and not isinstance(stages, dict):
        errs.append("llm.stages must map stages to providers")
        stages = {}
    for st, v in (stages or {}).items():
        if st not in STAGES:
            errs.append("llm.stages.%s: unknown stage (%s)" % (st, ", ".join(STAGES)))
        else:
            sel.append(("llm.stages.%s" % st, v, st))
    for where, v, _ in sel:
        if str(v) not in known:
            errs.append("%s: %r is not a provider (%s)" % (where, v, " | ".join(sorted(known))))
    models = models or {}
    for st in STAGES:
        prov = llm_provider_of(cfg, st)
        if prov == LLM_BUILTIN or prov not in provs:
            continue
        mv = str(models.get(st) or "").strip()
        if mv and mv not in LLM_ALIASES:
            errs.append("process.models.%s is %r, but the stage runs on llm provider %s: only an alias "
                        "it remaps (%s) reaches another endpoint correctly" % (st, mv, prov, ", ".join(LLM_ALIASES)))
        elif mv and mv not in (provs[prov].get("models") or {}):
            errs.append("process.models.%s is %s, which llm.providers.%s.models does not map" % (st, mv, prov))
    return errs


def llm_provider_of(cfg, stage=None):
    """The provider of a stage's session (claude when nothing is set)."""
    llm = _llm_block(cfg)
    stages = llm.get("stages") if isinstance(llm.get("stages"), dict) else {}
    v = stages.get(stage) if stage else None
    return str(v or llm.get("provider") or LLM_BUILTIN).strip()


def llm_env(cfg, stage=None):
    """{"provider", "env"} for a stage's job: the env holds only checked values; {} for claude.
    A config the installer would refuse yields provider None (the job must not start)."""
    prov = llm_provider_of(cfg, stage)
    if prov == LLM_BUILTIN:
        return {"provider": LLM_BUILTIN, "env": {}}
    if llm_problems(cfg):
        return {"provider": None, "env": {}, "error": "the llm block is invalid: tw-install.py plan names the problem"}
    p = (_llm_block(cfg).get("providers") or {}).get(prov) or {}
    env = {"TEAMWRIGHT_MODEL_PROVIDER": prov}
    for al, v in (p.get("models") or {}).items():
        env["ANTHROPIC_DEFAULT_%s_MODEL" % al.upper()] = str(v)
    if "timeout_ms" in p:
        env["API_TIMEOUT_MS"] = str(int(p["timeout_ms"]))
    return {"provider": prov, "env": env}


def llm_selected(cfg):
    """Every provider other than claude that the config selects (default and per stage)."""
    out = {llm_provider_of(cfg)} | {llm_provider_of(cfg, st) for st in STAGES}
    return sorted(x for x in out if x and x != LLM_BUILTIN)


def acceptance_rule(proc):
    """The sentence the installer renders into task-validator.md (**Acceptance rounds: no limit** (`process.verify.acceptance_rounds: 0`).)."""
    n = proc["verify"]["acceptance_rounds"]
    if not n:
        return "**Acceptance rounds: no limit** (`process.verify.acceptance_rounds: 0`)."
    return ("**Acceptance rounds: %d** (`process.verify.acceptance_rounds`, set by the owner). A "
            "`FAIL` needs a behaviour defect, written as `defect: behaviour \u2014 <the observation>`: "
            "the code does the wrong thing, or an Acceptance failure branch is not met. A survivor "
            "that only shows a test gap goes to `docs/tasks/<ID>.follow-ups/` (Medium when it covers "
            "an Acceptance line) and does not fail the round. After %d `FAIL` round(s) the verify "
            "gate accepts only `PASS` or `NEEDS_OWNER`." % (n, n))


PROFILE_ROLES = ("analyze", "tests", "review", "develop")
POST_RELEASE = "[post-release]"


def profile_rule(proc, role):
    """The sentence the installer renders into a role file for the process profile
    (**Process profile: standard** (`process.profile`)., _TESTS, _REVIEW, _DEVELOP). Standard: one line, no change."""
    prof = proc.get("profile") or "standard"
    if prof != "fast":
        return "**Process profile: %s** (`process.profile`)." % prof
    return "**Process profile: fast** (`process.profile`, set by the owner). " + {
        "analyze": ("The analysis holds four things: the goal, the change (files and functions), the tests "
                    "(one per guarantee, the failure branch first) and the risks. Do not restate the "
                    "requirements or the task: link them. Over 60 lines the orchestrator sends it back with "
                    "`cut`; a task that needs more is two tasks - say so instead."),
        "tests": ("Tests cover the task's behaviour and its boundaries, one per guarantee; no exhaustive "
                  "sweeps over inputs the Acceptance does not name. The bite check stays (`scripts/tw-mutants`): "
                  "it is what catches a toothless test, and a test that does not bite is still a finding."),
        "review": ("The record details only blocking findings (at or above the threshold, Critical, or an "
                   "always-blocking category). A finding below the threshold gets one row and goes to the "
                   "follow-ups marked `" + POST_RELEASE + "`: it waits for after the first release."),
        "develop": ("Implement only what the analysis lists. Anything more - a refactor, an extra case, a "
                    "nicer message - is a line in `docs/tasks/<ID>.follow-ups/dev.md` marked `" + POST_RELEASE +
                    "` (`- [ ] <ID> dev#<n> Low <category>: <what> (<where>) " + POST_RELEASE + "`), not a commit."),
    }[role]


def mutant_catalog_rule(proc):
    """The sentence rendered into task-validator.md and test-writer.md (**Catalog size: no limit** (`process.verify.mutant_catalog_max: 0`).)."""
    n = proc["verify"]["mutant_catalog_max"]
    if not n:
        return "**Catalog size: no limit** (`process.verify.mutant_catalog_max: 0`)."
    return ("**Catalog size: at most %d mutants** (`process.verify.mutant_catalog_max`): the "
            "Acceptance lines and failure branches first; `scripts/tw-mutants` warns above it." % n)


def read_process(path):
    """Effective process settings of a config file; missing or unreadable -> defaults."""
    try:
        with open(path, encoding="utf-8") as fh:
            return process_of(parse_yaml(fh.read()))
    except (OSError, ValueError, UnicodeDecodeError):
        return process_of({})


def severity_blocks(severity, category, blocking):
    """Does a review finding return the task under threshold `blocking`?"""
    sev = str(severity or "").strip().lower()
    cat = str(category or "").strip().lower()
    if sev == "critical" or cat in ALWAYS_BLOCKING:
        return True
    rank = {"low": 0, "medium": 1, "high": 2}
    return sev in rank and rank[sev] >= rank.get(blocking, 0)


CONTEXT_TOOL_RE = re.compile(r"^(used|builtin\s*(\u2014|-)\s*\S.*)$")


def context_tool_problem(path, value):
    """A review or acceptance record says which code search it had, where the project names a
    context provider: a review without it can miss callers, and must not look like one with
    it. `used`, or `builtin - <why>`. Returns what is wrong, or None."""
    try:
        with open(path, encoding="utf-8") as fh:
            tools = parse_yaml(fh.read()).get("tools") or {}
    except (OSError, ValueError, AttributeError):
        return None
    provider = str(tools.get("context") or "builtin").strip() if isinstance(tools, dict) else "builtin"
    if provider in ("builtin", "none", ""):
        return None
    if not CONTEXT_TOOL_RE.match(str(value or "").strip()):
        return "`context_tool: used` or `context_tool: builtin \u2014 <why>` (tools.context is %s, got %r)" % (provider, value)
    return None
