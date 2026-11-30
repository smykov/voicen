# CLAUDE.md

<!--
This file is a MAP, not an encyclopedia. It is loaded into every session in full,
so every line is paid for on every run.
Size budget: a hook warns when it exceeds 40 KB (TEAMWRIGHT_CLAUDE_MD_MAX_KB in
.claude/settings.json). That is a ceiling, not a target: a map is usually far shorter.
Put in here only what costs you BEFORE you'd think to open a file.
Everything else goes to docs/decisions/<area>.md and is linked from the index below.
Replace every <placeholder>; delete sections that don't apply.
-->

## Process

This repository follows the teamwright process: start with `AGENTS.md` (roles, sessions, rules). Statuses and transitions: `docs/process/lifecycle.md`. A hook refused or warned: `docs/process/gates.md` (each gate's exits). Who does what: `docs/process/roles.md`, `docs/process/sessions.md`. A `TEAMWRIGHT_PAUSE` file at the root stops all pushes. In Claude Code, `/teamwright:flow` picks the next step.

## Project

Voicen — a Windows desktop dictation tool: a global hotkey records the microphone, the audio is transcribed (OpenAI-compatible API, built-in whisper.cpp, or a local OpenAI-compatible server), optionally post-processed by an LLM, then copied to the clipboard and pasted into the focused input field. Public open-source (MIT). Requirements: `docs/requirements.md` (approved v3).

**Stack:** Tauri 2; Rust 1.99 core library (`crates/voicen-core`) and Windows shell (`src-tauri`); UI in TypeScript + Svelte 5 (SvelteKit static, Vite); NSIS per-user installer. Target: Windows 10/11 x64. Dev host: Linux.

## Where things live

| Path | What |
|---|---|
| `crates/voicen-core/` | Platform-independent core (area `core`): engines, pipeline, settings, VAD gate, build info |
| `crates/voicen-whisper/` | Built-in engine: whisper-rs loader/model implementing core's `SpeechModelLoader`, and `SileroDetector` (`Clone`, one shared load) implementing core's `SpeechDetector` and `SpeechSpans` on whisper.cpp's VAD (static AVX2 whisper.cpp, static CRT). Built and tested in Windows CI; the Linux gate only lints it (`make check-whisper`, `DOCS_RS=1`). Checkers: `scripts/ci/whisper-cmake-cache.sh`, `scripts/ci/crt-imports.sh`, and for the bundled libopus `scripts/ci/opus-cmake-cache.sh` (static CRT via `cmake/msvc-static-crt.cmake`); CI fetches the tiny test model and the pinned Silero model (`fetch_model <dir> silero`, into `VOICEN_SILERO_TEST_MODEL`) with `crates/voicen-core/examples/fetch_model.rs` (`docs/decisions/ci-toolchain.md`) |
| `src-tauri/` | Tauri shell: tray, hotkey, capture, clipboard, paste, IPC commands — Windows-only, built and tested only in Windows CI |
| `src/` | Web UI (area `ui`); unit tests `src/**/*.test.ts` |
| `e2e/` | Playwright UI tests, Tauri IPC mocked via `window.__TAURI_INTERNALS__`; specs import `test`/`expect` from `e2e/support/boot` (boot fixture); each run builds and serves privately (`docs/decisions/ui-e2e.md`) |
| `docker/rust.Dockerfile` | Toolchain image `voicen-rust:1.99` for area `core` (`make core-image`); pinned sccache and the ENTRYPOINT `docker/voicen-core-entry.sh` (shared compiler cache, plain rustc when its dir is absent; `docs/decisions/ci-toolchain.md`) |
| `docker/ui.Dockerfile` | Toolchain image `voicen-ui:1.63.0` for area `ui` (Node 24, pnpm, Playwright; `make ui-image`); the tag is the area's `image` in `.teamwright/config.yml`, read through `scripts/ci/area-image.sh`; the Playwright base is pinned by digest (`docs/decisions/ui-e2e.md` E3) |
| `.github/workflows/ci.yml` | Linux gate + Windows build / silent install / smoke (= "deployed"); runs on push to `main` and `wip/**` (the pre-review run of P-016) unless the push changes only `docs/tasks/**` (`paths-ignore`, T-083; `v*` tag pushes are not path-filtered); caches are saved and the installer is sent to Telegram from `main` (and `v*` tags) only, through `scripts/ci/telegram-send.sh`, whose failure branch runs with a fake token off `main` and tags; a `vX.Y.Z` tag is published to GitHub Releases by the tag-only `release` job, whose one step `scripts/ci/release.sh` runs `scripts/ci/release-check.sh` first (its pass path and failure branch run in the windows job on every other ref); the token is read-only in every other job, and the release job is byte-identical to `scripts/ci/release-job.yml` and the header (line 1 to `jobs:`, comments included) to `scripts/ci/release-header.yml`, and the windows job head (`  windows:` to its first `    steps:`, with `timeout-minutes: 120`; the two `cargo test` steps have 30) to `scripts/ci/windows-head.yml` (R15, T-230), and the windows job's upload step (the only artifact: installer and `voicen-X.Y.Z-symbols.zip`, which the `v*` release carries, `v*` tag runs only, kept 1 day) to `scripts/ci/release-upload.yml`, and the Telegram send step (the only place `secrets.TELEGRAM_` occurs, comments included) to `scripts/ci/telegram-send-step.yml`, and every line naming an action (the word `uses`, or `actions/cache`, `setup-node`, `rust-cache`, `cache/save`, `pnpm/action-setup`, comments included) is a line of `scripts/ci/action-lines.txt` or lies in a byte-identical step fragment of `scripts/ci/cache-steps/` (setup-node without a cache, saves from `main` only) (edit each pair together; no comment names an action), and the release job stays the file's last job; `ci.yml` also runs on `workflow_dispatch` (the contour's `gh workflow run ci.yml --ref wip/<ID>`; release, upload and Telegram stay `push`-only), and the teamwright contour is the two workflows `teamwright-agent.yml` and `teamwright-next.yml` (names compared as literals, the only files with a write token besides the release job; the agent job ends with the byte-pinned tail `scripts/ci/contour-upload.yml` (from `Chain: the next stage` to the end, on the line right after `contour-push.yml`; every token-holding step there pins `BASH_ENV` and a fixed PATH, T-230), its session artifact the only upload besides the installer's, and its post-session count, `task/<ID>` push and uncommitted-patch steps, run on every session ending, are byte-pinned as `scripts/ci/contour-push.yml`, T-236; the agent job's two steps `Prebuild before the stage` and `Prebuild report` are pinned as `scripts/ci/contour-prebuild.yml` and `scripts/ci/contour-prebuild-report.yml` by `release-guard.test.sh`, T-261, and its inline step `Session cost` (between `Prebuild report` and `Did the stage commit?`) as `scripts/ci/contour-cost.yml` by `check-contour-cost`, T-280, `docs/decisions/ci-toolchain.md`), each with its header (line 1 to `jobs:`) byte-identical to `scripts/ci/contour-heads/<name>` (per-task concurrency groups `teamwright-agent-<ID>` / `teamwright-next-<ID>`: one stage per task at a time; the owner's `teamwright` label on an open Issue titled `T-NNN: ...` starts a chain through `teamwright-next.yml`'s relay job `start` (`issues: labeled`, title parsed only by `scripts/ci/contour-label.sh`, `make check-contour-label`), which dispatches hop 0, and a `CODE_COMPLETE` task with nothing on `task/<ID>` to merge ends with "verify locally" (T-231); the dispatcher starts a stage only while fewer than `MAX_PARALLEL` other tasks have an unfinished stage, 5 (decisions #296), set once in `teamwright-next.yml`'s job env and counted only by `scripts/ci/contour-busy.sh`) (`make check`: `check-ci-wip` (alias of `check-release-guard`), `check-telegram-send`, `check-telegram-failure-branch`, `check-release-check`, `check-release`, `check-release-guard`, `check-contour-busy`, `check-kit-pin`, `check-contour-prebuild`, `check-contour-cost`; `docs/decisions/ci-toolchain.md`); `KIT_SHA` in `teamwright-agent.yml` is the commit that `scripts/ci/kit-pins.txt` maps to the installed kit version, checked by `check-kit-pin` |
| `scripts/tw-wip-push`, `scripts/tw-wip-run`, `scripts/tw-launch`, `scripts/hooks/wip-push-guard.sh` | The worktree stage session's CI-only push (#219): `tw-wip-push` writes `refs/heads/wip/<ID>` on `origin` and nothing else, `<ID>` from branch `tw/<ID>`; `tw-wip-run` is its only CI read (#241, T-205: three owned templates, `gh run list`, `gh run view <id> --json` and on red `gh run view <id> --log-failed` (last 200 lines as `LOG: `), for its own `wip/<ID>`, from branch `tw/<ID>` or, in contour mode only (`GITHUB_ACTIONS=true` and `TASK_ID` equal to the ID), `task/<ID>`; waits in the foreground, `Bash(gh:*)` stays denied; `make check-wip-run`); `tw-launch <ID>...` starts the headless sessions with the kit's denials kept and that exception and the CI-read order in the prompt (the kit's own `launch` keeps "Do not push"); `tw-launch --prepare <ID>...` copies the main tree's untracked `.serena` config into the worktrees before the kit's `prepare`, and a launch refuses a worktree whose `.serena/project.yml` differs (T-196); the hook refuses the `git -C` / `git -c` push forms. `.claude/settings.json` allows only the push script; `make check-wip-push` pins it all (`docs/process/gates.md`). `scripts/tw-task-push <ID>` (T-265, #366) is the main-tree orchestrator's hand-off of a worktree task to the contour: it writes only `refs/heads/task/<ID>` from `tw/<ID>` under a force-with-lease, the settings allow it as the one more rule; `make check-task-push` pins it (`docs/process/gates.md`) |
| `scripts/ci/helper-windows.txt` | Helper-window manifest: framework windows the install smoke does not count; read by the smoke predicate, the shell overlay tests and the `make check` tripwire (`docs/decisions/overlay.md` §5) |
| `scripts/ci/shell-targets.txt` | Owned target list of the `voicen` shell package (lib, bin, build script; no example or bench); `make check-shell-layout` compares it with `cargo metadata` and checks the line-1 cfg pins of the lib and bin roots (`docs/decisions/ci-toolchain.md`) |
| `src-tauri/capabilities/` | Per-window grants; every `#[tauri::command]` is listed in `src-tauri/build.rs` `APP_COMMANDS` and granted as `allow-<command>` to exactly the labels whose page invokes it, or tauri refuses it (on Windows only; `src-tauri/tests/app_acl.rs` pins it, `docs/decisions/ipc-acl.md`) |
| `scripts/ci/credentials.ps1` | The only way a Windows CI step plants or observes Credential Manager entries (Win32 `CredWriteW`/`CredReadW`/`CredEnumerateW`/`CredDeleteW`); `make check` refuses any other Credential Manager entry point (Win32 `Cred*` call, `cmdkey`, `vaultcmd`, ...) in workflows and `scripts/ci` (`docs/decisions/windows-ci-runner.md`) |
| `scripts/ci/role-heads/` | Owned front matter of each `.claude/agents/**` role file, byte-exact; `make check-role-tools` compares them and the file set (`docs/decisions/context-tools.md`); `make check-serena-pin` compares their Serena names with the contour's `--allowedTools` through `scripts/ci/serena-tools.txt` and pins `.mcp.json` to `scripts/ci/mcp.json` (`--agent-interface tools`). A guard change (a staged path under `scripts/ci/`, `scripts/licenses/` or `scripts/hooks/`, `Makefile` or `*.mk`) is committed only in a task with `checker: true` and `analysis.decides_on` (pre-commit; `make check-guard-trigger`; `docs/process/gates.md`) |
| `docs/plan.md` | Stages and what is in each |
| `docs/requirements.md` | What must be true (FR-NN, NFR-NN) |
| `docs/architecture.md` | Components, data flow, boundaries |
| `docs/decisions.md` | Append-only decision log |
| `docs/decisions/<area>.md` | Why an area is shaped the way it is: invariants and the defects behind them |
| `docs/open-questions.md` | Unresolved questions (OQ-NN) |
| `docs/failures.md` | What broke, why, which rule it produced (F-NNN) |
| `docs/tasks/` | One file per task (T-NNN); `<ID>.reviews/` review records, `<ID>.verify/` verification records |
| `specs/` | Spec Kit feature specs, plans, tasks; tasks link them via `design_ref` |
| `docs/sprints/` | One file per sprint |
| `PRINCIPLES.md` | Engineering principles with enforcement tiers |

## What you must know before opening any file

- **Windows-only code lives in `src-tauri` or behind a trait in `voicen-core`.** The local gate builds only `voicen-core` on Linux; anything Windows-specific is proven only by the Windows CI job (decisions #5).
- **Rust runs only in Docker** (`scripts/tw-run core -- ...`); there is no host toolchain. Rebuild the image with `make core-image` after changing `docker/rust.Dockerfile`.
- **Never log transcript text, audio or API keys** (FR-20, NFR-04). Keys live in Windows Credential Manager only.
- **Shell tests live only in `src-tauri/tests/*.rs`** (they get the Common-Controls v6 manifest from `src-tauri/build.rs`); line 1 of `src-tauri/src/lib.rs` / `main.rs` is the crate-level cfg pin (code there is empty under test), `[lib]` keeps `test = false` and `doctest = false`, `[[bin]]` keeps `test = false`, and cargo's target set must equal `scripts/ci/shell-targets.txt` — `make check` compares (`docs/decisions/ci-toolchain.md`). Shell tests read the clock through `src-tauri/tests/timing_support` (clippy disallowed-methods, `make check`), with one more exemption (core's `tests/common`, via `settings_ipc.rs` and `dictation_e2e.rs`) and review-only residuals (`docs/decisions/windows-shell.md`).

## Commands

```sh
pnpm install && make core-image && make ui-image  # setup (pnpm install runs on the host Node, package.json engines >=20.19; the ui image has Node 24)
make check                                      # gate — must be green before NEEDS_REVIEW (`make check WORKERS=1` lowers the e2e workers, default 2)
scripts/tw-test core <filter>                       # single core test (the test guard refuses a direct cargo test)
mkdir -p "$(git rev-parse --path-format=absolute --git-common-dir)/../.teamwright/cache/core/shared/_tw-sccache"  # once per machine: every tree's core runs share one sccache cache (10G cap; clear with rm -rf of that dir; docs/decisions/ci-toolchain.md)
pnpm test -- <file>                             # single UI unit test, on the host Node (the gate runs `pnpm test` in the ui image, Node 24); goes through scripts/ui-unit-test.mjs, which exits 2 on an e2e/ selector (use `pnpm e2e`) or a selector naming no existing file (scripts/ui-test-select.mjs routes mixed selector sets for `tw-test`; docs/decisions/ui-e2e.md E5)
pnpm dev                                        # UI in a browser (no Rust side; IPC calls fail)
pnpm e2e                                        # UI end-to-end (Playwright, Chromium, mocked IPC); runs only through this entry, in the ui image (Docker required; `make ui-image` after a Dockerfile change). A bare `playwright test` on the host is refused; `BASE_URL` against a host server is unsupported
make licenses                                   # regenerate THIRD-PARTY-NOTICES.txt; commit it whenever dependencies change (make check fails when stale)
```

Gotchas: the app itself (`pnpm tauri dev/build`) runs only on Windows; on Linux verify the UI with mocked IPC and core with fakes. The gate's license check needs crates.io access; offline it says "cannot run" (not a license failure), see `docs/decisions/licenses.md`.

## Rules

- Follow the task lifecycle: no code before the task's `analysis` block is filled; status changes are commits `chore(task): T-NNN FROM→TO`.
- Edit task records (`docs/tasks/*.md`: status and front matter included) only with the Edit/Write tools; the analysis gate refuses shell edits (process review 2026-10-25, decisions #208).
- Gate green before `NEEDS_REVIEW`. Commit locally; **never push from a DEV session**, except the CI-only `wip/<ID>` push (not a delivery; the branch is deleted at `CODE_COMPLETE`): the main-tree orchestrator makes it with the plain `git push origin HEAD:wip/<ID>` (#202), a worktree's own stage session (branch `tw/<ID>`) only through `scripts/tw-wip-push [<commit>]` (#219; `docs/process/gates.md` › WIP push guard). A teamwright contour job's `task/<ID>` / `wip/<ID>` push (`TEAMWRIGHT_WIP_REFS_RE='^refs/heads/(wip|task)/'`) is likewise not a delivery (#253; `docs/process/gates.md`), and so is the main-tree orchestrator's hand-off `scripts/tw-task-push <ID>` (#366). Every other push stays forbidden.
- A task with a diff outside `docs/**` cites under `## Tests` `CI: <run> @ <sha>`, a green full `ci.yml` run on `wip/<ID>` before `CODE_COMPLETE` (P-016): `<sha>` is the reviewed head or a commit after which only `docs/**` changed; a green re-run at the same sha counts only if each red attempt's failure is outside the diff and logged as its own task or F-entry, cited next to the line. Steps gated on `main` never run on `wip/`. The next push to `main` is never evidence.
- Self-review doesn't count — `CODE_COMPLETE` is set only by a separate review.
- Large work (more than one seam or service, or unsettled behaviour) starts in the spec tool; its tasks carry `design_ref`. Small work goes straight to a task.
- On a recurrence of a known defect class: stop patching, open a `type: rca` task (`recurrence_of: [...]`); exits — code fix, `/arch-review`, or a `PRINCIPLES.md` amendment (owner decides the last two).
- `VERIFIED` / `DONE` need a `PASS` verify record for the current code (per the task's `surface`); the verifier never edits code.
- Gather context with the configured context and docs tools (`AGENTS.md` › Tools) before text search or memory.
- Docs affected by a change are updated in the same commit.
- Never put secrets, tokens or customer data in code, logs, commits or docs.
- Unsure about a product decision → add to `docs/open-questions.md` and ask; don't guess.
- Owner decisions go into `docs/decisions.md` immediately (Was → Decided).
