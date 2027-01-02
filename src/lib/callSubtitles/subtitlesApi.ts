// The call-subtitles IPC as the call-subtitles page sees it (specs/008-call-live-subtitles
// contracts/ipc.md "Window call-subtitles", T-313).
//
// One IPC module per contract: this module holds the only invoke / listen / window calls of
// the call-subtitles page and the one TS declaration of its wire (the serde form of
// voicen_core::call::subtitles::board SubtitleView / SubtitleEntry / SubtitleStyle, pinned by
// e2e/fixtures/call-subtitles-wire.json); the e2e mock re-exports these types. Nothing here
// decides what is shown: values reach the caller as the shell sent them, and a rejection or a
// refused listen reaches the caller unchanged (the page decides what a refusal shows).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
// Relative, not `$lib`: e2e/support/tauriMock.ts imports these wire types too.
import type { IndicatorWarning } from "../callIndicator/indicatorApi";
import type { UiLanguage } from "../i18n";

/** core `SubtitleTrack`: which call track the entry belongs to. */
export type SubtitleTrack = "mic" | "system";

/** core `SubtitleStyle`: the window's style; a hand-edited settings file may hold values out of the product range (`view.ts` `clampStyle`). */
export interface SubtitleStyle {
  /** Font size in px. */
  fontPx: number;
  /** The panel's opacity, a percentage (80 is 80 %, not 0.8). */
  opacity: number;
  /** Clicks reach the window behind; only the tray can turn subtitles off then. */
  clickThrough: boolean;
}

/** core `SubtitleEntry`: a line of transcript, or a mark that keeps its place in the order. */
export type SubtitleEntry =
  | { id: number; kind: "line"; text: string; track: SubtitleTrack }
  | { id: number; kind: "failed"; count: number; reason: string; track: SubtitleTrack }
  | { id: number; kind: "waiting"; track: SubtitleTrack };

/** One `subtitles://view` event, or the `call_subtitles_state` reply (core `SubtitleView`). */
export interface SubtitleView {
  /** Grows with every change; the shell may skip views, and only a greater rev is newer. */
  rev: number;
  /** The language of every text in this view and of the page's own texts. */
  lang: UiLanguage;
  /** In the wire's order, oldest first. Ids follow the answer order, not this one. */
  entries: SubtitleEntry[];
  recording: boolean;
  /** Rendered by Rust (the indicator's warnings, shown as given). */
  warnings: IndicatorWarning[];
  style: SubtitleStyle;
}

/** contracts/ipc.md: the event the shell emits to the window labelled `call-subtitles`. */
const VIEW_EVENT = "subtitles://view";

/**
 * `subtitles://view`: every view the shell draws. The payload is the event's as sent.
 * Register it before `subtitlesState()` is invoked, so a webview that loads late misses nothing.
 */
export function onView<P extends SubtitleView = SubtitleView>(handler: (view: P) => void): Promise<UnlistenFn> {
  return listen<P>(VIEW_EVENT, (event) => handler(event.payload));
}

/** `call_subtitles_state`: the current view. Invoke it only once the `subtitles://view` listener is registered. */
export function subtitlesState(): Promise<SubtitleView> {
  return invoke<SubtitleView>("call_subtitles_state");
}

/** `call_subtitles_drawn`: the page drew the view `rev`; every line first shown at or before it is confirmed (the shell may skip views in between). */
export function drawn(rev: number): Promise<null> {
  return invoke<null>("call_subtitles_drawn", { rev });
}

/** `call_subtitles_off`: turn the subtitles window off (the shell decides what follows). */
export function off(): Promise<null> {
  return invoke<null>("call_subtitles_off");
}

/** An edge or corner the window is resized from; the tauri api's own direction names. */
export type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>["startResizeDragging"]>[0];

/** Drag the window by its strip: the package's own command, for the current window's label. */
export function startDrag(): Promise<void> {
  return getCurrentWindow().startDragging();
}

/** Resize the window from `direction`: the package's own command, for the current window's label. */
export function startResize(direction: ResizeDirection): Promise<void> {
  return getCurrentWindow().startResizeDragging(direction);
}
