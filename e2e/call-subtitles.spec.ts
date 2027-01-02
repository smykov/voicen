// T-313 red e2e: the call-subtitles page (specs/008-call-live-subtitles contracts/ipc.md
// "Window call-subtitles" and "Page"; FR-013, FR-014, FR-017; T-313 Acceptance 1 to 6) over the
// one IPC mock (e2e/support/tauriMock.ts). Every view is core's (e2e/fixtures/
// call-subtitles-wire.json, pinned by core's call_subtitles_wire.rs, `subtitlesWire(key)`); the
// one derived value is the default reply, `subtitlesNothingYet()` (a spread), never a
// hand-written wire. The window is run at its minimum size, 280 × 96.
//
// Locator contract this spec adds (T-313 Investigation "Design of option A"):
// - the route `/call-subtitles`, in the window labelled `call-subtitles`;
// - the page registers its `subtitles://view` listener first and only then invokes
//   `call_subtitles_state`; it invokes no settings command and listens to no `settings://changed`;
// - it shows the view with the highest rev it received, reply and events alike: an older rev, by
//   event or by a late reply, changes nothing and is never confirmed;
// - the lines are the `listitem`s of the element with test id `subtitles-lines`, the clipping
//   column, in the wire's order from top to bottom (newest at the bottom); each item holds its
//   track's label as its own text, `t("speaker.me")` for mic and `t("speaker.other")` for system,
//   in the view's language; a `line` entry holds its `text` as a text node (an element whose
//   text is exactly the wire text, with no element inside), never as HTML; `failed` and
//   `waiting` entries keep their place as labelled rows (what they say is T-321's);
// - the top strip, test id `subtitles-strip`, is the drag area: a primary-button press on it,
//   outside the "off" button, invokes `startDrag()`;
// - the "off" control is a <button> with test id `subtitles-off` named `t("subtitles.off")`; with
//   `style.clickThrough` it is disabled and the hint `t("subtitles.off_hint")` is visible;
// - eight resize handles with test ids `subtitles-resize-<direction>` (`north`, `northeast`,
//   `east`, `southeast`, `south`, `southwest`, `west`, `northwest`); a press on one invokes
//   `startResize` with the Tauri direction of that name (`North`, ...);
// - `call_subtitles_drawn { rev }` is invoked once per shown rev, after that rev's lines are in
//   the DOM; never for an ignored rev, never before the first view.
import { readFileSync } from "node:fs";
import type { Locator, Page } from "@playwright/test";
import { bootPage, expect, test } from "./support/boot";
import {
  calls,
  installTauriMock,
  listeners,
  releaseListen,
  releaseSubtitlesState,
  subtitlesRepliesAnswered,
  subtitlesView,
  subtitlesWire,
  SUBTITLES_VIEW_EVENT,
  type MockOptions,
  type SubtitleView,
} from "./support/tauriMock";

type Lang = "en" | "ru";
type Messages = Record<string, string>;
const CATALOG: Record<Lang, Messages> = {
  en: JSON.parse(readFileSync(new URL("../i18n/en.json", import.meta.url), "utf8")) as Messages,
  ru: JSON.parse(readFileSync(new URL("../i18n/ru.json", import.meta.url), "utf8")) as Messages,
};

/** The catalog text of `id` in `lang`; a missing text fails here. */
function msg(lang: Lang, id: string): string {
  const text = CATALOG[lang][id];
  if (typeof text !== "string" || text === "") throw new Error(`i18n/${lang}.json has no text for ${id}`);
  return text;
}

/** Collects uncaught page errors from before the first navigation. */
function pageErrors(page: Page): Error[] {
  const errors: Error[] = [];
  page.on("pageerror", (error) => errors.push(error));
  return errors;
}

/** The minimum size of the subtitles window (contracts/ipc.md; decisions #542). */
const WIDTH = 280;
const HEIGHT = 96;

test.use({ viewport: { width: WIDTH, height: HEIGHT } });

/**
 * Opens the subtitles window. The page has booted once it registered the view listener and
 * asked for the state (a fresh view shows no line, so the probe is the recorded IPC).
 */
async function openSubtitles(page: Page, options: MockOptions = {}): Promise<void> {
  await installTauriMock(page, { windowLabel: "call-subtitles", ...options });
  await bootPage(page, "/call-subtitles", async () => {
    const events = (await calls(page, "plugin:event|listen")).map((c) => (c.args as { event?: string }).event);
    return events.includes(SUBTITLES_VIEW_EVENT) && (await calls(page, "call_subtitles_state")).length > 0;
  });
}

/** Lets the page run every pending microtask and one task. */
async function settle(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        const channel = new MessageChannel();
        channel.port1.onmessage = () => resolve();
        channel.port2.postMessage(null);
      }),
  );
}

/** Waits `count` animation frames: any pending DOM update of the page has flushed. */
async function frames(page: Page, count = 2): Promise<void> {
  await page.evaluate(
    (n) =>
      new Promise<void>((resolve) => {
        let left = n;
        const step = () => {
          left -= 1;
          if (left <= 0) resolve();
          else requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
      }),
    count,
  );
}

const lines = (page: Page) => page.getByTestId("subtitles-lines");
const items = (page: Page) => lines(page).getByRole("listitem");
const strip = (page: Page) => page.getByTestId("subtitles-strip");
/** The "off" control: a button named `t("subtitles.off")`, with the test id. */
const offButton = (page: Page, lang: Lang = "en") =>
  page.getByRole("button", { name: msg(lang, "subtitles.off"), exact: true }).and(page.getByTestId("subtitles-off"));
const handle = (page: Page, direction: string) => page.getByTestId(`subtitles-resize-${direction}`);
const labelOf = (lang: Lang, track: string) => msg(lang, track === "mic" ? "speaker.me" : "speaker.other");
const drawnArgs = async (page: Page) => (await calls(page, "call_subtitles_drawn")).map((c) => c.args);
/** Every settings command the page invoked (the page reads none). */
const settingsCalls = async (page: Page) => (await calls(page)).filter((c) => c.cmd.startsWith("settings_"));

/** The text of entry `i` of `view`, which must be a line (a premise of the test). */
function lineText(view: SubtitleView, i: number): string {
  const entry = view.entries[i];
  if (entry === undefined || entry.kind !== "line") throw new Error(`premise: entry ${i} of the view is a line`);
  return entry.text;
}

/**
 * Asserts every item: its track's label (its first exact text: an item may hold the trailing
 * waiting marks, which carry their own) and, for a line, its text as its own exact text.
 */
async function expectItemsAsWire(page: Page, view: SubtitleView, lang: Lang): Promise<void> {
  const list = items(page);
  await expect(list).toHaveCount(view.entries.length);
  for (const [i, entry] of view.entries.entries()) {
    const item = list.nth(i);
    await expect(item.getByText(labelOf(lang, entry.track), { exact: true }).first()).toBeVisible();
    if (entry.kind === "line") await expect(item.getByText(entry.text, { exact: true })).toBeVisible();
  }
}

interface Box {
  top: number;
  bottom: number;
  left: number;
  right: number;
  width: number;
  height: number;
}

async function box(locator: Locator): Promise<Box> {
  return locator.evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width, height: r.height };
  });
}

/** The line boxes of the element's text (a Range over its contents): one or more per row. */
function textRows(locator: Locator): Promise<{ top: number; bottom: number }[]> {
  return locator.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    return [...range.getClientRects()].map((r) => ({ top: r.top, bottom: r.bottom }));
  });
}

/** Rows: line boxes whose tops lie within 8 px of the previous one are the same row. */
function rowCount(rows: { top: number }[]): number {
  let count = 0;
  let last = Number.NaN;
  for (const top of rows.map((r) => r.top).sort((a, b) => a - b)) {
    if (Number.isNaN(last) || top - last > 8) count += 1;
    last = top;
  }
  return count;
}

/**
 * The column on screen at the minimum size: inside the viewport, not scrolling sideways (the
 * unbroken word wraps). Returns the column's box.
 */
async function expectColumnOnScreen(page: Page): Promise<Box> {
  const container = await box(lines(page));
  expect(container.left).toBeGreaterThanOrEqual(-0.5);
  expect(container.right).toBeLessThanOrEqual(WIDTH + 0.5);
  expect(container.top).toBeGreaterThanOrEqual(-0.5);
  expect(container.bottom).toBeLessThanOrEqual(HEIGHT + 0.5);
  const scroll = await lines(page).evaluate((el) => ({ scrollWidth: el.scrollWidth, clientWidth: el.clientWidth }));
  expect(scroll.scrollWidth).toBeLessThanOrEqual(scroll.clientWidth);
  return container;
}

/** The item boxes lie one under the other, in the wire's order (the newest at the bottom). */
function expectStackedTopToBottom(boxes: Box[]): void {
  for (let i = 1; i < boxes.length; i += 1) {
    expect(boxes[i].top).toBeGreaterThanOrEqual(boxes[i - 1].bottom - 0.5);
  }
}

/** The newest line lies whole inside the column, below the strip, and on screen. */
async function expectNewestWhole(page: Page, newest: Locator, container: Box): Promise<void> {
  const stripBox = await box(strip(page));
  const newestBox = await box(newest);
  const rows = await textRows(newest);
  expect(newestBox.top).toBeGreaterThanOrEqual(Math.max(container.top, stripBox.bottom) - 0.5);
  expect(newestBox.bottom).toBeLessThanOrEqual(container.bottom + 0.5);
  expect(newestBox.right).toBeLessThanOrEqual(container.right + 0.5);
  expect(rows.length).toBeGreaterThan(0);
  expect(Math.min(...rows.map((r) => r.top))).toBeGreaterThanOrEqual(Math.max(container.top, stripBox.bottom) - 0.5);
  expect(Math.max(...rows.map((r) => r.bottom))).toBeLessThanOrEqual(container.bottom + 0.5);
}

/** From now on, record the DOM's text at each `call_subtitles_drawn` the page invokes. */
async function recordDrawnWithDom(page: Page): Promise<void> {
  await page.evaluate(() => {
    const w = window as unknown as {
      __drawnSeen: { rev: number; text: string }[];
      __TAURI_INTERNALS__: { invoke: (...args: unknown[]) => Promise<unknown> };
    };
    w.__drawnSeen = [];
    const original = w.__TAURI_INTERNALS__.invoke.bind(w.__TAURI_INTERNALS__);
    w.__TAURI_INTERNALS__.invoke = (...args: unknown[]) => {
      if (args[0] === "call_subtitles_drawn") {
        w.__drawnSeen.push({ rev: (args[1] as { rev: number }).rev, text: document.body.textContent ?? "" });
      }
      return original(...args);
    };
  });
}

const drawnSeen = (page: Page) =>
  page.evaluate(() => (window as unknown as { __drawnSeen: { rev: number; text: string }[] }).__drawnSeen);

const DIRECTIONS: [string, string][] = [
  ["north", "North"],
  ["northeast", "NorthEast"],
  ["east", "East"],
  ["southeast", "SouthEast"],
  ["south", "South"],
  ["southwest", "SouthWest"],
  ["west", "West"],
  ["northwest", "NorthWest"],
];

test.describe("call subtitles: lines and labels (Acceptance 1)", () => {
  test("each line shows its track's label, Me / Other party, and its text; the wire's order", async ({ page }) => {
    const view = subtitlesWire("lines_en");
    await openSubtitles(page, { subtitlesState: view });
    await expectItemsAsWire(page, view, "en");
    // The order is the wire's, top to bottom: the last line is the newest, at the bottom.
    const boxes = await Promise.all([0, 1, 2, 3].map((i) => box(items(page).nth(i))));
    expectStackedTopToBottom(boxes);
  });

  test("the labels follow the view's language: Я / Собеседник (Acceptance 1, ru)", async ({ page }) => {
    const view = subtitlesWire("lines_ru");
    await openSubtitles(page, { subtitlesState: view });
    await expectItemsAsWire(page, view, "ru");
    await expect(lines(page).getByText("Me", { exact: true })).toHaveCount(0);
    await expect(lines(page).getByText("Other party", { exact: true })).toHaveCount(0);
    await expect(lines(page).getByText("Я", { exact: true }).first()).toBeVisible();
    await expect(lines(page).getByText("Собеседник", { exact: true }).first()).toBeVisible();
  });

  test("the wire's order is kept though the ids run 3, 2, 1 (never sorted by id)", async ({ page }) => {
    const view = subtitlesWire("ids_unsorted");
    await openSubtitles(page, { subtitlesState: view });
    await expectItemsAsWire(page, view, "en");
    await expect(items(page).nth(0)).toContainText("First in order");
    await expect(items(page).nth(1)).toContainText("Second in order");
    await expect(items(page).nth(2)).toContainText("Third in order");
  });

  test("failed and waiting entries keep their place as labelled rows, in the wire's order", async ({ page }) => {
    const view = subtitlesWire("kinds_en");
    await openSubtitles(page, { subtitlesState: view });
    await expectItemsAsWire(page, view, "en");
    // The lines are still shown as text, at their place.
    await expect(items(page).nth(0).getByText("Hello there", { exact: true })).toBeVisible();
    await expect(items(page).nth(1).getByText("Hi, good to hear you", { exact: true })).toBeVisible();
  });
});

test.describe("call subtitles: failure branches of the page", () => {
  test("failure branch: text is never rendered as HTML (Acceptance 3)", async ({ page }) => {
    const view = subtitlesWire("html_like");
    await openSubtitles(page, { subtitlesState: view });
    for (const entry of view.entries) {
      if (entry.kind !== "line") throw new Error("premise: html_like holds lines only");
      const shown = lines(page).getByText(entry.text, { exact: true });
      await expect(shown).toBeVisible();
      // A text node: no element inside it.
      await expect(shown.locator("*")).toHaveCount(0);
    }
    await expect(lines(page).locator("img, script, iframe, object, embed")).toHaveCount(0);
    await expect(lines(page).locator("b, em")).toHaveCount(0);
    const xss = await page.evaluate(() => (window as unknown as { __subtitlesXss?: unknown }).__subtitlesXss);
    expect(xss).toBeUndefined();
  });

  test("failure branch: an older rev that arrives as an event is ignored (Acceptance 2)", async ({ page }) => {
    const newest = subtitlesWire("seq_newest");
    await openSubtitles(page, { subtitlesState: newest });
    await expectItemsAsWire(page, newest, "en");
    await expect.poll(() => drawnArgs(page)).toEqual([{ rev: newest.rev }]);

    await subtitlesView(page, subtitlesWire("seq_older"));
    await frames(page, 3);
    // Nothing moved: the newest lines are still the shown ones, and nothing was confirmed.
    await expectItemsAsWire(page, newest, "en");
    expect(await drawnArgs(page)).toEqual([{ rev: newest.rev }]);
  });

  test("failure branch: an older rev in a held call_subtitles_state reply is ignored (Acceptance 2)", async ({ page }) => {
    const newest = subtitlesWire("seq_newest");
    await openSubtitles(page, { subtitlesState: subtitlesWire("seq_oldest"), holdSubtitlesState: true });
    // Nothing is shown before the first view, and nothing confirmed.
    await settle(page);
    await expect(items(page)).toHaveCount(0);
    expect(await drawnArgs(page)).toEqual([]);

    await subtitlesView(page, newest);
    await expectItemsAsWire(page, newest, "en");
    await expect.poll(() => drawnArgs(page)).toEqual([{ rev: newest.rev }]);

    // The reply (rev 2) arrives now: it changes nothing and is never confirmed.
    await releaseSubtitlesState(page);
    await expect.poll(() => subtitlesRepliesAnswered(page)).toBe(1);
    await frames(page, 3);
    await expectItemsAsWire(page, newest, "en");
    expect(await drawnArgs(page)).toEqual([{ rev: newest.rev }]);
  });
});

test.describe("call subtitles: layout at the minimum size, 280 × 96 (Acceptance 4)", () => {
  test("overflow: the newest line is whole and clear of the strip, the oldest rows go first, nothing scrolls sideways", async ({
    page,
  }) => {
    const view = subtitlesWire("overflow");
    await openSubtitles(page, { subtitlesState: view });
    await expect(items(page)).toHaveCount(4);
    const container = await expectColumnOnScreen(page);
    const boxes = await Promise.all([0, 1, 2, 3].map((i) => box(items(page).nth(i))));
    expectStackedTopToBottom(boxes);
    const newestText = items(page).nth(3).getByText(lineText(view, 3), { exact: true });
    // Premise, measured: the four lines overflow the column and the newest wraps onto two rows.
    expect(boxes.reduce((sum, b) => sum + b.height, 0)).toBeGreaterThan(container.height);
    expect(rowCount(await textRows(newestText))).toBeGreaterThanOrEqual(2);
    await expectNewestWhole(page, items(page).nth(3), container);
    // The oldest rows are hidden first: the first line starts above the column.
    expect(boxes[0]?.top).toBeLessThan(container.top - 0.5);
  });

  test("overflow with waiting marks: the newest line stays whole, its marks are not hidden before it", async ({ page }) => {
    const view = subtitlesWire("overflow_waiting");
    await openSubtitles(page, { subtitlesState: view });
    await expect(items(page)).toHaveCount(6);
    const container = await expectColumnOnScreen(page);
    const boxes = await Promise.all([0, 1, 2, 3, 4, 5].map((i) => box(items(page).nth(i))));
    expectStackedTopToBottom(boxes.slice(0, 4));
    expect(boxes.slice(0, 4).reduce((sum, b) => sum + b.height, 0)).toBeGreaterThan(container.height);
    await expectNewestWhole(page, items(page).nth(3), container);
    // The marks after the newest line are on screen, inside the column, and none of them is
    // hidden before the line (each lies at or below the line's bottom).
    for (const i of [4, 5]) {
      const b = boxes[i];
      if (b === undefined) throw new Error("premise: six items");
      expect(b.top).toBeGreaterThanOrEqual(container.top - 0.5);
      expect(b.bottom).toBeLessThanOrEqual(container.bottom + 0.5);
      expect(b.right).toBeLessThanOrEqual(container.right + 0.5);
      expect(b.bottom).toBeGreaterThanOrEqual((boxes[3]?.bottom ?? 0) - 0.5);
    }
    expect(boxes[0]?.top).toBeLessThan(container.top - 0.5);
  });

  test("a newest phrase too long by itself: its end stays visible, its first rows go (decisions #542)", async ({ page }) => {
    const view = subtitlesWire("overflow_newest_too_long");
    await openSubtitles(page, { subtitlesState: view });
    await expect(items(page)).toHaveCount(3);
    const container = await expectColumnOnScreen(page);
    const boxes = await Promise.all([0, 1, 2].map((i) => box(items(page).nth(i))));
    const newestText = items(page).nth(2).getByText(lineText(view, 2), { exact: true });
    const rows = await textRows(newestText);
    // Premise, measured: the newest phrase alone is taller than the column.
    expect(boxes[2]?.height).toBeGreaterThan(container.height);
    expect(rowCount(rows)).toBeGreaterThanOrEqual(2);
    // Its end is on screen, at the bottom of the column, clear of the strip.
    const stripBox = await box(strip(page));
    const lastBottom = Math.max(...rows.map((r) => r.bottom));
    const lastTop = Math.min(...rows.filter((r) => r.bottom === lastBottom).map((r) => r.top));
    expect(lastBottom).toBeLessThanOrEqual(container.bottom + 0.5);
    expect(lastTop).toBeGreaterThanOrEqual(Math.max(container.top, stripBox.bottom) - 0.5);
    // Its first rows go first: the phrase starts above the column, and the older lines are gone.
    expect(Math.min(...rows.map((r) => r.top))).toBeLessThan(container.top - 0.5);
    expect(boxes[1]?.bottom).toBeLessThanOrEqual(container.top + 0.5);
  });
});

test.describe("call subtitles: the controls call their commands (Acceptance 5)", () => {
  test("the off button invokes call_subtitles_off, nothing else", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("lines_en") });
    const off = offButton(page);
    await expect(off).toBeVisible();
    await expect(off).toBeEnabled();
    expect(await calls(page, "call_subtitles_off")).toEqual([]);
    await off.click();
    await expect.poll(async () => (await calls(page, "call_subtitles_off")).map((c) => c.args)).toEqual([{}]);
    // The button is not the drag area.
    expect(await calls(page, "plugin:window|start_dragging")).toEqual([]);
    expect(await calls(page, "plugin:window|start_resize_dragging")).toEqual([]);
  });

  test("failure branch: with style.clickThrough the off control is inactive and the tray hint shows", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("click_through") });
    const off = offButton(page);
    await expect(off).toBeDisabled();
    await expect(page.getByText(msg("en", "subtitles.off_hint"))).toBeVisible();
    await off.click({ force: true });
    await settle(page);
    expect(await calls(page, "call_subtitles_off")).toEqual([]);
    expect(await calls(page, "plugin:window|start_dragging")).toEqual([]);
  });

  test("a press on the strip, outside the button, invokes start_dragging for this window", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("lines_en") });
    const s = await box(strip(page));
    const b = await box(offButton(page));
    // A point of the strip away from the button and from the top resize handle.
    const buttonOnLeft = b.left + b.width / 2 < s.left + s.width / 2;
    await strip(page).click({ position: { x: buttonOnLeft ? s.width * 0.75 : s.width * 0.25, y: s.height - 3 } });
    await expect.poll(async () => (await calls(page, "plugin:window|start_dragging")).map((c) => c.args)).toEqual([
      { label: "call-subtitles" },
    ]);
    expect(await calls(page, "call_subtitles_off")).toEqual([]);
    expect(await calls(page, "plugin:window|start_resize_dragging")).toEqual([]);
  });

  test("each of the eight resize handles invokes start_resize_dragging with its own direction", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("lines_en") });
    for (const [id] of DIRECTIONS) {
      await handle(page, id).click();
    }
    await expect.poll(async () => (await calls(page, "plugin:window|start_resize_dragging")).length).toBe(8);
    expect((await calls(page, "plugin:window|start_resize_dragging")).map((c) => c.args)).toEqual(
      DIRECTIONS.map(([, direction]) => ({ label: "call-subtitles", value: direction })),
    );
    expect(await calls(page, "plugin:window|start_dragging")).toEqual([]);
    expect(await calls(page, "call_subtitles_off")).toEqual([]);
  });
});

test.describe("call subtitles: call_subtitles_drawn (Acceptance 6)", () => {
  test("one call_subtitles_drawn per shown rev, made after that rev's lines are in the DOM", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("seq_oldest") });
    await expect(items(page)).toHaveCount(1);
    await expect.poll(() => drawnArgs(page)).toEqual([{ rev: 2 }]);
    await recordDrawnWithDom(page);

    await subtitlesView(page, subtitlesWire("seq_older"));
    await expect.poll(() => drawnSeen(page)).toEqual([{ rev: 3, text: expect.stringContaining("Second line, from the other party") }]);
    await subtitlesView(page, subtitlesWire("seq_newest"));
    await expect.poll(() => drawnSeen(page)).toEqual([
      { rev: 3, text: expect.stringContaining("Second line, from the other party") },
      { rev: 4, text: expect.stringContaining("Third line, the newest one") },
    ]);
    // Exactly one per shown rev.
    expect(await drawnArgs(page)).toEqual([{ rev: 2 }, { rev: 3 }, { rev: 4 }]);
  });

  test("none before the first view, none for an ignored rev", async ({ page }) => {
    const newest = subtitlesWire("seq_newest");
    await openSubtitles(page, { holdSubtitlesState: true });
    await settle(page);
    await frames(page, 3);
    expect(await drawnArgs(page)).toEqual([]);

    await subtitlesView(page, newest);
    await expect(items(page)).toHaveCount(3);
    await expect.poll(() => drawnArgs(page)).toEqual([{ rev: 4 }]);
    await subtitlesView(page, subtitlesWire("seq_older"));
    await releaseSubtitlesState(page);
    await expect.poll(() => subtitlesRepliesAnswered(page)).toBe(1);
    await frames(page, 3);
    expect(await drawnArgs(page)).toEqual([{ rev: 4 }]);
  });
});

test.describe("call subtitles: language, i18n, boot (design rules)", () => {
  test("the page's language follows view.lang, with no settings read", async ({ page }) => {
    await openSubtitles(page, { subtitlesState: subtitlesWire("lines_en") });
    await expect(lines(page).getByText("Me", { exact: true }).first()).toBeVisible();
    await expect(offButton(page, "en")).toBeVisible();

    await subtitlesView(page, subtitlesWire("lines_ru"));
    await expect(lines(page).getByText("Я", { exact: true }).first()).toBeVisible();
    await expect(lines(page).getByText("Собеседник", { exact: true }).first()).toBeVisible();
    await expect(offButton(page, "ru")).toBeVisible();
    await expect(offButton(page, "en")).toHaveCount(0);
    await expect(lines(page).getByText("Me", { exact: true })).toHaveCount(0);

    // And back, with the next view's language.
    await subtitlesView(page, subtitlesWire("overflow_waiting"));
    await expect(lines(page).getByText("Me", { exact: true }).first()).toBeVisible();
    await expect(offButton(page, "en")).toBeVisible();
    expect(await settingsCalls(page)).toEqual([]);
    expect(await listeners(page, "settings://changed")).toBe(0);
  });

  test.describe("browser language ru-RU", () => {
    test.use({ locale: "ru-RU" });
    test("an English view shows English texts (the browser language is not read)", async ({ page }) => {
      const view = subtitlesWire("lines_en");
      await openSubtitles(page, { subtitlesState: view });
      await expectItemsAsWire(page, view, "en");
      await expect(offButton(page, "en")).toBeVisible();
    });
  });

  test("the i18n ids subtitles.off and subtitles.off_hint have a text in both catalogs (Acceptance 6)", () => {
    for (const lang of ["en", "ru"] as const) {
      for (const id of ["subtitles.off", "subtitles.off_hint"]) {
        expect(typeof CATALOG[lang][id] === "string" && CATALOG[lang][id]?.trim() !== "", `i18n/${lang}.json: ${id}`).toBe(true);
      }
    }
  });

  test("the subtitles://view listener is registered before call_subtitles_state is invoked", async ({ page }) => {
    await installTauriMock(page, { windowLabel: "call-subtitles", holdListen: [SUBTITLES_VIEW_EVENT] });
    await bootPage(page, "/call-subtitles", async () => (await calls(page, "plugin:event|listen")).length > 0);
    // The listen is still in flight: no handler is registered, so the state was not asked for.
    await settle(page);
    expect(await listeners(page, SUBTITLES_VIEW_EVENT)).toBe(0);
    expect(await calls(page, "call_subtitles_state")).toEqual([]);
    expect(await drawnArgs(page)).toEqual([]);
    await releaseListen(page);
    await expect.poll(async () => (await calls(page, "call_subtitles_state")).length).toBe(1);
  });

  test("failure branch: a rejected call_subtitles_state reply shows nothing, no page error; later events still show", async ({
    page,
  }) => {
    const errors = pageErrors(page);
    await openSubtitles(page, { subtitlesState: { reject: "shell refused (fake)" } });
    await expect.poll(() => subtitlesRepliesAnswered(page)).toBe(1);
    await settle(page);
    await expect(items(page)).toHaveCount(0);
    expect(await drawnArgs(page)).toEqual([]);
    await subtitlesView(page, subtitlesWire("lines_en"));
    await expectItemsAsWire(page, subtitlesWire("lines_en"), "en");
    expect(errors.map((e) => e.message)).toEqual([]);
  });

  test("failure branch: a refused subtitles://view listen shows nothing, no page error", async ({ page }) => {
    const errors = pageErrors(page);
    await installTauriMock(page, { windowLabel: "call-subtitles", rejectListen: [SUBTITLES_VIEW_EVENT] });
    await bootPage(page, "/call-subtitles", async () => (await calls(page, "plugin:event|listen")).length > 0);
    await settle(page);
    await frames(page, 3);
    await expect(items(page)).toHaveCount(0);
    expect(await drawnArgs(page)).toEqual([]);
    expect(errors.map((e) => e.message)).toEqual([]);
  });

  test("failure branch: a webview that loads late keeps the event it got before the reply (a newer rev)", async ({ page }) => {
    const ru = subtitlesWire("lines_ru");
    await openSubtitles(page, { subtitlesState: subtitlesWire("lines_en"), holdSubtitlesState: true });
    await subtitlesView(page, ru);
    await expectItemsAsWire(page, ru, "ru");
    await releaseSubtitlesState(page);
    await expect.poll(() => subtitlesRepliesAnswered(page)).toBe(1);
    await frames(page, 3);
    await expect(lines(page).getByText("Me", { exact: true })).toHaveCount(0);
    await expect(lines(page).getByText("Я", { exact: true }).first()).toBeVisible();
    expect(await drawnArgs(page)).toEqual([{ rev: 6 }]);
  });
});
