// T-039 red e2e: the settings page focuses a field on request (F), asks before a dirty
// draft is discarded on close (D), shows every field from the view and sends it back
// unchanged (R), and names a not-restored field it does not render by its label (L).
// Runs over the one IPC mock (e2e/support/tauriMock.ts); the locator contract of
// e2e/settings-first-run.spec.ts applies (tab-<tab> test ids, data-field controls,
// role="alert" for form-level messages, settings-save).
//
// Locator contract this spec adds (T-039 analysis):
// - focus request: `?tab=<tab>&field=<FieldId>` on load and `settings://focus
//   { tab, field? }` on an open page select tab `tabOf(tab)` (the requested tab if the
//   page has it, else Engine) and focus the control whose `data-field` equals `field`
//   exactly; no such control -> nothing focused, nothing shown;
// - close: the page listens to `tauri://close-requested`; with a dirty draft it shows an
//   in-page `role="alertdialog"` (with an accessible name) whose buttons have test ids
//   `settings-discard-keep` ("keep editing") and `settings-discard-confirm` ("discard");
//   the window closes only through `plugin:window|destroy { label: "settings" }`;
// - labels: a field of `not_restored` with no control on the page is named in the
//   form-level message by the text of `settings.field_label.<FieldId>`.
//
// T-021 adds: the Post-processing tab (`tab-post_processing`, between Output and History)
// renders post_processing.{enabled,base_url,model,key,prompt}; `?tab=post_processing` and
// `settings://focus { tab: "post_processing" }` select it (R visits all six tabs).
//
// T-045 adds (locator contract of e2e/local-models.spec.ts): with engine builtin_local
// the Engine tab renders `<select data-field="engine.builtin_local.model_id">` whose
// options are the downloaded models (R round trip for builtin_local); and the close guard
// is registered before any listener that can build a draft (D: a `settings://changed`
// arriving while the guard's listen is pending builds no editable draft).
//
// T-012 adds (locator contract of e2e/settings-microphone.spec.ts): the Recording tab
// renders `<select data-field="recording.microphone">` whose value is the saved device's
// id (here one the mock does not list, shown "(not connected)"), so the R round trips
// cover it too.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { bootPage, expect, test } from "./support/boot";
import {
  calls,
  emit,
  emitted,
  firstRunView,
  installTauriMock,
  listeners,
  modelsWith,
  queueSaveOutcome,
  releaseListen,
  releaseSettingsGet,
  requestClose,
  storedView,
  type MockOptions,
  type SaveRequest,
  type Settings,
  type SettingsView,
} from "./support/tauriMock";

const EN = JSON.parse(readFileSync(new URL("../i18n/en.json", import.meta.url), "utf8")) as Record<string, string>;

/** The English catalog text of `id`; a missing or empty text fails here, by name. */
function en(id: string): string {
  const text = EN[id];
  if (typeof text !== "string" || text === "") throw new Error(`i18n/en.json has no text for ${id}`);
  return text;
}

function field(page: Page, id: string) {
  return page.locator(`[data-field="${id}"]`);
}

function tab(page: Page, name: string) {
  return page.getByTestId(`tab-${name}`);
}

/** Collects uncaught page errors from before the first navigation. */
function pageErrors(page: Page): Error[] {
  const errors: Error[] = [];
  page.on("pageerror", (error) => errors.push(error));
  return errors;
}

async function open(
  page: Page,
  path: string,
  view: SettingsView = firstRunView(),
  options: Omit<MockOptions, "view"> = {},
): Promise<void> {
  await installTauriMock(page, { ...options, view });
  await bootPage(page, path, page.getByRole("tab", { selected: true }));
}

/** Two animation frames: pending Svelte updates and effects have run (for "nothing happened" checks). */
async function settle(page: Page): Promise<void> {
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  );
}

/** The `data-field` of the focused element, or null when no field control has focus. */
async function focusedField(page: Page): Promise<string | null> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset?.field ?? null);
}

async function waitForListener(page: Page, event: string): Promise<void> {
  await expect
    .poll(() => listeners(page, event), { message: `the settings page listens to ${event}` })
    .toBeGreaterThan(0);
}

/** A view with engine api (so `engine.api.key` has a control, on the Engine tab). */
function apiView(): SettingsView {
  const view = firstRunView();
  view.first_run = false;
  view.settings.engine = "api";
  return view;
}

// ---- (F) Focus a field on request -----------------------------------------------------

test("?tab=recording&field=recording.hotkey opens the Recording tab with the hotkey control focused", async ({ page }) => {
  const errors = pageErrors(page);
  await open(page, "/settings?tab=recording&field=recording.hotkey");

  await expect(tab(page, "recording")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "recording.hotkey")).toBeFocused();
  expect(errors).toEqual([]);
});

test("a settings://focus event on an open page selects its tab and focuses its field", async ({ page }) => {
  const errors = pageErrors(page);
  await open(page, "/settings");
  await expect(tab(page, "engine")).toHaveAttribute("aria-selected", "true");
  await waitForListener(page, "settings://focus");

  await emit(page, "settings://focus", { tab: "history", field: "history.size" });
  await expect(tab(page, "history")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "history.size")).toBeFocused();

  // A second request on the same page moves tab and focus again.
  await emit(page, "settings://focus", { tab: "recording", field: "recording.hotkey" });
  await expect(tab(page, "recording")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "recording.hotkey")).toBeFocused();

  expect(await calls(page, "settings_save")).toEqual([]);
  expect(errors).toEqual([]);
});

test("failure branch: a field that names no control on the requested tab focuses nothing, shows no error, and the requested tab stays selected", async ({ page }) => {
  // engine.api.key has a control, but on the Engine tab: the UI must not derive the tab
  // from the FieldId (one rule, the shell's tab).
  const errors = pageErrors(page);
  await open(page, "/settings?tab=output&field=engine.api.key", apiView());

  await expect(tab(page, "output")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "output.auto_paste")).toBeVisible();
  await settle(page);
  await expect(tab(page, "output")).toHaveAttribute("aria-selected", "true");
  expect(await focusedField(page)).toBeNull();
  await expect(page.getByRole("alert")).toHaveCount(0);

  // The same request as an event on the open page.
  await waitForListener(page, "settings://focus");
  await emit(page, "settings://focus", { tab: "output", field: "engine.api.key" });
  await settle(page);
  await expect(tab(page, "output")).toHaveAttribute("aria-selected", "true");
  expect(await focusedField(page)).toBeNull();
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("failure branch: a malformed field (selector syntax) raises no page error and focuses nothing", async ({ page }) => {
  // `x"]` would break a selector built from the field; the page compares dataset.field.
  const errors = pageErrors(page);
  await open(page, "/settings?tab=general&field=x%22%5D");

  await expect(tab(page, "general")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "general.ui_language")).toBeVisible();
  await settle(page);
  expect(await focusedField(page)).toBeNull();

  await waitForListener(page, "settings://focus");
  for (const bad of ['x"]', "'][", "[data-field]", "", "history.size\\"]) {
    await emit(page, "settings://focus", { tab: "history", field: bad });
  }
  await expect(tab(page, "history")).toHaveAttribute("aria-selected", "true");
  await settle(page);
  expect(await focusedField(page)).toBeNull();
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("tab post_processing selects the Post-processing tab and focuses its field, from the URL and from settings://focus; a tab the page does not have selects Engine", async ({ page }) => {
  // T-021: the page has a Post-processing tab now; tabOf honours it. The Engine fallback
  // (the requested tab is not one of the page's) is pinned with a name no tab has.
  const errors = pageErrors(page);
  await open(page, "/settings?tab=post_processing&field=post_processing.prompt");
  await expect(tab(page, "post_processing")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "post_processing.prompt")).toBeFocused();

  await tab(page, "recording").click();
  await expect(tab(page, "recording")).toHaveAttribute("aria-selected", "true");
  await waitForListener(page, "settings://focus");
  // `field` is optional in the event.
  await emit(page, "settings://focus", { tab: "post_processing" });
  await expect(tab(page, "post_processing")).toHaveAttribute("aria-selected", "true");
  await emit(page, "settings://focus", { tab: "post_processing", field: "post_processing.base_url" });
  await expect(field(page, "post_processing.base_url")).toBeFocused();

  // A tab the page does not have: Engine, nothing focused, nothing shown.
  await emit(page, "settings://focus", { tab: "diagnostics", field: "post_processing.model" });
  await expect(tab(page, "engine")).toHaveAttribute("aria-selected", "true");
  await settle(page);
  expect(await focusedField(page)).toBeNull();
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a settings://focus sent while settings_get is still pending is honoured once the draft loads, and replaces the URL's request", async ({ page }) => {
  // T-039 r1 #4a: settings_window::open emits settings://focus instead of loading a URL
  // whenever the window exists, including while its page is still loading
  // (src-tauri/src/settings_window.rs). The page must listen before the draft arrives.
  const errors = pageErrors(page);
  await installTauriMock(page, { holdSettingsGet: true });
  // Nothing renders while settings_get is held: the page has booted once it asked for it.
  await bootPage(
    page,
    "/settings?tab=recording&field=recording.hotkey",
    async () => (await calls(page, "settings_get")).length > 0,
  );
  await expect.poll(async () => (await calls(page, "settings_get")).length).toBe(1);
  await waitForListener(page, "settings://focus");
  // Still loading: no draft, so no tabs and no controls yet.
  await expect(page.getByRole("tab")).toHaveCount(0);

  await emit(page, "settings://focus", { tab: "history", field: "history.size" });
  await releaseSettingsGet(page);

  await expect(tab(page, "history")).toHaveAttribute("aria-selected", "true");
  await expect(field(page, "history.size")).toBeFocused();
  expect(errors).toEqual([]);
});

// ---- (D) Discard prompt on close --------------------------------------------------------

/** Opens the page, waits for the close listener, and makes the draft dirty (history size 33). */
async function openDirty(page: Page, options: Omit<MockOptions, "view"> = {}): Promise<void> {
  await open(page, "/settings", firstRunView(), options);
  await waitForListener(page, "tauri://close-requested");
  await tab(page, "history").click();
  await field(page, "history.size").fill("33");
  await expect(field(page, "history.size")).toHaveValue("33");
}

test("closing with a dirty draft asks to discard and does not destroy the window", async ({ page }) => {
  const errors = pageErrors(page);
  await openDirty(page);

  await requestClose(page);
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAccessibleName(/\S/);
  await expect(dialog.getByTestId("settings-discard-keep")).toBeVisible();
  await expect(dialog.getByTestId("settings-discard-confirm")).toBeVisible();
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);
  expect(await calls(page, "settings_save")).toEqual([]);
  expect(errors).toEqual([]);
});

test("keep editing closes the dialog, keeps the window and the edited value", async ({ page }) => {
  const errors = pageErrors(page);
  await openDirty(page);
  await requestClose(page);
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();

  await dialog.getByTestId("settings-discard-keep").click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await expect(field(page, "history.size")).toHaveValue("33");
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);
  expect(await calls(page, "settings_save")).toEqual([]);

  // Still dirty: the next close asks again.
  await requestClose(page);
  await expect(page.getByRole("alertdialog")).toBeVisible();
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);

  // The kept edit is still what Save would send.
  await page.getByRole("alertdialog").getByTestId("settings-discard-keep").click();
  await page.getByTestId("settings-save").click();
  await expect.poll(async () => (await calls(page, "settings_save")).length).toBe(1);
  const [save] = await calls(page, "settings_save");
  expect((save.args as { request: SaveRequest }).request.settings.history.size).toBe(33);
  expect(errors).toEqual([]);
});

test("discard destroys the window exactly once, without saving", async ({ page }) => {
  const errors = pageErrors(page);
  await openDirty(page);
  await requestClose(page);
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();

  await dialog.getByTestId("settings-discard-confirm").click();
  await expect.poll(async () => (await calls(page, "plugin:window|destroy")).length).toBe(1);
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([
    { cmd: "plugin:window|destroy", args: { label: "settings" } },
  ]);
  // Never close(): it would emit close-requested again and is not granted.
  expect(await calls(page, "plugin:window|close")).toEqual([]);
  expect(await calls(page, "settings_save")).toEqual([]);
  expect(errors).toEqual([]);
});

test("a clean draft closes without asking: one destroy, no dialog", async ({ page }) => {
  const errors = pageErrors(page);
  await open(page, "/settings");
  await expect(field(page, "engine.kind")).toBeVisible();
  await waitForListener(page, "tauri://close-requested");

  await requestClose(page);
  await expect.poll(async () => (await calls(page, "plugin:window|destroy")).length).toBe(1);
  await settle(page);
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  expect(await calls(page, "plugin:window|destroy")).toEqual([
    { cmd: "plugin:window|destroy", args: { label: "settings" } },
  ]);
  expect(await calls(page, "plugin:window|close")).toEqual([]);
  expect(errors).toEqual([]);
});

test("a draft edited back to its saved value is clean and closes without asking", async ({ page }) => {
  const errors = pageErrors(page);
  const view = firstRunView();
  await openDirty(page);
  await field(page, "history.size").fill(String(view.settings.history.size));

  await requestClose(page);
  await expect.poll(async () => (await calls(page, "plugin:window|destroy")).length).toBe(1);
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("failure branch: discard with a failing destroy closes the dialog, shows error.ipc_unavailable, keeps the draft, and a later close asks again", async ({ page }) => {
  // T-039 r1 #3 (settings-ui.md D): the window cannot do better than report and stay.
  const errors = pageErrors(page);
  await openDirty(page, { destroy: { reject: "destroy failed (fake)" } });
  await requestClose(page);
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();

  await dialog.getByTestId("settings-discard-confirm").click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  const alert = page.getByRole("alert");
  await expect(alert).toContainText(en("error.ipc_unavailable"));
  // The rejection text is never shown.
  await expect(alert).not.toContainText("destroy failed (fake)");
  expect(await calls(page, "plugin:window|destroy")).toEqual([
    { cmd: "plugin:window|destroy", args: { label: "settings" } },
  ]);
  // The draft is kept and still editable (the page is not left inert).
  await expect(field(page, "history.size")).toHaveValue("33");
  await field(page, "history.size").fill("34");
  await expect(field(page, "history.size")).toHaveValue("34");
  expect(await calls(page, "settings_save")).toEqual([]);

  // Still dirty: a later close asks again instead of closing.
  await requestClose(page);
  await expect(page.getByRole("alertdialog")).toBeVisible();
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("Escape in the discard dialog keeps editing: the dialog closes, the edit is kept, nothing is destroyed", async ({ page }) => {
  const errors = pageErrors(page);
  await openDirty(page);
  await requestClose(page);
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();
  await expect(dialog.getByTestId("settings-discard-keep")).toBeFocused();

  await page.keyboard.press("Escape");
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await expect(field(page, "history.size")).toHaveValue("33");
  await settle(page);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);

  // The page is usable again and the kept edit is what Save sends.
  await page.getByTestId("settings-save").click();
  await expect.poll(async () => (await calls(page, "settings_save")).length).toBe(1);
  const [save] = await calls(page, "settings_save");
  expect((save.args as { request: SaveRequest }).request.settings.history.size).toBe(33);
  expect(await calls(page, "plugin:window|destroy")).toEqual([]);
  expect(errors).toEqual([]);
});

test("failure branch: a rejected settings://focus listen never leaves an editable draft without the close guard", async ({ page }) => {
  // T-039 r1 #4b: the close guard is the data-loss path, so a failure of the (optional)
  // focus listener must not skip it. Either the draft does not load at all, or the
  // close-requested listener exists whenever a control can be edited.
  const errors = pageErrors(page);
  await installTauriMock(page, { rejectListen: ["settings://focus"] });
  // The listen failure is reported; once shown, the page's listener setup has finished.
  await bootPage(page, "/settings", page.getByRole("alert"));
  await expect(page.getByRole("alert")).toContainText(en("error.ipc_unavailable"));
  await settle(page);

  const controls = await page.locator("[data-field]").count();
  const guards = await listeners(page, "tauri://close-requested");
  expect(
    controls === 0 || guards > 0,
    `${controls} controls rendered with ${guards} tauri://close-requested listeners: an editable draft must be close-guarded`,
  ).toBe(true);
  expect(errors).toEqual([]);
});

test("failure branch: a settings://changed arriving before the close guard is registered never leaves an editable draft without the guard", async ({ page }) => {
  // T-039 review r2 Low 1 / T-045 (settings-ui.md D): the page registered
  // settings://changed (and settings://focus) before tauri://close-requested, so a save
  // from elsewhere arriving while the guard's listen was pending built an editable draft
  // with no guard. Hold that listen and send the event in the gap.
  const errors = pageErrors(page);
  await installTauriMock(page, { holdListen: ["tauri://close-requested"] });
  // Booted once the page asked for the held listen (nothing else shows the gap).
  await bootPage(page, "/settings", async () =>
    (await calls(page, "plugin:event|listen")).some(
      (call) => (call.args as { event?: string }).event === "tauri://close-requested",
    ),
  );
  expect(await listeners(page, "tauri://close-requested")).toBe(0);

  // A save from another window: core's view, edited.
  const view = firstRunView();
  view.first_run = false;
  view.settings.history.size = 7;
  await emit(page, "settings://changed", view);
  await settle(page);

  const controls = await page.locator("[data-field]").count();
  const guards = await listeners(page, "tauri://close-requested");
  expect(
    controls === 0 || guards > 0,
    `${controls} controls rendered with ${guards} tauri://close-requested listeners: an editable draft must be close-guarded`,
  ).toBe(true);

  // Once the guard is registered the page loads as usual, guarded.
  await releaseListen(page);
  await expect(field(page, "engine.kind")).toBeVisible();
  expect(await listeners(page, "tauri://close-requested")).toBeGreaterThan(0);
  expect(errors).toEqual([]);
});

// ---- (R) Every field rendered from the view and sent back unchanged ---------------------

/**
 * Every leaf differs from core's defaults (schema_version excepted: there is one), so a
 * control that rewrites its value on mount or on a tab switch changes the request.
 * Typed `Settings` and written out in full (no spread): a new Settings field fails to
 * compile here; the key shape is also checked at runtime against core's fixture.
 */
const NON_DEFAULT: Settings = {
  schema_version: 1,
  engine: "api",
  api: { base_url: "https://stt.example.com/v2", model: "whisper-fake-rt" },
  local_server: { base_url: "http://192.0.2.10:9000/v1", model: "local-fake-rt" },
  builtin_local: { model_id: "ggml-fake-small" },
  speech_language: "de",
  microphone: { id: "mic-fake-0001", name: "Fake USB Microphone" },
  hotkey: "Ctrl+Shift+F9",
  mode: "toggle",
  auto_paste: false,
  post_processing: {
    enabled: true,
    base_url: "https://llm.example.com/v1",
    model: "llm-fake-rt",
    prompt: "Fake round-trip prompt: fix punctuation only.",
  },
  history: { enabled: false, size: 42 },
  timeouts: {
    connect_s: 7,
    api_transcription_s: 45,
    local_server_s: 90,
    post_processing_s: 20,
    builtin_local_s: 150,
  },
  start_with_windows: true,
  ui_language: "ru",
  calls: {
    hotkey: "Ctrl+Shift+F10",
    last_combination: { record: false, subtitles: false },
    reminder: false,
    primary_language: "de",
    storage_root: "D:\\Fake\\Calls",
    earlier_roots: ["D:\\Fake\\OldCalls"],
    warned_hosts: ["stt.example.com"],
    indicator_position: { x: 120, y: 80 },
    subtitle_engine: "local_server",
    final_engine: "local_server",
    subtitle_window: {
      lines: 4,
      font_px: 24,
      opacity: 60,
      click_through: true,
      placement: { x: 40, y: 600, width: 900, height: 160 },
    },
  },
};

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

function isObject(v: unknown): v is Record<string, Json> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Key differences between `mine` and core's `def` (a null default accepts any value). */
function shapeDiff(def: unknown, mine: unknown, path = ""): string[] {
  if (!isObject(def)) return [];
  if (!isObject(mine)) return [`${path || "<root>"}: not an object`];
  const out: string[] = [];
  for (const k of Object.keys(def)) {
    const p = path ? `${path}.${k}` : k;
    if (!Object.hasOwn(mine, k)) out.push(`${p}: missing`);
    else out.push(...shapeDiff(def[k], mine[k], p));
  }
  for (const k of Object.keys(mine)) if (!Object.hasOwn(def, k)) out.push(`${path ? `${path}.` : ""}${k}: extra`);
  return out;
}

/** Leaf paths of `def` (a null counts as a leaf) whose value `mine` keeps unchanged. */
function unchangedLeaves(def: unknown, mine: unknown, path = ""): string[] {
  if (isObject(def) && isObject(mine)) {
    return Object.keys(def).flatMap((k) => unchangedLeaves(def[k], mine[k], path ? `${path}.${k}` : k));
  }
  return JSON.stringify(def) === JSON.stringify(mine) ? [path] : [];
}

/**
 * NON_DEFAULT with engine local_server (T-039 r1 #2), so the Engine tab renders the
 * engine.local_server.* controls. The spread is safe here: NON_DEFAULT itself is the
 * full typed literal, and the runtime shape and non-default checks run on this one too.
 */
const NON_DEFAULT_LOCAL_SERVER: Settings = { ...structuredClone(NON_DEFAULT), engine: "local_server" };

/**
 * NON_DEFAULT with engine builtin_local and a catalog model (T-045), so the Engine tab
 * renders the engine.builtin_local.model_id select. Same spread rule as above.
 */
const NON_DEFAULT_BUILTIN_LOCAL: Settings = {
  ...structuredClone(NON_DEFAULT),
  engine: "builtin_local",
  builtin_local: { model_id: "base" },
};

type RoundTripEngine = "api" | "local_server" | "builtin_local";

/**
 * What the control of each FieldId shows for `settings`: the wire value (a string for
 * inputs and selects, a boolean for checkboxes); key inputs are always empty (U3). A
 * control the page renders that is not listed here fails the test: add it here.
 */
function shownFor(settings: Settings, offered: readonly string[] = []): Record<string, string | boolean> {
  const modelId = settings.builtin_local.model_id;
  return {
    "engine.kind": settings.engine,
    "engine.api.base_url": settings.api.base_url,
    "engine.api.model": settings.api.model,
    "engine.api.key": "",
    "engine.local_server.base_url": settings.local_server.base_url,
    "engine.local_server.model": settings.local_server.model,
    "engine.local_server.key": "",
    // The select offers only downloaded models (I3); a saved model it does not offer
    // selects no option (value "") and stays in the draft.
    "engine.builtin_local.model_id": modelId !== null && offered.includes(modelId) ? modelId : "",
    "engine.speech_language": settings.speech_language ?? "auto",
    "recording.hotkey": settings.hotkey,
    // T-155: the Calls tab. An empty storage_root (null) shows "", a set one its text.
    "calls.hotkey": settings.calls.hotkey,
    "calls.reminder": settings.calls.reminder,
    "calls.primary_language": settings.calls.primary_language,
    "calls.storage_root": settings.calls.storage_root ?? "",
    // T-012: the saved device's id, listed or not ("(not connected)"); "" = system default.
    "recording.microphone": settings.microphone?.id ?? "",
    "recording.mode": settings.mode,
    "output.auto_paste": settings.auto_paste,
    "post_processing.enabled": settings.post_processing.enabled,
    "post_processing.base_url": settings.post_processing.base_url,
    "post_processing.model": settings.post_processing.model,
    "post_processing.key": "",
    "post_processing.prompt": settings.post_processing.prompt,
    "history.enabled": settings.history.enabled,
    "history.size": String(settings.history.size),
    "timeouts.connect": String(settings.timeouts.connect_s),
    "timeouts.api_transcription": String(settings.timeouts.api_transcription_s),
    "timeouts.local_server": String(settings.timeouts.local_server_s),
    "timeouts.post_processing": String(settings.timeouts.post_processing_s),
    "timeouts.builtin_local": String(settings.timeouts.builtin_local_s),
    "general.ui_language": settings.ui_language,
    "general.start_with_windows": settings.start_with_windows,
  };
}

/**
 * The controls each tab must render for engine api, local_server or builtin_local, in the
 * page's tab order (004 FR-001: Engine, Recording, Output, Post-processing, History, then T-155's Calls, General).
 */
function tabFieldsFor(engine: RoundTripEngine): Record<string, string[]> {
  const engineFields =
    engine === "builtin_local"
      ? ["engine.builtin_local.model_id"]
      : [`engine.${engine}.base_url`, `engine.${engine}.model`, `engine.${engine}.key`];
  return {
    engine: ["engine.kind", ...engineFields, "engine.speech_language"],
    recording: ["recording.hotkey", "recording.microphone", "recording.mode"],
    output: ["output.auto_paste"],
    post_processing: [
      "post_processing.enabled",
      "post_processing.base_url",
      "post_processing.model",
      "post_processing.key",
      "post_processing.prompt",
    ],
    history: ["history.enabled", "history.size"],
    // T-155 (settings-ui F): Calls sits between History and General.
    calls: ["calls.hotkey", "calls.reminder", "calls.primary_language", "calls.storage_root"],
    general: [
      "general.ui_language",
      "general.start_with_windows",
      "timeouts.connect",
      "timeouts.api_transcription",
      "timeouts.local_server",
      "timeouts.post_processing",
      "timeouts.builtin_local",
    ],
  };
}

async function expectTabShowsView(
  page: Page,
  name: string,
  tabFields: Record<string, string[]>,
  shown: Record<string, string | boolean>,
): Promise<void> {
  await tab(page, name).click();
  await expect(tab(page, name)).toHaveAttribute("aria-selected", "true");
  for (const id of tabFields[name]) await expect(field(page, id), `${name}: ${id} rendered`).toHaveCount(1);
  const rendered = await page
    .locator("[data-field]")
    .evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset.field ?? ""));
  for (const id of rendered) {
    expect(Object.hasOwn(shown, id), `${name}: control ${id} is rendered but this test does not know its value`).toBe(true);
    const value = shown[id];
    if (typeof value === "boolean") await expect(field(page, id), `${name}: ${id}`).toBeChecked({ checked: value });
    else await expect(field(page, id), `${name}: ${id}`).toHaveValue(value);
  }
}

/**
 * Acceptance 3 for `settings`: visit every tab, then an untouched Save. For engine
 * builtin_local, `localModels` is what local_models_list returns and `offered` the model
 * ids the select must offer.
 */
async function expectRoundTrip(
  page: Page,
  settings: Settings,
  engine: RoundTripEngine,
  models: { localModels?: MockOptions["localModels"]; offered?: string[] } = {},
): Promise<void> {
  const errors = pageErrors(page);
  expect(settings.engine).toBe(engine);
  const core = firstRunView().settings;
  expect(shapeDiff(core, settings), "the literal has core's Settings keys").toEqual([]);
  expect(unchangedLeaves(core, settings), "every leaf but schema_version differs from core's defaults").toEqual([
    "schema_version",
  ]);

  const view: SettingsView = {
    settings,
    keys: { transcription_api: true, local_server: true, post_processing: true },
    first_run: false,
    reset_notice: false,
    unavailable: false,
  };
  await open(page, "/settings", view, { localModels: models.localModels });

  const tabFields = tabFieldsFor(engine);
  const shown = shownFor(settings, models.offered);
  // Every tab of the page (T-021: six, Post-processing between Output and History; T-155: seven, Calls between History and General).
  const order = await page
    .getByRole("tab")
    .evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset.testid ?? ""));
  expect(order).toEqual(Object.keys(tabFields).map((name) => `tab-${name}`));
  for (const name of [...Object.keys(tabFields), "engine"]) {
    await expectTabShowsView(page, name, tabFields, shown);
  }

  await page.getByTestId("settings-save").click();
  await expect.poll(async () => (await calls(page, "settings_save")).length).toBe(1);
  const [save] = await calls(page, "settings_save");
  const request = (save.args as { request: SaveRequest }).request;
  expect(request.settings).toEqual(view.settings);
  expect(request.keys).toEqual({ transcription_api: "Untouched", local_server: "Untouched", post_processing: "Untouched" });
  expect(errors).toEqual([]);
}

test("every field of the release-1 tabs is rendered from the view and an untouched Save sends the view's settings unchanged with every key Untouched", async ({ page }) => {
  await expectRoundTrip(page, NON_DEFAULT, "api");
});

test("engine local_server: the engine.local_server base URL, model and key controls show the view and an untouched Save sends the view's settings unchanged with every key Untouched", async ({ page }) => {
  await expectRoundTrip(page, NON_DEFAULT_LOCAL_SERVER, "local_server");
});

test("engine builtin_local with the saved model downloaded: the model select shows it and an untouched Save sends the view's settings unchanged with every key Untouched", async ({ page }) => {
  await expectRoundTrip(page, NON_DEFAULT_BUILTIN_LOCAL, "builtin_local", {
    localModels: modelsWith("base", { kind: "downloaded" }),
    offered: ["base"],
  });
});

test("engine builtin_local with the saved model not downloaded: the select offers no model and an untouched Save still sends the saved model_id unchanged", async ({ page }) => {
  // R + I3: the option vanishing never rewrites the draft; core refuses the save
  // (model.not_downloaded), which the UI does not pre-empt.
  await expectRoundTrip(page, NON_DEFAULT_BUILTIN_LOCAL, "builtin_local", { offered: [] });
});

// ---- (L) A not-restored field without a control is named by its label --------------------

test("a partially_restored refusal naming engine.api.key while engine is local_server lists it by its label text in the form-level message", async ({ page }) => {
  const errors = pageErrors(page);
  const view = firstRunView();
  view.first_run = false;
  view.settings.engine = "local_server";
  view.keys.transcription_api = true;
  await open(page, "/settings", view);
  await expect(field(page, "engine.local_server.base_url")).toBeVisible();
  await queueSaveOutcome(page, {
    Refused: {
      errors: [{ field: "engine.local_server.key", code: "key.store_failed" }],
      form_error: {
        kind: "partially_restored",
        message: "settings.partially_restored",
        // Neither has a control on this page (the Engine tab): the API key (engine
        // local_server) and start-with-Windows (its control is on the General tab, T-034).
        not_restored: ["engine.api.key", "general.start_with_windows"],
      },
    },
  });

  await page.getByTestId("settings-save").click();
  const alert = page.getByRole("alert");
  await expect(alert).toContainText(en("settings.partially_restored"));
  await expect(field(page, "engine.api.key")).toHaveCount(0);
  await expect(alert).toContainText(en("settings.field_label.engine.api.key"));
  await expect(alert).toContainText(en("settings.field_label.general.start_with_windows"));
  // By label, never by the raw FieldId.
  await expect(alert).not.toContainText("engine.api.key");
  await expect(alert).not.toContainText("general.start_with_windows");
  expect(errors).toEqual([]);
});

test("a partially_restored refusal lists by label only the not_restored fields with no control on the page, and the list follows the controls the current tab renders", async ({ page }) => {
  // T-039 r1 #1 (invariant L): engine.api.key has a control on the Engine tab (engine
  // api), general.start_with_windows on the General tab (T-034).
  const errors = pageErrors(page);
  const view = apiView();
  view.keys.transcription_api = true;
  await open(page, "/settings", view);
  await expect(field(page, "engine.api.key")).toBeVisible();
  await queueSaveOutcome(page, {
    Refused: {
      errors: [{ field: "engine.local_server.key", code: "key.store_failed" }],
      form_error: {
        kind: "partially_restored",
        message: "settings.partially_restored",
        not_restored: ["engine.api.key", "general.start_with_windows"],
      },
    },
  });

  await page.getByTestId("settings-save").click();
  const alert = page.getByRole("alert");
  await expect(alert).toContainText(en("settings.partially_restored"));
  // T-178 (#201, U2/L closed): the region holds two lists. The not_restored list (L) is
  // scoped apart from the form-level error list (`settings-errors`), which names the
  // field errors whose control is not rendered (here engine.local_server.key,
  // key.store_failed, until the local_server engine renders its key control).
  const lists = alert.getByRole("list");
  const listed = lists.and(alert.locator(':not([data-testid="settings-errors"])')).getByRole("listitem");
  const errorItems = page.getByTestId("settings-errors").getByRole("listitem");
  const apiKeyLabel = en("settings.field_label.engine.api.key");
  const startLabel = en("settings.field_label.general.start_with_windows");
  const localKeyItem = `${en("settings.field_label.engine.local_server.key")} ${en("error.key.store_failed")}`;
  const localKey = field(page, "engine.local_server.key");

  // Engine tab: the API key has its control, so only start-with-Windows is listed; the
  // control keeps its field-level highlight. The local_server key has no control on the
  // api engine, so the form-level error list names it, by label and reason.
  await expect(listed).toHaveText([startLabel]);
  await expect(alert).not.toContainText(apiKeyLabel);
  await expect(field(page, "engine.api.key")).toHaveAttribute("aria-invalid", "true");
  await expect(localKey).toHaveCount(0);
  await expect(errorItems).toHaveText([localKeyItem]);
  await expect(lists).toHaveCount(2);

  // Recording tab: the API key control is gone, so its label joins the list.
  await tab(page, "recording").click();
  await expect(field(page, "engine.api.key")).toHaveCount(0);
  await expect(listed).toHaveText([apiKeyLabel, startLabel]);
  await expect(errorItems).toHaveText([localKeyItem]);
  await expect(lists).toHaveCount(2);

  // Back on Engine: the control is rendered again and leaves the list.
  await tab(page, "engine").click();
  await expect(field(page, "engine.api.key")).toHaveAttribute("aria-invalid", "true");
  await expect(listed).toHaveText([startLabel]);
  await expect(errorItems).toHaveText([localKeyItem]);
  await expect(lists).toHaveCount(2);

  // Same tab, another engine: the API key control is unmounted, so it is listed again.
  // The local_server key control renders now and carries its error itself, so the
  // form-level error list is gone (named exactly once).
  await field(page, "engine.kind").selectOption("local_server");
  await expect(field(page, "engine.api.key")).toHaveCount(0);
  await expect(listed).toHaveText([apiKeyLabel, startLabel]);
  await expect(localKey).toHaveAttribute("aria-invalid", "true");
  await expect(localKey).toHaveAccessibleDescription(en("error.key.store_failed"));
  await expect(page.getByTestId("settings-errors")).toHaveCount(0);
  await expect(lists).toHaveCount(1);

  // General tab (T-034): the start-with-Windows toggle is rendered, so it leaves the list
  // and carries the field-level highlight (settings.field.not_restored) instead. The
  // local_server key has no control here, so the form-level error list names it again.
  await tab(page, "general").click();
  const start = field(page, "general.start_with_windows");
  await expect(start).toHaveCount(1);
  await expect(start).toHaveAttribute("aria-invalid", "true");
  await expect(start).toHaveAccessibleDescription(en("settings.field.not_restored"));
  await expect(listed).toHaveText([apiKeyLabel]);
  await expect(errorItems).toHaveText([localKeyItem]);
  await expect(lists).toHaveCount(2);
  // By label, never by the raw FieldId.
  await expect(alert).not.toContainText("engine.local_server.key");
  await expect(alert).not.toContainText("engine.api.key");
  expect(errors).toEqual([]);
});

test("T-178 (U2/L closed): a refused field that is also not_restored and has no control on the tab is named once, by the not_restored list, not by the form-level error list", async ({ page }) => {
  const errors = pageErrors(page);
  const view = apiView();
  view.keys.transcription_api = true;
  await open(page, "/settings", view);
  await expect(field(page, "engine.api.key")).toBeVisible();
  await queueSaveOutcome(page, {
    Refused: {
      errors: [{ field: "general.start_with_windows", code: "autostart.failed" }],
      form_error: {
        kind: "partially_restored",
        message: "settings.partially_restored",
        not_restored: ["general.start_with_windows"],
      },
    },
  });

  await page.getByTestId("settings-save").click();
  const alert = page.getByRole("alert");
  await expect(alert).toContainText(en("settings.partially_restored"));
  const startLabel = en("settings.field_label.general.start_with_windows");
  // Engine tab: the toggle is not rendered; one list, one item, the label once.
  await expect(field(page, "general.start_with_windows")).toHaveCount(0);
  await expect(alert.getByRole("list")).toHaveCount(1);
  await expect(alert.getByRole("listitem")).toHaveText([startLabel]);
  await expect(page.getByTestId("settings-errors")).toHaveCount(0);
  await expect(alert).not.toContainText(en("error.autostart.failed"));
  expect(errors).toEqual([]);
});

// ---- (L) A refused field without a control is named at form level -----------------------
//
// T-120 r1 #1: core refuses on fields the tab shown has no control for (calls.hotkey; since
// T-155 its control is on the Calls tab, so it is listed here only while another tab is
// shown, and marked on the field when Calls is shown: e2e/settings-calls.spec.ts). A Refused FieldError whose field has no
// `[data-field]` control in the panel is listed in the form-level field-error list of
// T-178 (`settings-errors`, in the role=alert region) by `settings.field_label.<FieldId>`
// and `error.<code>`; a field with a control keeps its field-level message and is not
// listed.

test("failure branch: a Refused calls.hotkey hotkey.equals_dictation after a Recording-tab hotkey change is listed at form level by its label and error text, nothing is saved and no Saved status shows", async ({ page }) => {
  const errors = pageErrors(page);
  const view = apiView();
  await open(page, "/settings?tab=recording", view);
  await queueSaveOutcome(page, {
    Refused: { errors: [{ field: "calls.hotkey", code: "hotkey.equals_dictation" }], form_error: null },
  });

  const hotkey = field(page, "recording.hotkey");
  await hotkey.press("Control+Alt+R");
  await expect(hotkey).toHaveValue("Ctrl+Alt+R");
  await page.getByTestId("settings-save").click();

  // The edited hotkey reached core once (the UI does not validate, P-010).
  await expect.poll(async () => (await calls(page, "settings_save")).length).toBe(1);
  const [save] = await calls(page, "settings_save");
  expect((save.args as { request: SaveRequest }).request.settings.hotkey).toBe("Ctrl+Alt+R");

  // calls.hotkey has no control on the Recording tab (its control is on Calls, T-155): it is listed at form level.
  await expect(field(page, "calls.hotkey")).toHaveCount(0);
  const refused = page.getByTestId("settings-errors");
  await expect(refused.getByRole("listitem")).toHaveText([
    `${en("settings.field_label.calls.hotkey")} ${en("error.hotkey.equals_dictation")}`,
  ]);
  // By label, never by the raw FieldId or code.
  await expect(refused).not.toContainText("calls.hotkey");
  await expect(refused).not.toContainText("hotkey.equals_dictation");
  // The dictation hotkey control is not the refused field: no highlight there.
  await expect(hotkey).not.toHaveAttribute("aria-invalid", "true");
  await expect(hotkey).toHaveValue("Ctrl+Alt+R"); // draft kept
  await expect(page.getByRole("status").filter({ hasText: en("settings.saved") })).toHaveCount(0);

  // Nothing was saved and nothing announced.
  expect(await storedView(page)).toEqual(view);
  expect(await emitted(page, "settings://changed")).toEqual([]);
  expect(errors).toEqual([]);
});

test("a Refused field error is listed at form level only while its field has no control on the page, and a later Saved clears the list", async ({ page }) => {
  const errors = pageErrors(page);
  await open(page, "/settings?tab=recording", apiView());
  await queueSaveOutcome(page, {
    Refused: { errors: [{ field: "engine.api.base_url", code: "required" }], form_error: null },
  });
  await page.getByTestId("settings-save").click();

  const listed = page.getByTestId("settings-errors").getByRole("listitem");
  const entry = `${en("settings.field_label.engine.api.base_url")} ${en("error.required")}`;
  // Recording tab: the base URL control is on the Engine tab, so it is listed.
  await expect(listed).toHaveText([entry]);

  // Engine tab: the control is rendered and carries the field-level message instead.
  await tab(page, "engine").click();
  const url = field(page, "engine.api.base_url");
  await expect(url).toHaveAttribute("aria-invalid", "true");
  await expect(listed).toHaveCount(0);

  // Back on Recording: listed again.
  await tab(page, "recording").click();
  await expect(listed).toHaveText([entry]);

  // The next outcome replaces the refusal: a Saved leaves nothing listed.
  await page.getByTestId("settings-save").click();
  await expect(page.getByRole("status").filter({ hasText: en("settings.saved") })).toBeVisible();
  await expect(listed).toHaveCount(0);
  expect(errors).toEqual([]);
});
