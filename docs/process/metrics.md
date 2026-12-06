# Metrics

What the process is actually doing, computed from records the agents cannot rewrite
after the fact: commits, task-transition commits, task and review records committed in git, and
the hook journals. Tool: `scripts/metrics/teamwright-metrics` (Python 3, stdlib only); the weekly
snapshot with transcripts, tests and process events is `scripts/metrics/tw-metrics` (§5).

```bash
python3 scripts/metrics/teamwright-metrics                          # Markdown, whole history
python3 scripts/metrics/teamwright-metrics --json -o metrics.json   # same data as JSON
python3 scripts/metrics/teamwright-metrics --since 2026-01-01 --until 2026-06-30
python3 scripts/metrics/teamwright-metrics --split-date 2026-04-01  # before / after + delta
python3 scripts/metrics/teamwright-metrics --repo ../other-repo     # any git repository
python3 scripts/metrics/teamwright-metrics --debug                  # + unparsed ledger subjects
```

`--help` lists every option. Options can also live in `.teamwright/metrics.json`
(keys = long option names with underscores; see `scripts/metrics/metrics.example.json`).
Unknown keys are an error, so a typo does not silently fall back to a default.

## Why git and journals, not self-report

An agent's report is written by the party being measured, at the moment it is most
confident. In the process this template comes from, the review stage was "done" in the
reports and absent in the journal for most sessions; a tool was cut off by permissions
for weeks while reports said nothing; "replaced the allowlist with an invariant" came
with a diff adding another allowlist. None of these were lies — they were sincere and
wrong. So the rule (`PRINCIPLES.md`) is: numbers come from commits, committed records
and hook journals. The tool never reads an agent's summary, a task's hand-kept counter
or a status field as proof that something happened.

## Honest output

- Every number is printed with its **n** and its **source**. A share is `42.0% (21/50)`.
- A missing source prints **`no data`** (JSON: `null`), never `0`. A real zero —
  the source exists and nothing matched — prints `0`.
- A zero in a metric that should not be zero is first a question about the extractor
  (wrong regex, agents committing without the trailer, journal not wired), then about
  the team (`principles.md`: suspect the path before the agent).

## 1. Git history (works on any repository)

| Metric | Meaning |
|---|---|
| Commits, per month, per active month | `git log <rev> --no-merges` (`--merges` to include merges). Dates are author dates in UTC |
| Ledger commits | Commits whose subject matches `--ledger-regex` (default `^\w+\((?:tasks?\|sprint)\w*\)!?:` — `chore(task):`, `docs(sprint3):`). They record status changes, not work, so **every share below is over the other ("work") commits** |
| Agent co-authored share | Work commits with a `Co-Authored-By:` trailer matching an agent pattern (`--agent label=regex`, repeatable; defaults cover common coding agents). Co-author names are normalized so model variants (`Claude Opus 4.1`, `claude-3-5-sonnet-20241022`) group into one family and a version-free model name; `--model-alias regex=name` overrides. Printed as `unreliable` for a period that overlaps a trailer-coverage break (below) |
| Agent co-authored (weeks with trailer coverage) | Shown only when a break was found: the same share with the break weeks left out |
| Fix share | Subject matches `--fix-regex` (default: conventional `fix:` / `bugfix` / `hotfix`, or the words fix/fixes/fixed — the same default as patch-guard). Reverts and ledger commits are never fixes |
| Revert share | Subject starts with `Revert` or the body says `This reverts commit` |
| Recurrence rate | Of the fix commits that touch at least one counted file: the share that touch an **area** which already received a fix commit in the previous `--recurrence-days` (30). The look-back reaches before `--since` |
| Recurring areas | Areas with at least `--min-fixes` (3) fix commits inside any `--window` (30) day window, with that window's dates |
| Tasks fixed again | Of the task ids named in fix-commit subjects (`--task-id-regex`): the share whose fix commits fall on days at least `--refix-days` (2) apart. The task-level "patched again" signal: it does not depend on files or area size. `--refix-ids single` counts only fix commits naming exactly one id |
| Hotspots | Top areas by churn (lines added + deleted, all commits in range) × fix commits |

Area = the file (`--area file`, default) or its directory (`--area dir`, optionally cut
to `--area-depth N` components; a root-level file is its own area). Directory areas
were the old default and proved useless on a real history: in a monorepo with a few
large services almost every fix lands in a directory fixed the month before, and the
rate sat at ~95% before and after a process change. The patch guard keeps the directory
as its default area (`PG_AREA=dir`): it asks a narrower question at commit time — "was
this neighbourhood patched recently?" — where a fix in a sibling file counts and a false
warning is cheap ([gates.md](gates.md#patch-guard)).

Paths matching `--exclude-regex` count for nothing — neither areas, churn nor
recurrence. Default: `docs/`, every Markdown / reStructuredText / AsciiDoc file
(planning files such as `SPRINT_*.md` and `TODO.md` otherwise top the recurring-areas
list, because every ledger update touches them) and lockfiles. A one-line change
(+1 −1) to a manifest matching `--version-bump-regex` (default `package.json`,
`pyproject.toml`, `Cargo.toml`, `*.csproj`, `Chart.yaml`, `VERSION`, …) is a version
bump riding along with the fix and is not an area either; any larger manifest change
still counts. Pass `''` to either option to switch it off.

### Trailer-coverage breaks

Agents sign commits only while the harness is configured to add the trailer. When
that setting is switched off (or a squash policy drops trailers), the agent share falls
to near zero while the same agents keep committing. The tool looks for that shape per
ISO week: a week with at least `--trailer-min-commits` (10) work commits is *low* when
its agent share is below `--trailer-break-ratio` (0.5) × the median of the previous four
non-low weeks (and that baseline is at least 30%). Two consecutive low weeks — or low
weeks up to the end of history — form a break, which ends at the first week that
recovers. A single low week (a holiday, a week of hand-fixed CI) is not a break.

The report prints a warning with the break's dates and shares, marks the months in the
per-month table, prints the agent share of any overlapping period as
`unreliable (raw …)` (JSON: `value: null`, `unreliable: true`, `raw_value`) and adds the
share over the covered weeks. It cannot tell a settings change from agents really
leaving; the warning says which question to ask.

The recurrence rate is the git-side view of the failure this process exists for: the
same seam patched again and again. It needs no teamwright conventions, so it can be
measured on a repository's history **before** the process was adopted.

## 2. Task lifecycle (task-transition commits)

Parsed from lines like `chore(task): T-042 NEEDS_REVIEW→CODE_COMPLETE`, anywhere in the
subject or body. The default parser is tolerant of hand-written ledgers:

```
(?<![\w-])(?P<ids><ID>(?:[ \t]*(?:[,&+/]|\band\b)?[ \t]*<ID>)*)[ \t]*:?[ \t]*
(?:(?P<from>[A-Za-z][A-Za-z_]*)[ \t]*)?(?:→|->|=>)[ \t]*(?P<to>[A-Za-z][A-Za-z_]*)\b
```

- one or more ids (`T-1, T-2`, `T-1+T-2`, `T-1/T-2`), several transitions per line
  (`T-1 A→B · T-2 C→D`), words before the id (`REVIEW T-7 NEEDS_REVIEW → DONE`);
- `from` is optional (`T-9 → NEEDS_REVIEW`); a missing `from` is **inferred** from the
  task's previous status, so `T-9 → IN_PROGRESS` after `→ NEEDS_REVIEW` is rework;
- statuses: upper-case words of three or more letters, or any spelling that maps (via
  `--status-aliases`) to a known status — so `T-3 wip -> done` parses with an alias,
  while `T-1 foo -> bar` and `T-4 P2→P1` (a priority) do not;
- **clause fallback**, ledger commits only: when the regex finds nothing, an arrow with
  a status is attributed to the ids written before it in the same clause (clauses end
  at `;`, `·`, `|` and line ends): `T-5 analysis + root found → NEEDS_REVIEW`.

**Parse coverage** is printed under the section: the share of ledger commits with at
least one parsed transition, the number of transitions, and the ledger commits that
contain an arrow and a task id but yielded nothing. Many ledger commits legitimately
carry no transition (a review draft, grooming), so coverage is a prompt to look, not
a target. `--debug` adds a sample of the unparsed ledger subjects (arrow-bearing ones
first, `--debug-sample`, 20) to the report — read it before trusting the task numbers
of a foreign history, and widen `--task-id-regex` first (sub-task ids such as `S4-85.4`
are a common miss).

For another project's historical convention:

- `--transition-regex` with named groups `ids` (or `id`), `to` and optionally `from`;
  `<ID>` inside it expands to `--task-id-regex`.
- `--status-aliases FILE` maps that project's words onto these statuses: JSON
  `{"wip": "IN_PROGRESS"}` or lines `wip=IN_PROGRESS`. Statuses are upper-cased and
  spaces/hyphens become `_` before mapping.

| Metric | Meaning |
|---|---|
| Tasks created / done per month | Created = the earlier of the commit adding `docs/tasks/<ID>.md` and the first transition. Done = the last transition, if it is `→ DONE` (a task reopened after `DONE` is not done) |
| Cycle time (median, p75) | First entry into `ANALYSIS`/`IN_PROGRESS` → last `DONE`, in days |
| Lead time (median, p75) | First seen → last `DONE` |
| Rework rate | Of the tasks that reached review (entered `NEEDS_REVIEW`; in a history without that status, any status from review onwards): the share sent back from `NEEDS_REVIEW` / `CODE_COMPLETE` / `DEPLOYED` / `VERIFIED` / `VERIFY_FAIL` to `IN_PROGRESS` / `ANALYSIS` at least once |
| Review rounds per task | Number of committed `docs/tasks/<ID>.reviews/<n>.md` files, over the tasks that reached review. Without committed review records: entries into `NEEDS_REVIEW` (or exits, if more were recorded; the source column says which) |
| Approved without a review record | Tasks with a `→ CODE_COMPLETE` transition but no committed review record — declared approval without the artifact |
| Escalations | `NEEDS_REVIEW → BLOCKED` transitions; plus `ESCALATE` verdicts in review records |
| Recurrence rejects | `NEEDS_REVIEW → DEFERRED` (a `REJECT_RECURRENCE` verdict parks the task under an rca task) |
| Verify failures | `→ VERIFY_FAIL` transitions |
| Tasks per sprint | From the `sprint:` field of the committed task records; otherwise `--sprint-from-id REGEX` over the task id (group 1 = label: `'^S(\d+)-'` puts `S4-12` in sprint 4); otherwise `--sprint-regex` (group 1 = label) over transition commits. Counts tasks seen in transitions — a task planned in a sprint file but never moved is not counted |

A task belongs to the period of its last `DONE` (or last transition). `--task-period
start` groups tasks by the period they started in (first `ANALYSIS`/`IN_PROGRESS`, else
first seen) — the cohort view, which keeps the review rounds of tasks started before a
process change from leaking into the "after" column.

Task and review records are read **as committed at `--rev`**, not from the working tree:
the numbers are reproducible and uncommitted edits do not count.

## 3. Hook journals

Default `.teamwright/logs/*.jsonl` as written by `scripts/hooks/journal.sh`; `--logs`
(repeatable, file or directory) reads other paths. The reader accepts JSON Lines,
concatenated or pretty-printed JSON objects and JSON arrays, and common key spellings
(`session_id`/`sessionId`, `ts`/`timestamp`, `tool`/`tool_name`, ISO or epoch times).
Fragments that do not parse are skipped and counted in the report.

| Metric | Meaning |
|---|---|
| Sessions | Distinct `session_id`. A session belongs to the period of its first timestamp |
| Session outcomes | `Stop` records by `outcome`; `none` = the turn ended without the outcome line, `waiting` = it ended while a background agent was still running (`sessions.md` §2). Sessions are counted by each session's **last** `Stop`: `sessions_without_outcome` — `none`; `sessions_ended_waiting` — still `waiting` (a clean wait the session never resumed from, not a crash). Subagent outcomes are listed separately; runtime helper stops (no agent type, no tool calls) are left out and counted on their own |
| Gate warnings / denials | `gates.jsonl` records by `decision`, and per gate in the breakdown: how often the gates fired in `gate-first`, the evidence for switching to `enforce` |
| Tool calls per session | `pre` events per session (median, p75, max) and per tool. Journals without `pre`/`post` events: every record with a tool counts |
| Sessions with reviewer evidence | Sessions containing a spawn of the reviewer agent (`--reviewer-agent-regex`, default `^code-reviewer$`) or records from an agent of that type |
| Declared vs actual review (sessions) | Of the sessions whose records claim a review (a `--review-claim-field`, defaults `review_claimed`, `reviewed`, …, that is `true`/`1` or a string matching `--review-claim-regex`, default `^(true\|yes\|y\|1)$\|\breviewer\b` — so `inline-self-review` is not a claim of a reviewer): the share with reviewer evidence. teamwright's own journal has no claim field — `no data` there is expected |
| Declared review with any subagent (upper bound) | Of the same sessions: the share with any subagent spawn. For journals that did not record the subagent type, this is the only honest bound |
| Declared vs actual review (tasks) | Of the `→ CODE_COMPLETE` transitions that fall inside the journal's time span: the share with a journaled reviewer spawn naming the task id. Approvals outside the span are not counted, so a journal started last week does not make older approvals look unreviewed |
| Permission denials per tool | `PermissionDenied` records (auto-mode denials) |
| `pre` without `post` per tool | Heuristic: deny-rule refusals leave a `pre` with no `post`; so do interrupted calls |
| Per stage (`journal.stages`) | Sessions grouped by the `stage` of their last `Stop` that names one (`Stage:` line; `-` = none declared, `flow` = several stages in one session), over the whole range (not split by `--split-date`): sessions, duration (first journal record of the session to its last `Stop`, median and total minutes), tool calls of every agent in the session, outcomes of the last `Stop`, tasks taken (`batch`), and tokens — the session's own transcript (its last `Stop`, cumulative) plus each subagent's (its last `SubagentStop`), by type (`input`, `output`, `cache_read`, `cache_write`) and per model, per session and per task. Cost only with `--prices <json>` (`{"<model regex>": {"input": $, "output": $, "cache_read": $, "cache_write": $}}`, dollars per million tokens; models without a price are named and left out). A session that sent no tokens is counted in `sessions_with_tokens` = no, never as 0 tokens |

Journals of other harnesses need two adjustments, both automatic:

- **Claims without a session key.** When outcome/claim records share no session id with
  any tool call and carry at most one distinct session value (a fixed label, or none),
  each is attached to the tool session that ended nearest to it, within
  `--claim-window` (10) minutes (`--claim-join auto|session|time`). The report names the
  join used. Unattached records are not a session.
- **Subagent type recorded late.** If `Agent`/`Task` calls without a type precede the
  first typed one, sessions that started before it are left out of reviewer evidence
  (the report prints the date): "no reviewer" there would be a false zero. The upper
  bound above still covers them. A journal whose spawns never name a task makes the
  task-level approval match `no data`, not 0.

## 4. Acceptance, cost and escapes

Three outcome numbers, split by `--split-date` and grouped into periods like the task metrics. Each prints with its n, and what is left out of a denominator is printed beside it.

| Metric | Meaning |
|---|---|
| First-pass acceptance | Of the tasks with a terminal review decision (reached review, then approved onward, or rejected as a recurrence): the share accepted in one round with nothing back: no transition from `NEEDS_REVIEW` / `CODE_COMPLETE` / `DEPLOYED` / `VERIFY` / `VERIFIED` / `VERIFY_FAIL` to `IN_PROGRESS` / `ANALYSIS`, no `VERIFY_FAIL`, no escalation, and, when review records exist, exactly one that is not a send-back. Also by `type` of the task |
| First pass without a review record | Counted as first pass on transitions alone: the task has no committed record |
| Tasks without a review decision | Outside the denominator: in flight, blocked or abandoned. Read it with the share: abandoned tasks do not make the rest better |
| Tasks with review skipped | Outside the denominator: accepted with `review: skipped:trivial` or without a review stage |
| Tokens per accepted task (median, p75) | Tokens of the sessions naming the task, over `DONE` tasks with any |
| Cost per accepted task (median, p75) | The same at the list prices in `--prices`. Not what a subscription costs. `no data` without `--prices` |
| Share of cost on tasks not `DONE` | Their cost over the cost of all tasks in the period. Tasks in flight count too, so this is an upper bound on waste |
| Accepted tasks without tokens | `DONE` tasks no session names, left out of the n: journals are local, so this is often most of them |
| Escaped defect rate | Of the `DONE` tasks at least `--escape-window-days` (30) old: the share with a task naming them in `escaped_from:` that appeared after their `DONE` and within the window |
| `DONE` tasks inside the window | Too recent to have had the chance, outside the denominator |

**There is no single industry definition of first-pass acceptance**; this one is the kit's. Do not compare it with a figure from elsewhere, and a merge rate is a different number: a merged change may have been reworked first.

**Attribution.** A session's tokens go to the tasks it names: its `Batch:` line, else `current_task` in its `Stop` records, split equally (the journal has no finer link). Cost and tokens are taken over the whole journal, so `--since` does not cut off a task's earlier sessions. The report prints how many sessions could be attributed, how many were split, what no task owns, and the models without a price (their cost is left out, so such a task reads low). Sessions that name no known task leave cost `no data` with the reason.

**`escaped_from: <ID>`** is an optional field of a bug's task record, naming the task the defect came from. A person or an agent fills it in and no gate reads it or requires it. It is a committed record but also a judgement, so it undercounts: it is a lower bound on escapes, not their number. A field no record uses prints `no data`, never 0. The window is fixed so that old tasks do not get more time: a link before the origin's `DONE`, after the window, to an unknown task or to one not `DONE` does not count, and the report names how many there were. Time is observed up to the last commit, so the number is reproducible and a quiet repository is not credited with days nobody looked. The bug's date is when its record first appears in git, a stand-in for when the defect was found.

## 5. Weekly snapshot: `tw-metrics`

`scripts/metrics/tw-metrics` (behind `/teamwright:metrics`) puts the numbers above on one
weekly axis and adds what the git history and the journal alone do not have: test functions per
week, tokens, cost and active time from Claude Code transcripts, and before/after windows around
process events. It reads the same `.teamwright/metrics.json` and shares the definitions of
`teamwright-metrics` (ledger, fix and revert regexes, agent trailers, the transition parser, the
trailer-coverage break detector), so the two never disagree on what a fix or a transition is.

```bash
python3 scripts/metrics/tw-metrics                                # Markdown, whole history
python3 scripts/metrics/tw-metrics --format json                  # every week, every task
python3 scripts/metrics/tw-metrics --since 2026-01-05 --until 2026-03-29
python3 scripts/metrics/tw-metrics --event gates-on=2026-02-02 --window-days 21
python3 scripts/metrics/tw-metrics --write                        # + docs/metrics/metrics-<date>.md
python3 scripts/metrics/tw-metrics --ci                           # + workflow runs through gh
```

Read-only and offline: the only file it writes is the `--write` snapshot, inside the repository.
`--ci` asks an already authenticated `gh` (`TW_GH` names another binary) for the runs of the
current branch; without `gh` or its login the CI columns are left out with a warning.

| Group | Metric | Definition |
|---|---|---|
| Flow | throughput | work commits per week (ledger commits left out), tasks `DONE` per week |
| | cycle time | first `ANALYSIS`/`IN_PROGRESS` → last `DONE`, hours: median, p75, n; also start → first `CODE_COMPLETE` |
| | time in status | hours between a task's consecutive transitions, per status (median, p75, n over done tasks) |
| | release lead time | work commit → the first release tag that contains it (`release_tag_regex`); the first tag, which carries the prehistory, is left out |
| Quality | review rounds | entries into `NEEDS_REVIEW` per task that reached review |
| | rework rate | share of reviewed tasks sent back to `IN_PROGRESS`/`ANALYSIS` |
| | fix share, reverts | as in §1, over work commits |
| | CI (`--ci`) | share of completed runs that failed, run duration |
| Tests | test functions | `git grep -c` of per-language patterns on the last first-parent commit before each week's end; patterns are configurable |
| Agents | agent share | work commits with an agent trailer or an agent author; `unreliable` inside a trailer-coverage break |
| | roles | spawns per `subagent_type`; share of checking roles (review, validate, verify, audit) |
| Cost | tokens, ≈ $ | transcript usage, once per message id, × the price table; per task through the session's git branch (`task/T-7`, `tw/T-7`) |
| | active time | gaps between transcript events of at most `active_gap_minutes` (15) |
| | interventions | interrupts by a person, escalations (journal), tool errors per 100 calls |
| Process | events | `--event NAME=DATE`, plus the first commit adding `CLAUDE.md`/`AGENTS.md`, `.claude/`, `scripts/hooks/`, `.teamwright/` and each kit version recorded in `.teamwright/installed.json`; windows of `--window-days` (28) on each side |

**Authors** are classes: `agent` (author matches `agent_author_regex`), `bot`
(`bot_regex`, e.g. `[bot]` accounts), else `human`. Names and e-mails are never printed.

**Transcripts** are found under the Claude Code config directory (`$CLAUDE_CONFIG_DIR`, else
`~/.claude`) in `projects/<path of the checkout with every non-alphanumeric character as ->`,
and in directories that start with it (worktrees) when a transcript's `cwd` is inside the
checkout or one of its worktrees, so a sibling project whose name starts the same is not read.
`--transcripts` names other files or directories; `--no-transcripts` skips them. Without
transcripts, tokens come from the hook journal (`Stop`/`SubagentStop`, cumulative per session),
active time is `no data`. Transcripts are local and Claude Code removes old ones
(`cleanupPeriodDays`), so weeks before the oldest one have no token data; the report says from
which date.

**Cost is notional.** It is tokens at list API prices from a dated table (built in, or
`prices` in the config: `{"as_of": "YYYY-MM-DD", "models": {"<regex>": {"input", "output",
"cache_read", "cache_write"}}}`, dollars per million tokens, first match wins). On a
subscription the figure is what the same tokens would cost through the API, not a bill.
Models without a price are named and left out. A table older than 180 days is warned about.

**Options** live in `.teamwright/tw-metrics.json` (format:
`scripts/metrics/tw-metrics.example.json`; unknown keys are an error): `window_days`,
`active_gap_minutes`, `min_weeks`, `min_tasks`, `tests` (`[{name, regex, paths}]`, POSIX
extended regex and git glob pathspecs; replaces the defaults for Python, JS/TS, Go, Dart, PHP,
JVM, Rust, .NET, Ruby and Swift), `prices`, `events` (`{name: [paths]}`),
`agent_author_regex`, `bot_regex`, `release_tag_regex`, `transcripts`.

**Privacy.** Task ids are hashed (SHA-256 of the repository's root commit and the id, 12 hex
digits): stable between snapshots of one repository, not readable without it. `--raw-ids`
prints them as they are, for local use. No commit subject, prompt text, author identity or path
outside the repository is printed. Model names and dates are.

**Output.** JSON: `{schema_version, generated_at, period, params, sources: {git, hooks,
transcripts, ci}, summary, weekly: [{week, iso_week, work_commits, ledger_commits, authors,
fix_share, reverts, agent_share, tasks_done, cycle_h: {median, p75, n},
start_to_code_complete_h, review_rounds, rework_rate, tests, tokens, cost_usd_est, active_h,
interrupts, escalations, tool_errors_per_100, roles, ci_failed_share?}], tasks: [{id,
id_hashed, status, done, cycle_h, to_code_complete_h, rounds, returned, status_h, tokens,
cost_usd_est, active_h}], events: [{name, date, source, before, after}], warnings: [{code,
message}]}`. Markdown: the summary, the last `--max-weeks` (12) weeks, the events and a
**Limitations** section built from the warnings: short history, few tasks, no task transitions,
a trailer-coverage break, the trailer switched off in Claude Code settings
(`includeCoAuthoredBy: false` or an empty `attribution.commit`), weeks with agent sessions but
no agent-signed commit, missing transcripts or journal, transcript retention, notional and
unpriced cost, no test pattern matched, a skipped CI.

**A baseline first.** Without a "before", later numbers cannot be read. The git history gives
the retrospective weeks for a project that adopts the kit late; tokens cannot be recovered
once transcripts are gone. teamwright has no scheduler: take a snapshot with `--write` when the
process is adopted and then weekly — by hand, or from a job the project owns
([usage](../usage.md#metrics)).

**Before/after windows are correlation, not causation.** The project's phase, the models and the
team change in the same weeks; the report says so next to every event table. A window that
reaches past the history is marked `partial`.

**Next** (not in this version): recurrences across tasks (a fix to a file fixed in the last 14
days for another task); defects after a release (a fix to a file changed in the last 30 days that
already shipped in a tag); review findings by severity from review records; declared vs
journaled review in the weekly view (it is in `teamwright-metrics`, §3); time of gates and test
runs from the journal; tasks from all refs (`--all`), not only `--rev`; CI through `glab`;
a scheduled snapshot written by the kit itself.

## Before / after: `--split-date`

`--split-date YYYY-MM-DD` computes every summary metric twice — before that day and from
that day on — and prints the delta (percentage points for shares). Typical uses: the
day the process (or one gate) was adopted, a model change, a team change.

- Git metrics use commit dates; task metrics put a task in the period of its last
  `DONE` (or its last transition, if not done); events (escalations, verify failures)
  use their own dates; journal metrics use the session's first timestamp.
- Compare shares and medians, not raw counts: periods differ in length (commits per
  active month is given for that reason).
- Check n on both sides. A delta over five tasks is an anecdote.
- Recurrence needs history: the look-back crosses the split, so the first weeks after
  the split still "see" fixes from before it — which is the honest reading.

## Known biases

- **Trailer coverage.** Agent share counts only commits that carry the trailer. A
  harness setting that stops adding it, or squashing, makes the share collapse with no
  change in who writes the code. The break detector catches a sustained drop against the
  history's own baseline; a gradual drift, a break in the first weeks of history (no
  baseline yet) or a partial week around the switch is not caught, and a real exodus of
  agents looks the same as a setting change. Human co-authors whose names match a
  pattern would overcount; the defaults avoid plain first names (a human "Claude" does
  not match without a model word or the vendor's e-mail).
- **Fix detection by wording.** A fix is a commit that says so. Commits that fix without
  saying so are missed; a "fixes #12" in a feature subject is counted; a team that
  starts writing `fix:` for every review round (a defect-and-root-cause sprint) doubles
  the fix share with no change in quality. The default also matches the bare word "fix"
  anywhere in the subject, which reads a few points higher than the conventional type
  alone (`--fix-regex '^fix(\(|:|!)'`). Tasks fixed again is less sensitive to wording
  volume but still needs the task id in the fix subject.
- **Squash and rebase** rewrite dates and merge several fixes into one commit; the
  recurrence rate then drops for reasons unrelated to quality.
- **Area granularity** changes the recurrence rate: `dir` groups unrelated files in big
  directories (the rate saturates near 100% in a monorepo), `file` misses fixes that
  move between files of one module, and one very large file that most fixes touch keeps
  even the file-level rate high — then read the hotspots and tasks fixed again, not the
  rate. Files touched only by tooling (version bumps, generated files, snapshots) inflate
  recurrence unless excluded (`--exclude-regex`, `--version-bump-regex`). Report the
  setting with the number (the report prints it).
- **Tolerant parsing reads prose.** The default transition parser accepts any shouted
  word after an arrow, so a ledger line like `T-1 → ROOT_ESCALATION` becomes a status,
  and the clause fallback can attribute an arrow to the wrong id in a long subject.
  On a real history this was about 1% of transitions. Pass a strict
  `--transition-regex` when the ledger is machine-written.
- **Transition commits** count as commits; in teamwright repositories they inflate
  commit counts and dilute the agent and fix shares. Compare like with like.
- **Journals are local** (`.teamwright/logs/` is gitignored): a machine that did not
  collect them is absent, not zero. Merge journals from several machines with `--logs`.
- **Goodhart.** No metric here is a target. Rework rate falls fastest by not sending
  work back; recurrence rate falls by not calling fixes fixes. First-pass acceptance
  rises the same way, and by splitting tasks small or calling more of them trivial; escaped
  defects fall by not filling in the field. Read the numbers together and against the diffs.
- **The review threshold moves first pass.** Raising `process.review.blocking` turns
  send-backs into follow-ups with no change in the code. The report prints the threshold at
  `--rev`, not its history; a split across a change compares two different rules.
- **Task mix.** Chores and documents pass more often than features. Read the split by
  type before the total.
- **Observation window.** A task younger than the window is left out, so the latest weeks
  are always missing, and a defect found after the window is not counted. Small windows and
  fresh histories read low.
- **Small n.** A share over a handful of tasks is an anecdote, a median of cost over three
  tasks more so. This applies especially to one person's project, which also says nothing about a
  team.
- **Probe records in this project's journal** (local project addition, not part of the
  teamwright text): the main checkout's `.teamwright/logs/tools.jsonl` holds 3 lines of
  session `t162-probe` (agent `t162probe`), written when T-162 fed hook payloads to the
  hooks by hand. They are not runtime records: leave that session out when reading
  session counts and tool calls per session (T-162 review 1 #2).
