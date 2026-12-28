# Plan

<!-- What will be built, in which order, and how we know a stage is done.
     Requirements live in requirements.md; this file references them by FR-NN, it doesn't restate them. -->

## Goal

Release 1 of Voicen: a Windows 10/11 dictation tool, public on GitHub Releases, that pastes dictated text into the focused field — via an OpenAI-compatible API, built-in whisper.cpp or a local server, with optional LLM post-processing. Done when all three success criteria of `docs/requirements.md` §2 hold (speed per NFR-01, 2 weeks of daily use without a crash, installer works on a clean Windows 11). Date: when ready (decisions #82).

## Stages

| Stage | Scope (FR-NN) | Done when | Target date | Status |
|---|---|---|---|---|
| 0 — Skeleton | FR-18 | `make check` green; Windows CI builds, installs and launches the app with the commit in its log | 2026-10-02 (repo `smykov/voicen` exists, decisions #14; CI run 37035261228 on df52798 green for `gate` and `windows`) | done |
| 1 — Dictation via API | FR-01, FR-02, FR-03, FR-04, FR-05, FR-06, FR-10, FR-11, FR-12, FR-20, FR-21, FR-22, FR-24, FR-25, FR-13 (engine part) | hotkey → API transcript pasted into Notepad on the owner's PC; failures notified and retryable | when ready (#82) | code done; open: the owner's release checks on a real PC (T-028) |
| 2 — Local engines | FR-07, FR-08, FR-17, FR-28 | offline dictation with a downloaded `small` model; local server works | when ready (#82) | done: all tasks of its FRs are `DONE` |
| 3 — Post-processing and robustness | FR-09, FR-23, FR-26, FR-27, FR-14, FR-29 | LLM step with fallback; ordering; sleep/resume and mic changes survive | when ready (#82) | done: all tasks of its FRs are `DONE` |
| 4 — Release polish | FR-15, FR-16, FR-19, NFR-01..NFR-12 checks | installer in GitHub Releases; NFR-01 benchmark and NFR-08 checklist pass | when ready (#82) | code done, v0.1.250 is on GitHub Releases; open: the NFR-01 benchmark and the NFR-08 checklist (T-028) |
| Calls 1a — Record and read | FR-30, FR-31, FR-32, FR-33, FR-34, FR-35, FR-36, FR-37, FR-38, FR-39, FR-40, FR-41, FR-42, FR-45, FR-46, FR-47, FR-48, FR-49, FR-50, FR-51, FR-52, FR-59, FR-60, FR-63, FR-64, FR-65, FR-67, FR-71, FR-72, FR-73, FR-75, FR-76, FR-77, FR-80, FR-81, FR-82, FR-83, FR-84 | the owner recorded and read a real one-to-one call | not set | in progress: the code is on `main`; the owner's check on a real PC (T-159) is later and blocks nothing (#471) |
| Calls 1b — Subtitles | FR-53, FR-54, FR-55, FR-56, FR-57, FR-58, FR-66 | subtitles on a real call within success criterion 3 of release 2 | not set | in progress (`specs/008-call-live-subtitles/`) |
| Calls 1c — Diarization | FR-62, FR-74 | DER ≤ 20 % on the corpus; the owner's labelling checked | not set | not started: spec written (`specs/010-call-speaker-diarization/`), trials come before its plan |
| Calls 1d — Local and quality | FR-43, FR-44, FR-61, FR-68, FR-69, FR-70, FR-78, FR-79 | every success criterion of release 2 holds (requirements §2) | not set | not started |

**Stages "Calls 1a–1d"** are the increments of release 2 (decisions #171). The source of their scope is the increments table in `docs/requirements.md` §3, which also names the NFRs and the parts shared between increments (FR-59, FR-60, FR-66, FR-80); here each FR stands once, spelled out, because the progress report matches tasks by the literal FR-NN.

**Minimum release 1 (decision #62, 2026-10-04):** release 1 ships stage 1 (dictation via API) plus the part of stage 4 needed to publish it — the critical path is T-006 (tray, hotkey, capture, paste), T-007 (failure feedback, retry), T-008 (log), T-025 (installer), T-026 (GitHub Releases), T-028 (owner's release checks, API path and local `small`; the Groq block waits on a key, #343), all P1. Stages 2 and 3 (local engines, post-processing, history, robustness extras) move to release 1.x (their tasks are P3; release 2 is call mode, requirements v7, r3#29); the local-model work already done (T-016, T-044, T-045) stays in the code.

## Later: call translation (2a specified, no code yet; the rest queued)

Owner's requirements: `docs/briefs/call-translation/README.md`. Four separate specs in this order: 2a translated subtitles, 3a the other party voiced in the user's language (after a trial), 3b the user's translated voice into a virtual microphone, 3c a voice by voiceprint with the person's permission. The spec of 2a is `specs/009-call-subtitle-translation/`; its code waits until 1b works. The spec of 3a is `specs/011-call-spoken-translation/`; three trials come before its plan, a fourth before its Windows 10 part (decisions #488-#494). The specs of 3b and 3c start only on the owner's explicit word; until then no task or requirement is created for them. The no-gos of requirements §3 stay in force for 1a-1d; for 3a only spoken translation is allowed (decisions #484).

## Out of scope (for now)

- macOS and Linux builds — requirements §3 no-gos.
- Provider-specific APIs other than OpenAI-compatible; automatic fallback between engines; GPU acceleration; streaming transcription.
- Code signing — not in release 1 (decisions #83).

## Risks

| # | Risk | Impact | Mitigation |
|---|---|---|---|
| R-1 | Windows behaviour cannot run on the Linux dev host | regressions reach users | Windows CI job; owner's manual checklist (NFR-08) |
| R-2 | Auto-paste unreliable in some apps | users lose trust | FR-10 fallback to clipboard; NFR-08 checklist |
| R-3 | Unsigned installer with hotkey + input simulation flagged by SmartScreen / antivirus | success criterion 3 fails | RegisterHotKey instead of a low-level hook; unsigned accepted (decisions #83) |
| R-4 | Local engine too slow on CPU | users think the app is broken | recommend `small`, warm model (NFR-03), progress indicator |
