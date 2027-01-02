// T-313 red tests: the pure rules of the call-subtitles page (specs/008-call-live-subtitles
// contracts/ipc.md "Window call-subtitles"; T-313 analysis invariants: the rev rule and the
// clamp of a hand-edited style).
//
// Export contract of src/lib/callSubtitles/view.ts (the developer implements against it):
//   newer(shown: SubtitleView | null, next: SubtitleView): boolean
//       true iff nothing is shown yet or next.rev is greater than shown.rev. A lower or an equal
//       rev is false: never "last received wins", never ">=". A rev may jump (the shell skips
//       views it did not draw): only "greater than" counts.
//   clampStyle(style: SubtitleStyle): SubtitleStyle
//       a new object: fontPx kept to 12..40, opacity (a percentage, not 0..1) kept to 20..100,
//       clickThrough as is; the argument is not mutated.
// Data: core's own wire (e2e/fixtures/call-subtitles-wire.json).
import { describe, expect, it } from "vitest";
import wire from "../../../e2e/fixtures/call-subtitles-wire.json";
import type { SubtitleStyle, SubtitleView } from "./subtitlesApi";

const { clampStyle, newer } = await import("./view");

const fixture = wire as unknown as Record<string, SubtitleView>;
const view = (key: string): SubtitleView => structuredClone(fixture[key]) as SubtitleView;

describe("newer(shown, next): the rev rule", () => {
  // Premise the cases lean on: the sequence's revs strictly grow, and the other keys differ.
  it("premise: seq_oldest < seq_older < seq_newest < kinds_en, and lines_ru is newer than lines_en", () => {
    expect(view("seq_oldest").rev).toBeLessThan(view("seq_older").rev);
    expect(view("seq_older").rev).toBeLessThan(view("seq_newest").rev);
    expect(view("seq_newest").rev).toBeLessThan(view("kinds_en").rev);
    expect(view("lines_en").rev).toBeLessThan(view("lines_ru").rev);
    expect(view("kinds_en").rev).toBeGreaterThan(view("overflow").rev);
  });

  it("nothing shown yet: the first view is newer, whatever its rev", () => {
    expect(newer(null, view("seq_oldest"))).toBe(true);
    expect(newer(null, view("seq_newest"))).toBe(true);
  });

  it("a higher rev is newer", () => {
    expect(newer(view("seq_oldest"), view("seq_older"))).toBe(true);
    expect(newer(view("seq_older"), view("seq_newest"))).toBe(true);
    expect(newer(view("lines_en"), view("lines_ru"))).toBe(true);
  });

  it("a jumping rev is newer (the shell skips the views it did not draw)", () => {
    expect(newer(view("seq_newest"), view("kinds_en"))).toBe(true);
    expect(newer(view("seq_oldest"), view("warnings_ru"))).toBe(true);
  });

  it("an equal rev is not newer, whichever view carries it", () => {
    const shown = view("lines_en");
    expect(newer(shown, shown)).toBe(false);
    expect(newer(shown, structuredClone(shown))).toBe(false);
    // The same rev with other content is not a newer view either.
    expect(newer(shown, { ...view("lines_ru"), rev: shown.rev })).toBe(false);
  });

  it("a lower rev is ignored, by however much, and whatever it carries", () => {
    expect(newer(view("seq_newest"), view("seq_older"))).toBe(false);
    expect(newer(view("seq_newest"), view("seq_oldest"))).toBe(false);
    expect(newer(view("lines_ru"), view("lines_en"))).toBe(false);
    expect(newer(view("kinds_en"), view("overflow"))).toBe(false);
    expect(newer(view("lines_en"), view("ids_unsorted"))).toBe(false);
    expect(newer(view("warnings_ru"), view("html_like"))).toBe(false);
  });
});

describe("clampStyle: a hand-edited style is kept to the product range", () => {
  const style = (patch: Partial<SubtitleStyle>): SubtitleStyle => ({ ...view("lines_en").style, ...patch });

  it("fontPx is kept to 12..40", () => {
    expect(clampStyle(style({ fontPx: 5 })).fontPx).toBe(12);
    expect(clampStyle(style({ fontPx: 12 })).fontPx).toBe(12);
    expect(clampStyle(style({ fontPx: 18 })).fontPx).toBe(18);
    expect(clampStyle(style({ fontPx: 40 })).fontPx).toBe(40);
    expect(clampStyle(style({ fontPx: 41 })).fontPx).toBe(40);
    expect(clampStyle(style({ fontPx: 400 })).fontPx).toBe(40);
  });

  it("opacity, a percentage, is kept to 20..100 (0.8 is not 80 %)", () => {
    expect(clampStyle(style({ opacity: 0 })).opacity).toBe(20);
    expect(clampStyle(style({ opacity: 0.8 })).opacity).toBe(20);
    expect(clampStyle(style({ opacity: 19 })).opacity).toBe(20);
    expect(clampStyle(style({ opacity: 20 })).opacity).toBe(20);
    expect(clampStyle(style({ opacity: 80 })).opacity).toBe(80);
    expect(clampStyle(style({ opacity: 100 })).opacity).toBe(100);
    expect(clampStyle(style({ opacity: 101 })).opacity).toBe(100);
    expect(clampStyle(style({ opacity: 255 })).opacity).toBe(100);
  });

  it("a style in range comes back equal in a new object, clickThrough as is, the argument untouched", () => {
    const on = style({ clickThrough: true });
    expect(clampStyle(on)).toEqual(on);
    expect(clampStyle(on)).not.toBe(on);
    const off = style({ fontPx: 60, opacity: 10, clickThrough: true });
    const before = structuredClone(off);
    expect(clampStyle(off)).toEqual({ ...off, fontPx: 40, opacity: 20 });
    expect(off).toEqual(before);
  });
});
