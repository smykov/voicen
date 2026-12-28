# Data Model: Call Mode 1b — Live Subtitles

Everything here lives in memory except **Settings** and **Saved call**. Type names are proposals; the rules are binding.

## Phrase

| Field | Meaning |
|---|---|
| `track` | `mic` ("Me") or `system` ("Other party") |
| `seq` | number within the session, for ordering ties and for the log |
| `start` | `CaptureStamp` of the first speech; the sort key |
| `speech_end` | stamp of the last speech; the latency starts here |
| `audio` | 16 kHz mono, ≤ 10 s plus 200 ms padding on each side; freed when the answer arrives or the phrase is dropped |

States: `Open → Waiting → Sent → Recognised | Empty | Failed(reason)`; `Waiting → Failed(Skipped)`; `Waiting | Sent → Discarded` when Subtitles is turned off.

- `Open → Waiting`: 600 ms without speech, 10 s of length, or a break in the track.
- An `Open` phrase is closed and discarded when Subtitles is turned off.
- `Failed` reasons are `FailReason` plus `Skipped`.

## Track queue

One per track: `in_flight` (≤ 2 with the API engine, 1 with a local server) and `waiting` (≤ 3, oldest first; phrases in flight don't count). Adding a fourth drops the oldest as `Skipped`.

## Board

The lines and marks the window can show. Input: phrase transitions. Output: the entries of `SubtitleView`; `ViewState` adds the rest (contracts/core-subtitles.md).

| Entry | Holds | Counts towards the limit |
|---|---|---|
| Line | track, start, text | yes |
| Failure mark | track, start and reason of its newest phrase, count | yes, once |
| Waiting mark | track, start of the oldest `Waiting` or `Sent` phrase | no; at most one per track |

Rules:

1. A phrase becomes an entry when it is **filled** (text or failure). `Empty` and `Discarded` never do.
2. A failure joins the last entry of its track if that entry is a mark. The mark then takes the new phrase's start and reason, its count grows, and it counts as filled now.
3. A recognised phrase of a track ends that track's run of failures. Lines of the other track don't.
4. Only the `limit` entries filled last are kept (2–4, default 3). Lowering the limit drops the oldest-filled at once.
5. The view is sorted by `start`, then `mic` before `system`, then `seq`.
6. Turning Subtitles off clears the board. A late answer after that is `Discarded` and never opens the window.

## SubtitlesRun

Exists while the Subtitles toggle is on.

| Field | Meaning |
|---|---|
| `limit_from` | when the 4 h limit counts from; set at a Subtitles-only start and when Record goes off |
| `warnings` | the 1a `WarningList`, used only while Record is off |
| `devices` | per-track lost and silent state, used only while Record is off |

| Event | Record off | Record on |
|---|---|---|
| Subtitles on | open both tracks; `limit_from = now`; show the window | attach to the open tracks; show the window |
| Subtitles off | release both tracks; close the window | keep recording; close the window |
| Record on | attach the recording; move warnings to the indicator | — |
| Record off, any cause except exit or sleep | — | `limit_from = now`; move non-storage warnings to the window |
| 4 h | stop Subtitles (`MaxLength`) | the recording's limit stops both, the recording first |
| Sleep, exit, shutdown | stop; not restarted | stop both, the recording first |
| Low disk, storage error | not applicable | stop Record only; Subtitles goes on |

## Settings (`settings.json`, section `calls`)

| Field | Type | New install | Missing in an existing file |
|---|---|---|---|
| `last_combination.subtitles` | bool | `true` | `false` |
| `subtitle_engine` | `api` \| `local_server` | `api` | `api` |
| `final_engine` | `api` \| `local_server` | `api` | `api` |
| `subtitle_window.lines` | 2–4 | 3 | 3 |
| `subtitle_window.font_px` | 12–40 | 18 | 18 |
| `subtitle_window.opacity` | 20–100 % | 80 | 80 |
| `subtitle_window.click_through` | bool | `false` | `false` |
| `subtitle_window.placement` | `{ x, y, width, height }` in virtual-screen pixels (`x`, `y` signed, `width`, `height` unsigned); the monitor is implied by the coordinates; optional | none | none |

- A value out of range is refused by the settings save, like other fields.
- `last_combination` is written when a session ends: every toggle that was on at some time in it. A session starts when the first toggle goes on and ends when both are off. A refused toggle keeps the value saved before, so the next hotkey press tries it again.
- `click_through` has two writers, the tray and the settings form. A save changes it only if the form changed it: the `settings_save` request carries an optional `click_through` edit, absent = keep the stored value ([004 contracts/ipc.md › Wire form](../004-settings-and-first-run/contracts/ipc.md)). `last_combination` and `placement` are never taken from a save; each has a narrow writer (`remember_last_combination`, `remember_subtitle_placement`, tray `set_click_through`; T-304, [decisions/settings.md](../../docs/decisions/settings.md)).
- The three engine and window types live in `voicen_core::settings` (`CallEngine`, `SubtitleWindow`, `SubtitlePlacement`); `call/engines.rs` uses them. The three ranges are refused at save (`subtitle.lines_range`, `subtitle.font_range`, `subtitle.opacity_range`), a hand-edited out-of-range number loads as it is and the consumer clamps it.
- A file with no `calls` section, or no `last_combination`, or no `subtitles` in it means Record only (#457). 1a reads these from `defaults(None)`, which will say both on, so they need their own function.
- The placement is corrected by `voicen_core::call::indicator::place_subtitles(stored, default_size, work_areas)` (T-309, G07), in virtual-screen pixels like the setting. A placement fully inside one work area is returned unchanged, size included. Any other is moved into the area `place_indicator` chooses (the one it overlaps most, else the nearest; ties go to the earlier entry — the one rule both functions share), and its size is first limited to that area, so a saved size larger than the monitor shrinks to fit (decision #541). With no placement the window opens at the bottom centre of the primary (first) work area, its bottom edge 16 px above the area's bottom, the default size limited to that area (decision #541). `place_indicator` itself is unchanged: the call indicator's position.

## Saved call (`meta.json`)

`mode.subtitles`: the toggle's state, rewritten when it changes during the recording. No other field changes, and no subtitle text or language is stored.
