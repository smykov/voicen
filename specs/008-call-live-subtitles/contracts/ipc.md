# Contract: Windows, IPC and UI

## Window `call-subtitles`

Route `/call-subtitles`, capability `src-tauri/capabilities/call-subtitles.json`.

| Property | Value |
|---|---|
| Focus | never activated: on show, update, move, resize or click |
| Level | always on top; no taskbar button |
| Size | resizable; minimum 280 × 96 logical px |
| Background | transparent; the panel is painted at the chosen opacity, text at full opacity |
| Lifetime | built hidden when Subtitles goes on, shown when the page is ready, destroyed when it goes off |
| Placement | stored 300 ms after the last move or resize |

The install smoke counts product windows. This one doesn't exist until Subtitles is on, so the expected census doesn't change; `helper-windows.txt` isn't touched.

## Events, shell → page

| Event | Payload |
|---|---|
| `subtitles://view` | `SubtitleView`, the whole state |
| `subtitles://tick` | the indicator's tick: levels and silent flags; only with Record off |

```ts
type SubtitleView = {
  rev: number;                     // grows by one; an older rev is ignored
  lang: 'en' | 'ru';
  entries: Entry[];                // already sorted and limited
  recording: boolean;              // true: no levels and no warnings here
  warnings: { id: number; kind: string; text: string }[];
  style: { fontPx: number; opacity: number; clickThrough: boolean };
};
type Entry =
  | { kind: 'line'; id: number; track: 'mic' | 'system'; text: string }
  | { kind: 'failed'; id: number; track: 'mic' | 'system'; count: number; reason: string }
  | { kind: 'waiting'; id: number; track: 'mic' | 'system' };
```

`text` and `reason` are ready for display. The page renders them as text, never as HTML.

## Commands, page → shell

| Command | Label | Effect |
|---|---|---|
| `call_subtitles_state` | `call-subtitles` | the current view, on load |
| `call_subtitles_drawn { rev }` | `call-subtitles` | the view was drawn; ends `shown_ms` |
| `call_subtitles_off` | `call-subtitles` | turns Subtitles off |
| `call_subtitles_dismiss { id }` | `call-subtitles` | dismisses a warning |
| `call_subtitles_hit_area { rect }` | `call-subtitles` | where the dismiss control is; `null` when there is none |

Each is added to `APP_COMMANDS` and granted to this label only. Dragging and resizing use `core:window:allow-start-dragging` and `core:window:allow-start-resize-dragging`, granted to this label.

## Page

- Labels: "Me" / "Я", "Other party" / "Собеседник"; the track is also marked by more than colour.
- Newest text at the bottom, always fully visible. When entries don't fit, the oldest rows are hidden first.
- Permanent control: turn Subtitles off. Dismiss controls appear only with warnings. None takes focus.
- With click-through on, the "off" control is drawn as inactive, with a hint that the tray turns subtitles off.

## Tray

| Row | Shown | Action |
|---|---|---|
| Subtitles (check mark) | next to Record, once the shell passes a Subtitles state — not before G21 (T-323; `tasks.md` Start condition) | toggles Subtitles |
| Let clicks through (check mark) | while Subtitles is on | toggles `click_through` |

The rows come from the core menu table, `voicen_core::tray::menu(retry_available, CallTray)` with `CallTray { recording, subtitles: Option<SubtitlesTray { on, click_through }> }`, and the shown state from `shown(dictation, CallTray)` (built in T-309, G07). `subtitles: None` means "not offered": the menu is exactly the one without Subtitles, which is what the shell passes until T-323 (G21) carries the Subtitles state in its tray view. With a state the "Call" submenu is: Record (checked while recording), Subtitles (checked while on), "Let clicks through" (checked while `click_through`, a row only while Subtitles is on), Stop — enabled iff Record or Subtitles is on (decision #553); that a click on Stop ends both is the session's and the shell route's, T-323's. The shown state follows HotkeyError > Recording > CallRecording > Error > Subtitles (only while on) > Idle (decision #553). With only Subtitles on, the tray shows its usual icon with the tooltip "Subtitles are on" (decision #469).

| Id | English | Russian |
|---|---|---|
| `tray.call.subtitles` | Subtitles | Субтитры |
| `tray.call.click_through` | Let clicks through | Пропускать щелчки мыши (decision #541) |
| `tray.tooltip.subtitles` | Subtitles are on | Субтитры включены (decision #469) |

The menu ids are `call_subtitles` and `call_click_through` (`TrayAction::{CallSubtitles, CallClickThrough}`, mapped back by `from_id`). The tooltip is the one tray tooltip that does not start with "Voicen" (decision #469). The tray ids of 1a are in [007 contracts/ipc.md](../../007-call-mode-record/contracts/ipc.md) › Message catalog.

## Settings tab "Calls"

- Engine for subtitles and engine for the transcript: API or local server. Under each: the host the other party's audio goes to, or why the engine can't be used. A link opens the engine's own settings.
- The built-in engine isn't listed.
- Window: lines, font size, opacity, click-through. Changes reach an open window at once.

## Messages

All new ids go into `i18n/en.json` and `i18n/ru.json`: track labels, waiting and failure marks with a plural count, the engine refusal, tray rows (the three with their texts: Tray, above), settings labels and the "off" hint.
