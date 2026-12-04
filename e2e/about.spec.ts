// T-023 red e2e: the About dialog of the settings window (FR-18; spec 006 US1, FR-002,
// Clarification Q1; contracts/ipc.md "About"). Runs over the one IPC mock
// (e2e/support/tauriMock.ts); the locator contract of e2e/settings-first-run.spec.ts
// applies (tab-<tab> test ids, data-field controls).
//
// Locator contract this spec adds (T-023 analysis, option A):
// - the General tab has a button named `about.button` ("About Voicen"); no other tab has it;
// - it opens a modal `role="dialog"` (a native <dialog>) named by its title `about.title`
//   ("About Voicen"), showing `Voicen <version> (<commit>)` (app.build_info, through
//   formatBuildInfo), "MIT License" (`about.license`) and a Close button (`about.close`);
// - get_build_info is called once per opening, never before the first one; while a
//   rejection is the answer the dialog shows `role="alert"` with exactly
//   `about.build_info_error` ("Cannot read build info"): no version text, no rejection text;
// - while the opening's get_build_info is pending the dialog shows no version line and no
//   alert (never a value from an earlier opening), and an earlier opening's answer that
//   arrives after a reopen is dropped;
// - Esc and Close close it and return focus to the opener;
// - (T-238) it holds three more buttons, named `about.project_page` ("Project page"),
//   `about.third_party` ("Third-party licenses") and `about.open_logs` ("Open logs folder"),
//   each invoking exactly its command (open_project_page / open_third_party_notices /
//   open_logs_folder) with no arguments; a rejection shows ONE role="alert" in the dialog,
//   t(error id of that button, {reason: t(reason id)}) with the reason narrowed to the
//   button's closed set (anything else -> that set's `.other`, never the rejection text);
//   a later open's success clears it, a later failure replaces it, an answer of an earlier
//   open or opening is dropped, reopening starts with none; the build-info alert is separate;
// - the discard prompt wins: a close request with a dirty draft closes About first.
import { readFileSync } from "node:fs";
import type { Locator, Page } from "@playwright/test";
import { bootPage, expect, test } from "./support/boot";
import {
  calls,
  emit,
  firstRunView,
  holdBuildInfo,
  holdOpenCommand,
  installTauriMock,
  listeners,
  releaseBuildInfo,
  releaseOpenCommand,
  requestClose,
  setBuildInfo,
  setOpenCommand,
  type OpenCommand,
  type MockOptions,
  type SettingsView,
} from "./support/tauriMock";
import { expectNoModalBehindPrompt } from "./support/modals";

const RU = JSON.parse(readFileSync(new URL("../i18n/ru.json", import.meta.url), "utf8")) as Record<string, string>;
const EN = JSON.parse(readFileSync(new URL("../i18n/en.json", import.meta.url), "utf8")) as Record<string, string>;

/** The Russian catalog text of `id`; a missing or empty text fails here, by name. */
function ru(id: string): string {
  const text = RU[id];
  if (typeof text !== "string" || text === "") throw new Error(`i18n/ru.json has no text for ${id}`);
  return text;
}

// English texts as contracts/ipc.md names them (spec 006 "Message catalog entries").
const ABOUT = "About Voicen";
const LICENSE = "MIT License";
const ERROR = "Cannot read build info";
const OK = { version: "0.1.0", commit: "abc1234" };
const LINE = "Voicen 0.1.0 (abc1234)";
const REJECTION = "ipc down";

function field(page: Page, id: string) {
  return page.locator(`[data-field="${id}"]`);
}

function tab(page: Page, name: string) {
  return page.getByTestId(`tab-${name}`);
}

function aboutButton(page: Page, name = ABOUT): Locator {
  return page.getByRole("button", { name, exact: true });
}

function aboutDialog(page: Page, name = ABOUT): Locator {
  return page.getByRole("dialog", { name, exact: true });
}

/** Collects uncaught page errors from before the first navigation. */
function pageErrors(page: Page): Error[] {
  const errors: Error[] = [];
  page.on("pageerror", (error) => errors.push(error));
  return errors;
}

/** Two animation frames: pending Svelte updates and effects have run (for "nothing happened" checks). */
async function settle(page: Page): Promise<void> {
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  );
}

async function buildInfoCalls(page: Page): Promise<number> {
  return (await calls(page, "get_build_info")).length;
}

/** Opens /settings with `options`, then the General tab. */
async function openGeneral(
  page: Page,
  options: Omit<MockOptions, "view"> = {},
  view: SettingsView = firstRunView(),
): Promise<void> {
  await installTauriMock(page, { ...options, view });
  await bootPage(page, "/settings", page.getByRole("tab", { selected: true }));
  await tab(page, "general").click();
  await expect(tab(page, "general")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "general.ui_language")).toBeVisible();
}

/** True when the focused element is inside `dialog`. */
async function focusInside(dialog: Locator): Promise<boolean> {
  return dialog.evaluate((el) => el.contains(document.activeElement));
}

// (1) ------------------------------------------------------------------------------

test("the General tab's About Voicen button opens a dialog with the version line and MIT License, calling get_build_info only on opening", async ({ page }) => {
  const errors = pageErrors(page);
  await installTauriMock(page, { buildInfo: OK });
  await bootPage(page, "/settings", page.getByRole("tab", { selected: true }));
  // Not on the other tabs (Clarification Q1: the General tab).
  await expect(tab(page, "engine")).toHaveAttribute("aria-selected", "true");
  await expect(aboutButton(page)).toHaveCount(0);

  await tab(page, "general").click();
  await expect(aboutButton(page)).toBeVisible();
  await settle(page);
  expect(await buildInfoCalls(page)).toBe(0);
  await expect(aboutDialog(page)).toHaveCount(0);

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await expect(dialog.getByText(LICENSE, { exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Close", exact: true })).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await settle(page);
  expect(await buildInfoCalls(page)).toBe(1);
  expect(await calls(page, "settings_save")).toEqual([]);
  expect(errors).toEqual([]);
});

// (2) ------------------------------------------------------------------------------

test("failure branch: get_build_info rejects -> the dialog shows the alert Cannot read build info, no version text and no rejection text", async ({ page }) => {
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: { reject: REJECTION } });

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveText(ERROR);
  await expect(dialog).not.toContainText("Voicen 0.");
  await expect(dialog).not.toContainText(REJECTION);
  // The rest of the dialog is still there.
  await expect(dialog.getByText(LICENSE, { exact: true })).toBeVisible();
  // The rejection text appears nowhere on the page (settings-ui U2).
  await expect(page.locator("body")).not.toContainText(REJECTION);
  expect(await buildInfoCalls(page)).toBe(1);
  expect(errors).toEqual([]);
});

// (3) ------------------------------------------------------------------------------

test("no stale value: open (ok), close, the IPC fails, reopen -> the alert shows and the old version line is gone", async ({ page }) => {
  await openGeneral(page, { buildInfo: OK });

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  await setBuildInfo(page, { reject: REJECTION });
  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveText(ERROR);
  await expect(dialog).not.toContainText(LINE);
  await expect(dialog).not.toContainText(REJECTION);
  expect(await buildInfoCalls(page)).toBe(2);
});

test("no stale error: open (IPC fails), close, the IPC recovers, reopen -> the new version line and no alert", async ({ page }) => {
  await openGeneral(page, { buildInfo: { reject: REJECTION } });

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByRole("alert")).toHaveText(ERROR);
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  // A different value than any earlier answer, so a cached line cannot pass.
  await setBuildInfo(page, { version: "0.2.0", commit: "def5678" });
  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText("Voicen 0.2.0 (def5678)", { exact: true })).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog).not.toContainText(ERROR);
  expect(await buildInfoCalls(page)).toBe(2);
});

// (4) ------------------------------------------------------------------------------

test("keyboard: Tab reaches the button, Enter opens with focus inside, Esc closes and returns focus; Close by Enter does the same", async ({ page }) => {
  await openGeneral(page, { buildInfo: OK });
  const button = aboutButton(page);
  await expect(button).toBeVisible();

  // Tab from the General tab itself until the button has focus (bounded).
  await tab(page, "general").focus();
  let reached = false;
  for (let i = 0; i < 40 && !reached; i++) {
    await page.keyboard.press("Tab");
    reached = await button.evaluate((el) => el === document.activeElement);
  }
  expect(reached, "Tab reaches the About Voicen button").toBe(true);

  await page.keyboard.press("Enter");
  const dialog = aboutDialog(page);
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await expect.poll(() => focusInside(dialog), { message: "focus moves into the dialog" }).toBe(true);

  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(button).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(dialog).toBeVisible();
  const close = dialog.getByRole("button", { name: "Close", exact: true });
  await close.focus();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(button).toBeFocused();
  expect(await buildInfoCalls(page)).toBe(2);
});

// (4b) T-095 -------------------------------------------------------------------------
// Chromium hides a <dialog> and refocuses the opener synchronously on a native close
// (Esc, dialog.close()), but dispatches `close` at the next rendering step. A press of
// the About button in that gap must still show the dialog, and the late `close` of the
// earlier showing must not close (or mark closed) the new one.

/** True when the native <dialog> behind `dialog` is open (its `open` attribute). */
async function nativeOpen(page: Page): Promise<boolean> {
  return page.evaluate(() => document.querySelector<HTMLDialogElement>("dialog.about-dialog")?.open ?? false);
}

test("T-095: the dialog is closed natively and the About button is pressed before the close event fires -> the dialog shows again with the version line, get_build_info called 2 times, and the late close event does not close it", async ({ page }) => {
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: OK });
  const button = aboutButton(page);
  await button.click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  expect(await buildInfoCalls(page)).toBe(1);

  // One evaluate: the native close (the Esc path, `close` queued to the next frame), then
  // the button press, with no frame between them.
  const dialogHandle = await dialog.elementHandle();
  const buttonHandle = await button.elementHandle();
  await page.evaluate(
    ([d, b]) => {
      (d as HTMLDialogElement).close();
      (b as HTMLButtonElement).click();
    },
    [dialogHandle, buttonHandle] as const,
  );

  await expect(dialog).toBeVisible();
  // Two frames: the queued `close` of the first showing has been dispatched by now.
  await settle(page);
  await settle(page);
  await expect(dialog).toBeVisible();
  expect(await nativeOpen(page), "the <dialog> element is still open after the late close event").toBe(true);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await expect.poll(() => focusInside(dialog), { message: "focus is inside the reopened dialog" }).toBe(true);
  expect(await buildInfoCalls(page)).toBe(2);

  // The reopened dialog still closes normally and the state is consistent afterwards.
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(button).toBeFocused();
  await button.click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  expect(await buildInfoCalls(page)).toBe(3);
  expect(errors).toEqual([]);
});

test("T-095: keyboard rounds of Escape then Enter with nothing between -> the dialog is shown after every round", async ({ page }) => {
  // 20 rounds: triple the timeout so a slow runner does not turn this pin into a flake.
  test.slow();
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: OK });
  const button = aboutButton(page);
  const dialog = aboutDialog(page);
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeVisible();

  const ROUNDS = 20;
  for (let round = 1; round <= ROUNDS; round++) {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Enter");
    await expect(dialog, `round ${round}: Enter after Escape shows the dialog`).toBeVisible();
    // Let a late `close` of the previous showing land; the dialog must stay open.
    await settle(page);
    await expect(dialog, `round ${round}: the dialog is still shown after the next frames`).toBeVisible();
  }
  expect(await buildInfoCalls(page)).toBe(ROUNDS + 1);
  expect(errors).toEqual([]);
});

// (5) ------------------------------------------------------------------------------

test("with ui_language ru the button and the dialog title are in Russian and the version line is unchanged", async ({ page }) => {
  const view = firstRunView();
  view.settings.ui_language = "ru";
  await openGeneral(page, { buildInfo: OK }, view);

  const ruButton = ru("about.button");
  const ruTitle = ru("about.title");
  expect(ruButton).not.toBe(ABOUT);
  expect(ruTitle).not.toBe(ABOUT);
  // The English and Russian catalogs both carry the new ids (parity).
  expect(EN["about.button"]).toBe(ABOUT);
  expect(EN["about.title"]).toBe(ABOUT);

  await expect(aboutButton(page)).toHaveCount(0);
  await aboutButton(page, ruButton).click();
  const dialog = aboutDialog(page, ruTitle);
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: ru("about.close"), exact: true })).toBeVisible();
  await expect(dialog.getByText(ru("about.license"), { exact: true })).toBeVisible();
});

test("failure branch in Russian: the alert reads the ru about.build_info_error", async ({ page }) => {
  const view = firstRunView();
  view.settings.ui_language = "ru";
  await openGeneral(page, { buildInfo: { reject: REJECTION } }, view);

  const ruError = ru("about.build_info_error");
  expect(ruError).not.toBe(ERROR);
  await aboutButton(page, ru("about.button")).click();
  const dialog = aboutDialog(page, ru("about.title"));
  await expect(dialog.getByRole("alert")).toHaveText(ruError);
  await expect(dialog).not.toContainText(REJECTION);
});

// (6) ------------------------------------------------------------------------------

test("the discard prompt wins: About open with a dirty draft, a close request closes About and shows the discard alertdialog with Keep editing focused", async ({ page }) => {
  const errors = pageErrors(page);
  await installTauriMock(page, { view: firstRunView(), buildInfo: OK });
  await bootPage(page, "/settings", page.getByRole("tab", { selected: true }));
  await expect
    .poll(() => listeners(page, "tauri://close-requested"), { message: "the settings page listens to close requests" })
    .toBeGreaterThan(0);
  await tab(page, "history").click();
  await field(page, "history.size").fill("33");
  await expect(field(page, "history.size")).toHaveValue("33");
  await tab(page, "general").click();

  await aboutButton(page).click();
  const about = aboutDialog(page);
  await expect(about.getByText(LINE, { exact: true })).toBeVisible();

  await requestClose(page);
  const prompt = page.getByRole("alertdialog");
  await expect(prompt).toBeVisible();
  await expect(about).toBeHidden();
  await expect(prompt.getByTestId("settings-discard-keep")).toBeFocused();
  await expectNoModalBehindPrompt(page);

  // The prompt is operable: Keep editing closes it and keeps the draft, nothing destroyed.
  await page.keyboard.press("Enter");
  await expect(prompt).toBeHidden();
  await tab(page, "history").click();
  await expect(field(page, "history.size")).toHaveValue("33");
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);
  expect(errors).toEqual([]);
});

// (7) review 1 #1 ------------------------------------------------------------------
// A settings://focus request to another tab unmounts General and the portalled
// <dialog> while About is open; no `close` fires. Back on General, About must not
// pop up by itself, and the next opening by the button gets its own get_build_info
// answer (never an empty dialog with no call).

test("About open, a settings://focus request moves to another tab, back on General -> About is not shown unasked, and reopening by the button calls get_build_info again and shows the version line", async ({ page }) => {
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: OK });
  await expect
    .poll(() => listeners(page, "settings://focus"), { message: "the settings page listens to settings://focus" })
    .toBeGreaterThan(0);

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  expect(await buildInfoCalls(page)).toBe(1);

  // The second path: the shell asks the open window for another tab while About is open.
  await emit(page, "settings://focus", { tab: "recording", field: "recording.hotkey" });
  await expect(tab(page, "recording")).toHaveAttribute("aria-selected", "true");
  await expect(dialog).toHaveCount(0);

  // A new answer, so a line kept from the first opening cannot pass.
  await setBuildInfo(page, { version: "0.3.0", commit: "fed9876" });
  await tab(page, "general").click();
  await expect(tab(page, "general")).toHaveAttribute("aria-selected", "true");
  await expect(aboutButton(page)).toBeVisible();
  await settle(page);
  // Not shown unasked, and no load nobody asked for.
  await expect(dialog).toBeHidden();
  expect(await buildInfoCalls(page)).toBe(1);

  // Opening by the button is a new showing: its own call, its own line.
  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText("Voicen 0.3.0 (fed9876)", { exact: true })).toBeVisible();
  await expect(dialog).not.toContainText(LINE);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  expect(await buildInfoCalls(page)).toBe(2);

  // And it still closes normally.
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(aboutButton(page)).toBeFocused();
  expect(errors).toEqual([]);
});

// (8) validation 1 M2 ----------------------------------------------------------------
// Each opening clears the previous result; while its own get_build_info is pending the
// dialog shows nothing (settings-ui.md § A), and an answer to an earlier opening is
// dropped (`current === opening`).

/** No build-info text at all: no version line of any value and no alert. */
async function expectNoBuildInfo(dialog: Locator): Promise<void> {
  await expect(dialog.getByText(/^Voicen \S+ \(\S+\)$/)).toHaveCount(0);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
}

test("reopen while get_build_info is pending: open (ok), close, the next answer is held, reopen -> no version line and no alert until the answer, then the new line", async ({ page }) => {
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: OK });

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  await holdBuildInfo(page);
  await setBuildInfo(page, { version: "0.4.0", commit: "0a1b2c3" });
  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  // The reopen's call is made and still in flight.
  await expect.poll(() => buildInfoCalls(page)).toBe(2);
  await settle(page);
  await expect(dialog).not.toContainText(LINE);
  await expectNoBuildInfo(dialog);
  // The rest of the dialog is there while pending.
  await expect(dialog.getByText(LICENSE, { exact: true })).toBeVisible();

  await releaseBuildInfo(page);
  await expect(dialog.getByText("Voicen 0.4.0 (0a1b2c3)", { exact: true })).toBeVisible();
  await expect(dialog).not.toContainText(LINE);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  expect(await buildInfoCalls(page)).toBe(2);
  expect(errors).toEqual([]);
});

test("a late answer of an earlier opening is dropped: open (held), close, reopen (held), the reopen's answer arrives, then the first one -> only the reopen's line is shown", async ({ page }) => {
  const errors = pageErrors(page);
  await openGeneral(page, { buildInfo: OK });
  await holdBuildInfo(page);

  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog).toBeVisible();
  await expect.poll(() => buildInfoCalls(page)).toBe(1);
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  await setBuildInfo(page, { version: "0.5.0", commit: "5e6f7a8" });
  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect.poll(() => buildInfoCalls(page)).toBe(2);
  await settle(page);
  await expectNoBuildInfo(dialog);

  // The reopen's answer first, then the first opening's (OK) arrives late.
  await releaseBuildInfo(page, "newest");
  await expect(dialog.getByText("Voicen 0.5.0 (5e6f7a8)", { exact: true })).toBeVisible();
  await releaseBuildInfo(page, "oldest");
  // The release's handlers ran with the evaluate; two frames let the render land.
  await settle(page);
  await expect(dialog.getByText("Voicen 0.5.0 (5e6f7a8)", { exact: true })).toBeVisible();
  await expect(dialog).not.toContainText(LINE);
  await expect(dialog.getByRole("alert")).toHaveCount(0);

  // A late rejection of an earlier opening is dropped too: hold, close, reopen with a
  // new answer, then let a rejection meant for a closed opening arrive last.
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();
  await setBuildInfo(page, { reject: REJECTION });
  await aboutButton(page).click();
  await expect.poll(() => buildInfoCalls(page)).toBe(3);
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();
  await setBuildInfo(page, { version: "0.6.0", commit: "6b7c8d9" });
  await aboutButton(page).click();
  await expect.poll(() => buildInfoCalls(page)).toBe(4);
  await releaseBuildInfo(page, "newest");
  await expect(dialog.getByText("Voicen 0.6.0 (6b7c8d9)", { exact: true })).toBeVisible();
  await releaseBuildInfo(page, "oldest");
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog.getByText("Voicen 0.6.0 (6b7c8d9)", { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

// (T-238) About's open buttons ----------------------------------------------------------
// Expected texts are read from the catalogs (error id with {reason} filled from the reason
// id), never hard-coded, so a catalog edit cannot make a test pass by accident.

type Catalog = Record<string, string>;

/** The alert text the UI must show: catalog `errorId` with `{reason}` = catalog `reasonId`. */
function expectedAlert(catalog: Catalog, errorId: string, reasonId: string): string {
  const base = catalog[errorId];
  const reason = catalog[reasonId];
  if (typeof base !== "string" || typeof reason !== "string" || !base.includes("{reason}")) {
    throw new Error(`catalog lacks ${errorId} (with {reason}) or ${reasonId}`);
  }
  return base.replace("{reason}", reason);
}

interface Action {
  /** The button's id in the catalog and its English name. */
  label: "about.project_page" | "about.third_party" | "about.open_logs";
  cmd: OpenCommand;
  /** The option key of the mock for this command. */
  option: "openProjectPage" | "openThirdPartyNotices" | "openLogsFolder";
  errorId: string;
  /** A reason id of the button's closed set, and its set's `.other`. */
  reasonId: string;
  otherId: string;
}

const PROJECT: Action = {
  label: "about.project_page",
  cmd: "open_project_page",
  option: "openProjectPage",
  errorId: "error.open_url",
  reasonId: "open_reason.no_app",
  otherId: "open_reason.other",
};
const NOTICES: Action = {
  label: "about.third_party",
  cmd: "open_third_party_notices",
  option: "openThirdPartyNotices",
  errorId: "error.open_notices",
  reasonId: "open_reason.not_found",
  otherId: "open_reason.other",
};
const LOGS: Action = {
  label: "about.open_logs",
  cmd: "open_logs_folder",
  option: "openLogsFolder",
  errorId: "error.open_logs_folder",
  reasonId: "logs_reason.permission_denied",
  otherId: "logs_reason.other",
};
const ACTIONS = [PROJECT, NOTICES, LOGS] as const;

/** A rejection as the shell sends it: core's OpenError wire `{ code, reason }`. */
function openError(reasonId: string): { code: string; reason: string } {
  return { code: "cannot_open", reason: reasonId };
}

/** All three commands succeed unless a test says otherwise. */
const ALL_OK = { openProjectPage: null, openThirdPartyNotices: null, openLogsFolder: null } as const;

function actionButton(dialog: Locator, action: Action, catalog: Catalog = EN): Locator {
  const name = catalog[action.label];
  // A missing label fails here, by name, not as a click that waits for any button.
  if (typeof name !== "string" || name === "") throw new Error(`the catalog has no text for ${action.label}`);
  return dialog.getByRole("button", { name, exact: true });
}

/** Opens General, then About, and waits for the dialog and its version line. */
async function openAbout(
  page: Page,
  options: Omit<MockOptions, "view"> = {},
  view: SettingsView = firstRunView(),
  title = ABOUT,
  button = ABOUT,
): Promise<Locator> {
  await openGeneral(page, { buildInfo: OK, ...options }, view);
  await aboutButton(page, button).click();
  const dialog = aboutDialog(page, title);
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  return dialog;
}

async function openCalls(page: Page, action: Action): Promise<number> {
  return (await calls(page, action.cmd)).length;
}

function ruView(): SettingsView {
  const view = firstRunView();
  view.settings.ui_language = "ru";
  return view;
}

// (a) T-238 U1 ----------------------------------------------------------------------

test("each About open button invokes its command once with no arguments", async ({ page }) => {
  const errors = pageErrors(page);
  const dialog = await openAbout(page, ALL_OK);
  for (const action of ACTIONS) {
    await expect(actionButton(dialog, action), `${action.label} button`).toBeVisible();
  }
  // Not before a press.
  for (const action of ACTIONS) expect(await openCalls(page, action)).toBe(0);

  for (const action of ACTIONS) {
    await actionButton(dialog, action).click();
    await expect.poll(() => openCalls(page, action), { message: `${action.cmd} called` }).toBe(1);
    // Exactly its command: no other open command has been called by this press.
    for (const other of ACTIONS) {
      const index = ACTIONS.indexOf(other) <= ACTIONS.indexOf(action) ? 1 : 0;
      expect(await openCalls(page, other), `${other.cmd} after ${action.cmd}`).toBe(index);
    }
  }
  for (const action of ACTIONS) {
    expect((await calls(page, action.cmd)).map((c) => c.args)).toEqual([{}]);
  }
  // A success shows no alert and leaves the dialog open.
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog).toBeVisible();
  expect(errors).toEqual([]);
});

// (b) T-238 failure branch / "Test that fails without the change" --------------------

test("a rejected open_logs_folder shows the alert with its reason and a later success clears it", async ({ page }) => {
  const errors = pageErrors(page);
  const dialog = await openAbout(page, { ...ALL_OK, openLogsFolder: { reject: openError(LOGS.reasonId) } });
  const text = expectedAlert(EN, LOGS.errorId, LOGS.reasonId);
  expect(text).toBe("Cannot open the logs folder: access denied");

  await expect(actionButton(dialog, LOGS)).toBeVisible();
  await actionButton(dialog, LOGS).click();
  await expect(dialog.getByRole("alert")).toHaveText(text);
  await expect(dialog.getByRole("alert")).toHaveCount(1);
  // Inline in the dialog, never a second alert on the page (no toast, no overlay).
  await expect(page.getByRole("alert")).toHaveCount(1);
  expect(await openCalls(page, LOGS)).toBe(1);

  // The shell recovers: the next press succeeds and the alert goes.
  await setOpenCommand(page, "open_logs_folder", null);
  await actionButton(dialog, LOGS).click();
  await expect.poll(() => openCalls(page, LOGS)).toBe(2);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

// (c) the other two buttons, each with its own error id -----------------------------------

for (const action of [NOTICES, PROJECT]) {
  test(`a rejected ${action.cmd} shows ${action.errorId} with ${action.reasonId} and a later success clears it`, async ({ page }) => {
    const dialog = await openAbout(page, { ...ALL_OK, [action.option]: { reject: openError(action.reasonId) } });
    await expect(actionButton(dialog, action)).toBeVisible();
    await actionButton(dialog, action).click();
    await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, action.errorId, action.reasonId));
    // The other two buttons were not called.
    for (const other of ACTIONS.filter((a) => a !== action)) expect(await openCalls(page, other)).toBe(0);

    await setOpenCommand(page, action.cmd, null);
    await actionButton(dialog, action).click();
    await expect.poll(() => openCalls(page, action)).toBe(2);
    await expect(dialog.getByRole("alert")).toHaveCount(0);
  });
}

test("every reason of the logs set and of the open set is shown as its own catalog text", async ({ page }) => {
  const dialog = await openAbout(page, ALL_OK);
  const cases: [Action, string][] = [
    ...["disk_full", "not_a_directory", "other", "permission_denied"].map((r): [Action, string] => [LOGS, `logs_reason.${r}`]),
    ...["access_denied", "no_app", "not_found", "other"].flatMap((r): [Action, string][] => [
      [NOTICES, `open_reason.${r}`],
      [PROJECT, `open_reason.${r}`],
    ]),
  ];
  for (const [action, reasonId] of cases) {
    await setOpenCommand(page, action.cmd, { reject: openError(reasonId) });
    await actionButton(dialog, action).click();
    await expect(dialog.getByRole("alert"), `${action.cmd} ${reasonId}`).toHaveText(
      expectedAlert(EN, action.errorId, reasonId),
    );
  }
});

// (d) anything that is not an OpenError of the button's set -> .other, never the raw value ----

for (const action of ACTIONS) {
  test(`${action.cmd}: a rejection that is not an OpenError of its set shows ${action.otherId} and never the rejection text, a path or a URL`, async ({ page }) => {
    const errors = pageErrors(page);
    const dialog = await openAbout(page, ALL_OK);
    const other = expectedAlert(EN, action.errorId, action.otherId);
    const foreign = action === LOGS ? "open_reason.no_app" : "logs_reason.permission_denied";
    const rejections: unknown[] = [
      REJECTION,
      { code: "cannot_open", reason: "C:/Users/someone/AppData/Local/Voicen/logs" },
      { code: "cannot_open", reason: "https://example.com/secret" },
      { code: "cannot_open", reason: "no_app" },
      { code: "cannot_open", reason: foreign },
      { code: "other", reason: action.reasonId },
      null,
    ];
    for (const rejection of rejections) {
      // A success first, so each round's alert is its own (not the previous round's).
      await setOpenCommand(page, action.cmd, null);
      await actionButton(dialog, action).click();
      await expect(dialog.getByRole("alert")).toHaveCount(0);
      await setOpenCommand(page, action.cmd, { reject: rejection });
      await actionButton(dialog, action).click();
      await expect(dialog.getByRole("alert"), JSON.stringify(rejection)).toHaveText(other);
      const shown = (await page.locator("body").innerText()) + (await dialog.innerText());
      for (const raw of [REJECTION, "C:/Users", "example.com", "secret", EN[foreign]]) {
        expect(shown, `${JSON.stringify(rejection)} must not surface ${raw}`).not.toContain(raw);
      }
    }
    expect(errors).toEqual([]);
  });
}

// (e) Russian ---------------------------------------------------------------------------------

test("with ui_language ru the three buttons and the alerts read the ru catalog", async ({ page }) => {
  const dialog = await openAbout(page, ALL_OK, ruView(), ru("about.title"), ru("about.button"));
  for (const action of ACTIONS) {
    expect(RU[action.label], `${action.label} in ru`).toBeTruthy();
    expect(RU[action.label], `${action.label} in ru`).not.toBe(EN[action.label]);
    await expect(actionButton(dialog, action, RU)).toBeVisible();
    // Not the English names.
    await expect(actionButton(dialog, action, EN)).toHaveCount(0);
  }
  for (const action of ACTIONS) {
    await setOpenCommand(page, action.cmd, { reject: openError(action.reasonId) });
    await actionButton(dialog, action, RU).click();
    const text = expectedAlert(RU, action.errorId, action.reasonId);
    expect(text).not.toBe(expectedAlert(EN, action.errorId, action.reasonId));
    await expect(dialog.getByRole("alert")).toHaveText(text);
    // A non-OpenError in ru: that set's .other text in ru.
    await setOpenCommand(page, action.cmd, { reject: REJECTION });
    await actionButton(dialog, action, RU).click();
    await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(RU, action.errorId, action.otherId));
    await expect(dialog).not.toContainText(REJECTION);
  }
});

// (f) the alert belongs to the latest open of the current opening --------------------------

test("a later failure of another button replaces the alert; there is never more than one", async ({ page }) => {
  const dialog = await openAbout(page, {
    ...ALL_OK,
    openLogsFolder: { reject: openError(LOGS.reasonId) },
    openProjectPage: { reject: openError(PROJECT.reasonId) },
  });
  await actionButton(dialog, LOGS).click();
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, LOGS.errorId, LOGS.reasonId));
  await actionButton(dialog, PROJECT).click();
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, PROJECT.errorId, PROJECT.reasonId));
  await expect(dialog.getByRole("alert")).toHaveCount(1);
  // A success of a third button clears it, whichever button failed.
  await actionButton(dialog, NOTICES).click();
  await expect.poll(() => openCalls(page, NOTICES)).toBe(1);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
});

test("reopening About shows no open alert, and calls no open command by itself", async ({ page }) => {
  const dialog = await openAbout(page, { ...ALL_OK, openLogsFolder: { reject: openError(LOGS.reasonId) } });
  await actionButton(dialog, LOGS).click();
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, LOGS.errorId, LOGS.reasonId));
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog).not.toContainText(expectedAlert(EN, LOGS.errorId, LOGS.reasonId));
  expect(await openCalls(page, LOGS)).toBe(1);
});

test("an earlier open's rejection that lands after a later success shows nothing", async ({ page }) => {
  const errors = pageErrors(page);
  const dialog = await openAbout(page, { ...ALL_OK, openLogsFolder: { reject: openError(LOGS.reasonId) } });
  await holdOpenCommand(page, "open_logs_folder");
  await actionButton(dialog, LOGS).click(); // a: will reject
  await expect.poll(() => openCalls(page, LOGS)).toBe(1);
  await setOpenCommand(page, "open_logs_folder", null);
  await actionButton(dialog, LOGS).click(); // b: will succeed
  await expect.poll(() => openCalls(page, LOGS)).toBe(2);
  await settle(page);
  // Nothing is shown while both are pending.
  await expect(dialog.getByRole("alert")).toHaveCount(0);

  await releaseOpenCommand(page, "open_logs_folder", "newest"); // b succeeds
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await releaseOpenCommand(page, "open_logs_folder", "oldest"); // a rejects, late
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog).not.toContainText(EN[LOGS.reasonId]);
  expect(errors).toEqual([]);
});

test("an earlier open's rejection does not replace a later failure's alert", async ({ page }) => {
  const dialog = await openAbout(page, {
    ...ALL_OK,
    openLogsFolder: { reject: openError(LOGS.reasonId) },
    openProjectPage: { reject: openError(PROJECT.reasonId) },
  });
  await holdOpenCommand(page, "open_logs_folder");
  await actionButton(dialog, LOGS).click(); // a: rejects late
  await expect.poll(() => openCalls(page, LOGS)).toBe(1);
  await actionButton(dialog, PROJECT).click(); // b: rejects at once
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, PROJECT.errorId, PROJECT.reasonId));
  await releaseOpenCommand(page, "open_logs_folder");
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, PROJECT.errorId, PROJECT.reasonId));
});

test("an earlier open's success that lands after a later failure does not clear that failure's alert", async ({ page }) => {
  const dialog = await openAbout(page, {
    ...ALL_OK,
    openLogsFolder: null,
    openProjectPage: { reject: openError(PROJECT.reasonId) },
  });
  await holdOpenCommand(page, "open_logs_folder");
  await actionButton(dialog, LOGS).click(); // a: succeeds late
  await expect.poll(() => openCalls(page, LOGS)).toBe(1);
  await actionButton(dialog, PROJECT).click(); // b: rejects at once
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, PROJECT.errorId, PROJECT.reasonId));
  await releaseOpenCommand(page, "open_logs_folder"); // a's success lands after b's failure
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveText(expectedAlert(EN, PROJECT.errorId, PROJECT.reasonId));
});

test("an earlier opening's open rejection that lands after a reopen shows nothing", async ({ page }) => {
  const errors = pageErrors(page);
  const dialog = await openAbout(page, { ...ALL_OK, openLogsFolder: { reject: openError(LOGS.reasonId) } });
  await holdOpenCommand(page, "open_logs_folder");
  await actionButton(dialog, LOGS).click();
  await expect.poll(() => openCalls(page, LOGS)).toBe(1);
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toBeHidden();

  await aboutButton(page).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(LINE, { exact: true })).toBeVisible();
  await releaseOpenCommand(page, "open_logs_folder");
  await settle(page);
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(dialog).not.toContainText(EN[LOGS.reasonId]);
  expect(errors).toEqual([]);
});

test("the open alert and the build-info alert are independent: both can show, and a successful open does not hide the build-info error", async ({ page }) => {
  await openGeneral(page, { buildInfo: { reject: REJECTION }, ...ALL_OK, openLogsFolder: { reject: openError(LOGS.reasonId) } });
  await aboutButton(page).click();
  const dialog = aboutDialog(page);
  await expect(dialog.getByRole("alert")).toHaveText(ERROR);
  await expect(actionButton(dialog, LOGS)).toBeVisible();

  await actionButton(dialog, LOGS).click();
  const open = expectedAlert(EN, LOGS.errorId, LOGS.reasonId);
  await expect(dialog.getByRole("alert")).toHaveCount(2);
  await expect(dialog.getByRole("alert").filter({ hasText: ERROR })).toHaveText(ERROR);
  await expect(dialog).toContainText(open);

  // A success clears only the open alert; the build-info one stays.
  await setOpenCommand(page, "open_logs_folder", null);
  await actionButton(dialog, LOGS).click();
  await expect.poll(() => openCalls(page, LOGS)).toBe(2);
  await expect(dialog.getByRole("alert")).toHaveCount(1);
  await expect(dialog.getByRole("alert")).toHaveText(ERROR);
  await expect(dialog).not.toContainText(open);
});

// (g) keyboard --------------------------------------------------------------------------------

test("keyboard: Tab reaches the three open buttons inside the dialog and Enter invokes each command", async ({ page }) => {
  const dialog = await openAbout(page, ALL_OK);
  for (const action of ACTIONS) await expect(actionButton(dialog, action)).toBeVisible();
  await expect.poll(() => focusInside(dialog), { message: "focus is inside the dialog" }).toBe(true);

  const pressed = new Set<string>();
  for (let i = 0; i < 12 && pressed.size < ACTIONS.length; i++) {
    for (const action of ACTIONS) {
      if (pressed.has(action.cmd)) continue;
      const focused = await actionButton(dialog, action).evaluate((el) => el === document.activeElement);
      if (focused) {
        await page.keyboard.press("Enter");
        pressed.add(action.cmd);
        await expect.poll(() => openCalls(page, action)).toBe(1);
      }
    }
    await page.keyboard.press("Tab");
  }
  expect([...pressed].sort(), "Tab reached every open button").toEqual(ACTIONS.map((a) => a.cmd).sort());
  for (const action of ACTIONS) expect(await openCalls(page, action)).toBe(1);
  // The dialog is still open and focus never left it.
  await expect(dialog).toBeVisible();
  expect(await focusInside(dialog)).toBe(true);
});
