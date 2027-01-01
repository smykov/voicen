# Implementation Plan: Call Mode 1b — Live Subtitles

**Branch**: `008-call-live-subtitles` | **Date**: 2026-12-23 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/008-call-live-subtitles/spec.md`

## Summary

Show what both sides of a call say, within about 4 s, in a window that never takes focus. Subtitles is a second toggle next to 1a's Record. Requirements: v7 §3 row "1b"; decisions #453–#464.

- Each track is cut into phrases at pauses, each phrase goes to the API engine or the local server, and the text appears as a line.
- Subtitles never slow or damage a recording, and never write call audio or text to disk.
- With only Subtitles on, the subtitle window takes over the levels and warnings that the recording indicator shows in 1a.
- The engine for subtitles and the engine for the final transcript are chosen separately.

Technical approach (reasons in [research.md](research.md)):

- **Core**: a new `call::subtitles` module with a phrase cutter, a queue per track, and a `Board` that decides what the window shows. All three are tested on Linux. The 1a feed from the writer thread gains times and breaks. The session gains a state that exists without a recording.
- **Shell**: a `call-subtitles` Tauri window built like `call-indicator`, two tray rows, and the hotkey's last combination.
- **UI**: a `/call-subtitles` page that only draws the view it receives, and new fields in the Calls settings tab.

## Technical Context

**Language/Version**: Rust 1.99 (edition 2021); TypeScript and Svelte 5.

**Primary Dependencies**: no new ones. Reused: the engines and their time limits, Silero through `SpeechSpans`, the 1a session, capture and warnings, tauri 2.12.

**Storage**: new fields in the `calls` section of `settings.json`; the existing `mode.subtitles` in `meta.json`. No other file.

**Testing**: `scripts/tw-test core`, vitest and Playwright on Linux; `src-tauri/tests` and the real Silero model in Windows CI; the owner's PC for real calls.

**Target Platform**: Windows 10 22H2 / 11 x64; dev host Linux.

**Project Type**: desktop app (Tauri 2).

**Performance Goals**: ≥ 90 % of phrases shown within 4 s of the end of speech (SC-001). Budget: 0.6 s pause, ≤ 0.25 s detection step, ≤ 0.1 s drawing, which leaves about 3 s for the request. Detection ≤ 50 ms per step per track.

**Constraints**: the writer thread never waits for subtitles; no call text, audio or language on disk or in the log; the window never becomes the foreground window; Windows-only code stays in `src-tauri`.

**Scale/Scope**: one session, two tracks, at most 4 requests in flight and 6 phrases waiting; 4 h.

No NEEDS CLARIFICATION remains. Three window behaviours and the detection time are unproven; each has a fallback and comes first in the order below.

## Constitution Check

*GATE: checked before Phase 0 and again after Phase 1.*

| Principle | How this plan complies | Status |
|---|---|---|
| I. PRINCIPLES.md | Each guarantee gets a red test with its failure branch. The display rules, queue and cutter are pure code with one owner each. Host notices and engine checks have one function for both call roles instead of a second copy. | PASS |
| II. Privacy by default | Phrases live in memory until answered. The host notice comes before the first audio goes to a new host. A test plants words, a key, a host and a device name and looks for them in the log and on disk. | PASS |
| III. Never lose words | Subtitles are a disposable view; the recording stays the source of the final. The writer thread only does `try_send`, and a test compares the recorded files with subtitles on, off, toggled and stuck. Lost phrases are marked, never silent. | PASS |
| IV. Core + thin shell | Cutting, queueing, ordering, limits, warnings and settings are core. The shell holds the window, the cursor check, tray and hotkey. | PASS |
| V. Measured, not assumed | `shown_ms` per phrase gives SC-001 from a real call's log. Detection time is measured on Windows before the cutter's step is fixed. | PASS |

After Phase 1: still PASS. No entry for Complexity Tracking.

## Modules and seams

| Seam | Where | Change |
|---|---|---|
| Feed | `call::session` writer → `SubtitleConsumer` | events with `CaptureStamp` and breaks |
| Phrase cutting | new `call::subtitles::cutter` over `vad::SpeechSpans` | — |
| Queue and sending | new `call::subtitles::{queue, worker}` over `call::engines::call_engine_for` (T-307; the row first said `engine_for`, see R7) | — |
| Display rules | new `call::subtitles::board` → port `SubtitleDisplay` | — |
| Session | `call::session` | `SubtitlesRun`, engine refusal, last combination, 4 h without a recording, moving warnings |
| Call engines | `call::engines` (new) | usability, engine per role, hosts to announce; replaces `new_provider_host` |
| Final pass | `call::final_pass` | engine from `calls.final_engine` |
| Settings | `settings`, `settings::service` | new fields, two narrow writers |
| Saved call, log | `call::storage`, `diag` | real subtitles state; five new lines |
| Tray | `tray` table ↔ `src-tauri/src/tray.rs` | two rows, the `Subtitles` tray state (T-309: `contracts/ipc.md` › Tray) |
| Window | new `src-tauri/src/call_subtitles.rs` | window, cursor check, commands |
| Page | new `src/routes/call-subtitles`, `src/lib/callSubtitles` | draws `SubtitleView` |
| Measurement | `examples/wer.rs` | mode `subtitles` |

1a tests that change with their rules (spec, Assumptions): "subtitles write no log line", "device warnings are not shown with only Subtitles on", and the fixed `subtitles 0`.

## Where each requirement is verified

| Spec | Linux core | Linux UI | Windows CI | Owner's PC |
|---|---|---|---|---|
| FR-001, FR-003, FR-004 | toggles, combinations, refusals; 1a file and new install | tray rows from the table; refusal notice | hotkey route | first real start |
| FR-002, FR-012 | identical recordings with subtitles on, off, toggled, stuck | — | WAV call | SC-003 |
| FR-005 | `meta.json` and log follow the toggle | — | — | — |
| FR-006 | warnings move; levels without a recording | warnings and levels in the page | dismiss with click-through on | silence warning |
| FR-007, FR-008 | cutter with fakes; fallback | — | real Silero: SC-004, step time | — |
| FR-009, FR-018–FR-020 | engine per role, "diarize", change on waiting phrases | Calls tab | WAV call to a mock server | — |
| FR-010, FR-011, FR-013 | queue and board | order, wrapping, hiding the oldest | — | reading a call |
| FR-014, FR-015, FR-028 | placement correction | the control | style bits, foreground check | SC-006, monitors |
| FR-016, FR-017 | settings ranges; catalog parity | live changes; EN and RU | click-through style | — |
| FR-021 | hosts per role, before the first send | host line in settings | — | — |
| FR-022, FR-025, FR-029 | no new file; planted words; log lines | no language in the page | — | SC-001 from the log |
| FR-023, FR-024 | 4 h rules; captures released | — | captures released | — |
| FR-026, FR-027 | the final reads only the tracks; `wer` scoring | — | — | SC-007 |

## Order of work

For `/speckit-tasks`. Each step can be shipped without the ones after it; Subtitles isn't offered in the tray or by the hotkey before step 6.

1. **Trial on Windows**: resizing without focus, transparency, and the dismiss control with click-through (R11, R12); detection time per step (R4). Result: chosen variants or fallbacks, recorded in `docs/decisions/`. It needs Windows CI and a short check on the owner's PC.
2. **Settings and call engines**: new fields, engine per role, host notices, and the final pass using its own choice. Useful without subtitles.
3. **Feed and cutter**.
4. **Queue, worker and board**, up to a view, with a fake display.
5. **Session**: `SubtitlesRun`, refusals, 4 h, warnings, last combination, `meta.json`, log.
6. **Window, page and tray**.
7. **Window settings in the Calls tab**, live changes, click-through from the tray.
8. **`wer` mode, user docs, and the owner's checks**.

Steps 2 and 3 don't depend on each other. **T-159**, the owner's check of 1a on Windows, comes later and blocks nothing; a capture defect of 1a may therefore first show up through subtitles.

## Project Structure

```text
specs/008-call-live-subtitles/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── core-subtitles.md   # feed, cutter, display port, engines, log lines
│   └── ipc.md              # window, events, commands, tray, settings tab
├── checklists/
└── tasks.md                # created by /speckit-tasks, not by this step

crates/voicen-core/src/call/
├── subtitles/{mod,cutter,queue,worker,board}.rs   # new
├── engines.rs                                     # new
└── session.rs, final_pass.rs, storage.rs, indicator.rs, events.rs
crates/voicen-core/src/{settings/,diag/,tray.rs}, examples/wer.rs
src-tauri/src/call_subtitles.rs                    # new
src-tauri/src/{call.rs,tray.rs}, build.rs, capabilities/call-subtitles.json
src-tauri/tests/call_subtitles.rs                  # new
src/routes/call-subtitles/, src/lib/callSubtitles/ # new
src/lib/settings/, i18n/{en,ru}.json, e2e/call-subtitles.spec.ts
```

**Structure decision**: the existing core, shell and UI split. No new crate or package.

## Risks

| Risk | Effect | Answer |
|---|---|---|
| Resizing activates the window | keystrokes lost | size in settings, drag only (#462) |
| The dismiss control can't take clicks alone | clicks blocked or warning stuck | click-through pauses while a warning is shown (#462) |
| Transparent webview flashes or falls behind | poor window | opaque page, one alpha for the whole window |
| Detection is slower than 50 ms per step | late lines, busy processor | 500 ms step, then an energy pre-gate |
| The provider takes more than about 3 s | SC-001 missed | `request_ms` next to `shown_ms` in the log shows whether the provider or the app is slow |
| Changes in `session.rs`, already 2,700 lines | 1a regressions | new state in its own module; 1a tests stay as they are except the three rules above |

## For the owner

- **Host notice**: settled, once per cloud host (decisions #465).
- **The 1a indicator** is a Tauri window although #301 chose a native one, and no decision records why. The subtitle window follows the indicator. The trial's result can close that gap too.

## Complexity Tracking

No violations.
