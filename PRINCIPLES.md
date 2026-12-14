# PRINCIPLES.md

**Version:** 1.5.0 — bumped in a separate commit on every amendment, recorded in `docs/decisions.md` (major: removed or reversed · minor: added, or moved up or down a tier · patch: wording). Amendments made in one task before its version reaches `origin/main` share one version: the bump takes the highest kind among them, and each amendment still gets its own `docs/decisions.md` row. Amendments are owner decisions; see `docs/process/principles.md` §2a.

Engineering principles for this project. Each is enforced at a tier:
**T0** written guidance · **T1** reviewer checklist · **T2** hook warns · **T3** hook/CI blocks.
Rules move up a tier when their class recurs in this project (log each incident in `docs/failures.md`).

An accepted entry keeps its meaning. When a principle is removed or its meaning reversed (a major change), a new entry is added and the old one is marked `Superseded by P-NNN`. A tier move, up or down (minor), or a change to the wording or "How checked" (patch) is made in the entry itself, as an amendment by §2a: a separate commit, a version bump, a `docs/decisions.md` row.
Each **Why** names, in one generic sentence, the kind of incident that produced the rule on earlier projects. When such an incident happens here, log it in `docs/failures.md` and add `Origin: F-NNN` to the principle. Delete principles that don't apply.

---

### P-001 — Fix the root cause, not the symptom
- **Why:** a defect class was patched point by point for months, each patch passing review, until splitting the recurrences out exposed several times more root-cause work than the plan showed.
- **Tier:** T1 + T3
- **How checked:** the `analysis` block (`root_cause`, `evidence`, …) is required before `IN_PROGRESS` and before code edits of the active task (analysis gate, T3; it warns instead while `mode: gate-first`); reviewer asks "what caused this, and does the change remove it?" A deliberate workaround is marked temporary with a linked root task.

### P-002 — An invariant, not an allowlist
- **Why:** a recurring defect was "fixed" by adding one more regex or allowlist entry each time — once even under a commit message claiming the list had been replaced by an invariant.
- **Tier:** T1 + T2
- **How checked:** reviewer flags diffs that only extend a list of known cases; patch-guard (`commit-msg`) warns on patch-like fixes to an already-fixed area — `warn` by default, `block` is opt-in; recurrence → `rca` task (see `docs/process/lifecycle.md` §6).

### P-003 — Escalate instead of patching a second time
- **Why:** tasks returned by review were retried by the same author in the same framing, and each retry produced another variant of the same patch.
- **Tier:** T1 + T3
- **How checked:** two review records in a row returned the task (`REQUEST_CHANGES`) → the third record is `ESCALATE` (owner) or `REJECT_RECURRENCE`, and the review gate refuses any other verdict for it; a detected recurrence → `REJECT_RECURRENCE`, task `DEFERRED` into an `rca` task (`absorbed_by`). `rca` depth ≤ 1.

### P-004 — A guarantee without a failing test doesn't exist
- **Why:** a guarantee stated only in a doc, comment or prompt was ignored by the first cheap code path that came along.
- **Tier:** T1
- **How checked:** every new invariant ships with a test that fails when the invariant is removed (red-before-fix); the reviewer and the validator re-run the gate and do not accept a red one. No hook runs the gate: a project that wants it blocking adds the gate command to its CI.

### P-005 — Tests must bite
- **Why:** green, happy-path-only tests kept passing while the code they were meant to guard was broken on the failure branch.
- **Tier:** T1
- **How checked:** reviewer names the line whose removal turns each test red; the task-validator applies 1–3 mutations to critical guarantees only (secret or transcript leak, data loss, the Acceptance failure branch, the task's invariant; decision #32) on a throwaway copy of the tree and fails the task if one survives; acceptance includes the failure branch (empty result, partial write, timeout, duplicate), not only the happy path.

### P-006 — Verify against data and logs, not against the system's own words
- **Why:** a pipeline reported success while every deploy job had been skipped, and the failed delivery went unnoticed because nobody checked the running version.
- **Tier:** T1 + T3
- **How checked:** `VERIFIED` / `DONE` require a `PASS` verify record (`docs/tasks/<ID>.verify/<n>.md`) for the current commit — API tests, an end-to-end UI test run with the project's configured UI runner or a deploy smoke that checks the running version — exercising the Acceptance failure branch and naming a data/log observation (verify gate). `kind: manual` only with a `verify_exception`.

### P-007 — Self-review doesn't count
- **Why:** when "reviewed" was a flag the author set, it was set in far more sessions than a reviewer was actually invoked.
- **Tier:** T3
- **How checked:** `CODE_COMPLETE` requires a review record with `APPROVE` written by the `code-reviewer` agent, not the author (review gate); pre-push lets a task's code out only in `CODE_COMPLETE`, `DEPLOYED`, `VERIFIED` or `DONE`, or with `tail_code: ratified`.

### P-008 — Measure from git and logs, not self-reports
- **Why:** agents reported "idle" while the queue had ready work, and a required tool silently disappeared behind a permission change for weeks — both visible only in logs, not in self-reports.
- **Tier:** T0
- **How checked:** nothing warns or blocks; the rule is kept by where the numbers come from. Hooks journal tool calls and session outcomes into `.teamwright/logs/`; metrics (rework rate, review rounds, recurrence count, cycle time) are computed from commit history, review records and those logs using the commit convention. No single metric is a target. A zero reading is first checked for a broken extractor.

### P-009 — Secrets never reach logs, commits or docs
- **Why:** keys reached plaintext logs through a third-party library's request logging and through exception text, not through the project's own log lines.
- **Tier:** T1 + T3
- **How checked:** secret scanner in the `pre-commit` hook (blocks; `git commit --no-verify` skips it, so a project that needs a backstop runs the same scan in its CI, e.g. `gitleaks git --redact .`); log context is an allowlist; before promising "not logged", name **every** path (own logs, libraries, exception handlers). The component that holds a secret masks it — callers don't.

### P-010 — One source of truth per cross-cutting value
- **Why:** a cross-cutting value computed by two separate chains gave two different answers inside one response.
- **Tier:** T1
- **How checked:** reviewer asks "is this value already resolved somewhere?"; one resolver, others consume it.

### P-011 — One shared seam, not N parallel paths
- **Why:** a guard added to one of several parallel write paths left the other paths open to the same defect.
- **Tier:** T1
- **How checked:** reviewer rejects a new path beside existing ones for the same concern; files that always change together are candidates to merge.

### P-012 — Don't rewrite a known-dangerous function without an invariant
- **Why:** a critical function was rewritten and reverted repeatedly, each rewrite causing a new production incident.
- **Tier:** T0 + T1
- **How checked:** such functions are listed in `CLAUDE.md` → "What you must know" with a link to their decision file; changing one requires a stated invariant, a test that pins it, and owner sign-off.

### P-013 — New config must reach the runtime
- **Why:** new settings were added to a config file but never passed into the running service, and were silently ignored in production.
- **Tier:** T1
- **How checked:** DoD for config changes includes proof the runtime reads the new value (startup log, health output, test through the real loader).

### P-014 — Docs follow code in the same task; CLAUDE.md is a map with a budget
- **Why:** a context file grew to hold every decision and had to be split, because it was loaded into every session before any question was asked.
- **Tier:** T1 + T2
- **How checked:** reviewer checks that touched contracts/decisions are updated in the same commit; a hook warns when `CLAUDE.md` exceeds its size budget (default 40 KB, configurable); it never blocks. `CLAUDE.md` keeps only what costs you **before** you'd think to open a file; the rest lives in `docs/decisions/<area>.md`.

### P-015 — Resolve a recurrence at the level that produced it
- **Why:** a defect class kept returning after each root-cause fix in code, because the cause was a boundary drawn in the wrong place — or a process rule that allowed the defect — not a line of code.
- **Tier:** T1
- **How checked:** every `rca` analysis names its exit — (a) code: invariant in one seam; (b) architecture: `/arch-review` → owner decision, a spec/plan through the project's spec tool when more than one seam or service changes; (c) process: amendment of this file in a separate commit with a version bump. (b) and (c) are owner decisions recorded in `docs/decisions.md`.

### P-016 — A premise only CI can run is run on CI before review
- **Why:** every red CI run on `main` here (10 of 10) was a premise that only CI could run (a Win32 contract, a runner tool, pwsh/C# the host cannot parse, link args, Windows timing, an action default), first executed by the delivery push, and each local fix was again first run on `main`. Origin: F-001, F-002, F-005, F-007, F-008, F-009, F-011 (class `ci-premise-unchecked-before-main`, rca T-066, decisions #90).
- **Tier:** T1 + T2. The rule itself is T1 only: the code-reviewer applies it, and nothing warns or blocks when a task lacks the `CI:` line. The T2 part is the wiring: the flow pushes `wip/<ID>` for areas with `ci_workflow`, and `make check-ci-wip` keeps `ci.yml` triggering on `wip/**` (it fails the gate, so for the wiring it blocks). T3 for the rule (the review gate requiring the run id) is pending kit feedback.
- **How checked:** every task whose diff touches anything outside `docs/**` cites under `## Tests` a line `CI: <run url or id> @ <sha>`: a green run of the full CI workflow (Gate and Windows jobs) on `wip/<ID>`, before `NEEDS_REVIEW → CODE_COMPLETE`. The cited `<sha>` is the head commit of the reviewed diff, or a commit after which only `docs/**` changed up to that head (the `CI:` line and the status commits come after the run). A green re-run (attempt n) at the same sha counts only if every red attempt's failure is outside the task's diff and is logged as its own task or F-entry, cited next to the `CI:` line. A red `wip` run returns the task before review. A rebase before a fast-forward merge changes the sha and the base, so the pre-review line does not prove the merged combination: after a batch of merges, before verification and before the `main` push, the orchestrator runs one full CI on the batch's tip with `git push origin HEAD:wip/<ID>` of any task in the batch. A task's validator accepts that green run as the task's evidence when the task's commits are ancestors of its sha and only `docs/**` changed from it to the checked head, on any `wip/` branch; a red run is traced to its task before any push (decisions #218). The code-reviewer refuses `APPROVE` without that line (T1); "proven by the next push to `main`" is never evidence. The orchestrator's `git push origin HEAD:wip/<ID>` is CI only, not a delivery (pre-push skips it; the branch is deleted at `CODE_COMPLETE`). Not covered: a step or a save gated on `main` never runs on `wip/<ID>`, so its first execution is the next push to `main`. Examples: a step under `if: github.ref == 'refs/heads/main'`, or the save inside rust-cache's post step under `save-if`, where the post step itself runs on wip and only its save is skipped. Such steps are kept to cache saves and the installer's Telegram send (decisions #95). Each consumes only outputs of steps that did run on the wip run and cannot turn `main` red. The tag-only `release` job (`v*` tags) never runs on `wip/<ID>` or `main` either. Its one step `scripts/ci/release.sh` runs `scripts/ci/release-check.sh` first, and the check's pass path and failure branch run in the windows job on every other ref. First executed by the tag push: the windows job's tag-gated installer upload step, the release job's checkout and artifact download, and the real `release.sh` with its publish call (`docs/decisions/ci-toolchain.md` › "Every CI-only premise runs on a `wip/<ID>` run before review", › release).

### P-017 — A red test hands back its bite
- **Why:** tests that passed review as red later turned out not to pin the guarantee: toothless-test was the second finding category here (26 findings, 14 tasks returned, one re-opened after DEPLOYED), each caught by the reviewer or the validator's mutations instead of at test time. Origin: process review 2026-10-09 (decisions #114).
- **Tier:** T1
- **How checked:** a test-writer's handback lists, for each new test, a one-line mutation of the seam (applied on a throwaway copy, never the worktree) and the test run that turned red under it. The orchestrator does not start the developer without the list; the code-reviewer checks that each guarantee in Acceptance has a listed mutation.

### P-018 — A writer pass before review when code named by docs changes
- **Why:** docs-drift was the largest finding category here (62 findings, 20 tasks returned): the writer step ran only when the author judged a contract touched, so the reviewer found the drift. Origin: process review 2026-10-09 (decisions #115).
- **Tier:** T1
- **How checked:** before `NEEDS_REVIEW`, a task whose diff touches a file or symbol named in `docs/architecture.md`, `contracts/`, `specs/*/contracts/` or `docs/decisions/<area>.md` gets a technical-writer pass in the same task. Docs cite files, symbols and sections, never line numbers. The code-reviewer refuses `APPROVE` on a named-but-stale doc.

### P-019 — A task record stays under 40 KB
- **Why:** task files grew to 133 KB (T-006), 81 KB and 73 KB with investigation and validation history, re-read by every role though the analysis block is 4–7 KB. Origin: process review 2026-10-09 (decisions #116); F-045 (T-256, decisions #388).
- **Tier:** T1+T2
- **How checked:** `make check-task-size` (`scripts/ci/task-size.sh`, T2) prints one warning per `docs/tasks/T-<n>.md` over 40960 bytes (raw `wc -c`) and exits 0; the reviewer treats a warning on the task's own record as a Low finding (T1). The remedy: the older history of any section (Investigation, earlier `## Tests` rounds, Notes, closed follow-ups, Validation) moves to `docs/tasks/<ID>.history.md`; the record keeps the front matter, Context, Acceptance, the current `## Tests` with its `### Failure branches` table and `CI:` line, open follow-ups, a summary and a link. The move is a docs-only commit.

### P-020 — A guard decides on a switch or a literal it owns, never on a model of another tool's parser
- **Why:** a tripwire that re-reads another tool's grammar passes every shape it does not read, and every patch adds another clause to the model. Here: the first guard rewrite was T-038 (F-003). The class came back in the next guard designed, `release-guard.sh` (T-026, then rca T-085): three patches in two days, and review 4 still found probes that passed. It came back again in `role-tools.sh` (T-082, rca T-113), a guard designed in a task with no `checker:` key, so the design-time step never fired. Origin: F-003, T-085 (decisions #120), T-113 (decisions #154).
- **Tier:** T1+T3
- **Scope:** guards this project owns. Kit-owned hooks it cannot rewrite (`scripts/hooks/test-guard.sh`, `_hookio.py`) are outside it (decisions #230).
- **How checked:** a guard is a `checker: true` task, i.e. a tripwire over text that another tool interprets (workflow YAML, shell, Rust, Cargo, JSON). It may pass only on one of these:
  - a platform-enforced switch pinned as literal text, such as a permission or a compiler or cargo flag;
  - a byte-exact comparison with a block or line the guard owns;
  - the absence of a raw token anywhere in the scanned files (fail-closed: any occurrence refuses).

  It never passes because its own reading of another tool's grammar found no violation. The analysis of a `checker: true` task says which of these it decides on (`decides_on: switch | literal | token`) and names the switch, literal or token. The code-reviewer returns `REJECT_RECURRENCE` (class `guard-model`) for a guard diff that adds a tokenizer, a scalar or comment reader, or a pass decided by such a reader.

  Mechanical trigger (T3, decisions #154): the git pre-commit hook (`scripts/hooks/pre-commit`, test `make check-guard-trigger`) refuses a commit that stages a guard change, decided on the raw staged paths with no Make or shell parsing (decisions #154, #155): any path under `scripts/ci/`, `scripts/licenses/` or `scripts/hooks/` (T-193, decisions #215, #329; kit hooks there stay outside the pass rule of #230 but inside this trigger), the path `Makefile`, or a path ending in `.mk`, of any status (added, changed, deleted, renamed) — unless the active task (`$TEAMWRIGHT_TASK`, else `.teamwright/current-task`) has `checker: true` and a non-empty `analysis.decides_on`. A task record without a `checker:` key counts as `checker: false`; no active task, or no record for it, refuses too. The `decides_on` cell of the guard table in `docs/decisions/ci-toolchain.md` is copied from the task's analysis, not chosen by the writer.

### P-021 — Verification before new starts
- **Why:** with `ready.after: code_complete` new work starts on top of unverified tasks, so a verify failure reopens more each day. At the review of 2026-10-30, 15 tasks waited at `CODE_COMPLETE` and 1 of 27 tasks seen since 2026-10-24 was done. Origin: process review 2026-10-30 (decisions #217).
- **Tier:** T1
- **How checked:** in `/teamwright:parallel auto` the orchestrator starts no new `TODO` task while more than 5 tasks wait at `CODE_COMPLETE` for verification; it verifies first. Pipelines already running finish. A verification that waits for the owner's `main` push is asked as that question at once, not at the end of the pass. Each process review reports the `CODE_COMPLETE` count.

### P-022 — One acceptance round, a bounded mutant catalogue
- **Why:** on 2026-11-14 five tasks went back from acceptance on surviving mutants that were gaps in tests, not wrong behaviour (T-127 for the second time), and catalogues grew without a bound (T-144: 50 mutants); each round repeats red-tests, implement, review, CI and verify. Origin: pipeline cost relayed by the monitoring session (decisions #281, #282).
- **Tier:** T1
- **How checked:** the task-validator runs one acceptance round per task. A surviving mutant that shows a test gap is written to `docs/tasks/<ID>.follow-ups/` (Medium when it covers an Acceptance line) and does not by itself make the verdict FAIL; FAIL needs a behaviour defect — the code does the wrong thing, or the Acceptance failure branch is not met — with the observation that shows it. A task's mutant catalogue (`docs/tasks/<ID>.mutants/`, or the catalogue list in the record) holds at most 15 mutants; the test-writer picks the 15 that cover the Acceptance lines and failure branches first. The orchestrator spawns every role with `model` from `process.models` of its stage. Each process review reports acceptance rounds per task.

---

## Registry

| ID | Principle | Tier | Status |
|---|---|---|---|
| P-001 | Root cause, not symptom | T1+T3 | Accepted |
| P-002 | Invariant, not allowlist | T1+T2 | Accepted |
| P-003 | Escalate instead of patching twice | T1+T3 | Accepted |
| P-004 | Guarantee needs a failing test | T1 | Accepted |
| P-005 | Tests must bite | T1 | Accepted |
| P-006 | Verify the running system against data/logs | T1+T3 | Accepted |
| P-007 | Self-review doesn't count | T3 | Accepted |
| P-008 | Measure from git/logs | T0 | Accepted |
| P-009 | Secrets never in logs | T1+T3 | Accepted |
| P-010 | Single source of truth | T1 | Accepted |
| P-011 | One shared seam | T1 | Accepted |
| P-012 | Invariant before rewriting dangerous code | T0+T1 | Accepted |
| P-013 | Config must reach runtime | T1 | Accepted |
| P-014 | Docs follow code; CLAUDE.md is a map | T1+T2 | Accepted |
| P-015 | Recurrence resolved at its level (code / architecture / process) | T1 | Accepted |
| P-016 | CI-only premise run on CI before review | T1+T2 | Accepted |
| P-017 | A red test hands back its bite | T1 | Accepted |
| P-018 | Writer pass before review when code named by docs changes | T1 | Accepted |
| P-019 | Task record under 40 KB | T1+T2 | Accepted |
| P-020 | A guard decides on a switch, an owned literal or a raw token | T1+T3 | Accepted |
| P-021 | Verification before new starts | T1 | Accepted |
| P-022 | One acceptance round, a bounded mutant catalogue | T1 | Accepted |
