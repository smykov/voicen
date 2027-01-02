// The pure rules of the call-subtitles page (specs/008-call-live-subtitles contracts/ipc.md
// "Window call-subtitles"; T-313 analysis: the rev rule and the clamp of a hand-edited style).
import type { SubtitleStyle, SubtitleView } from "./subtitlesApi";

/**
 * Whether `next` replaces the view `shown` (null: nothing shown yet): only a greater rev is
 * newer. The reply of `call_subtitles_state` and every `subtitles://view` event go through
 * here alike, so an older view that arrives late, by either road, changes nothing and is never
 * confirmed. A rev may jump (the shell skips the views it did not draw); it never goes back.
 */
export function newer(shown: SubtitleView | null, next: SubtitleView): boolean {
  return shown === null || next.rev > shown.rev;
}

const FONT_MIN = 12;
const FONT_MAX = 40;
const OPACITY_MIN = 20;
const OPACITY_MAX = 100;

/**
 * The style the page draws with: a new object with `fontPx` kept to 12..40 and `opacity`
 * (a percentage) kept to 20..100, `clickThrough` as is; the argument is not mutated.
 */
export function clampStyle(style: SubtitleStyle): SubtitleStyle {
  return {
    fontPx: Math.min(FONT_MAX, Math.max(FONT_MIN, style.fontPx)),
    opacity: Math.min(OPACITY_MAX, Math.max(OPACITY_MIN, style.opacity)),
    clickThrough: style.clickThrough,
  };
}
