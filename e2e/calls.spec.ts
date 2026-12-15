// T-143 red e2e: the Calls page (spec 007 FR-033, FR-034, FR-036, FR-046; contracts/ipc.md
// calls_* commands; T-143 Acceptance 1 to 7) over the one IPC mock (e2e/support/tauriMock.ts).
// Payloads are core's (e2e/fixtures/calls-wire.json, pinned by
// storage::tests::calls_wire_fixture_matches_core); every case is derived from it by the
// mock's helpers (D7), never hand-written.
//
// Locator contract this spec adds (the developer implements the page against it):
// - the route `/calls`, run in the window labelled `calls`; it calls `settings_get` (language
//   from `settings.ui_language`, hotkey from `settings.calls.hotkey`), `calls_list`, and listens
//   to `calls://changed`, `calls://open`, `settings://changed`;
// - root element, test id `calls-page`, present as soon as the page has booted;
// - `call-list` holds one `call-row` per call, in `calls_list` order (never re-sorted); a row
//   holds `call-title` (wire text), `call-date` ("DD.MM.YYYY HH:MM" from the written startedAt),
//   `call-duration` ("MM:SS", "H:MM:SS", "—" for null), `call-state` (calls.state.<state>),
//   for a failed call `call-reason` (calls.failed.<reason>), and `call-actions`, a container
//   of the row's action buttons in actionsFor(state) order, named by the catalog (calls.copy,
//   calls.export_md, calls.export_json, calls.open_folder, calls.delete);
// - a row of a non-damaged call has a button `call-select` that opens its detail
//   (`calls_get { root, id }`); a damaged row has none (calls_get is ioFailed for it);
// - `call-empty` (calls.empty with {hotkey}) only when the list has no calls; one
//   `call-root-unavailable` (calls.root_unavailable with {root}) per unavailable root;
// - `call-detail` holds one `call-line` per line, each with `line-time` ("MM:SS"/"H:MM:SS" of
//   startMs), `speaker-swatch` (a coloured element, distinct background per speaker id),
//   `line-speaker` (speakers[].name) and `line-text` (the text as a text node, matches in <mark>);
//   a search input labelled calls.search filters nothing (all lines stay) and marks matches;
//   zero matches over a non-empty query shows calls.no_matches;
// - an action failure shows one element with role `alert` holding the catalog text of
//   calls.error.io.<reason> (D4); a cancelled export ({saved: false}) shows none.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { bootPage, expect, test } from "./support/boot";
import {
  calls,
  callsDetail,
  callsDetailWithTexts,
  callsEmptyList,
  callsError,
  callsList,
  callsListAll,
  callsListRu,
  emit,
  firstRunView,
  installTauriMock,
  listeners,
  queueCallsResult,
  setCallsList,
  type CallDetail,
  type CallList,
} from "./support/tauriMock";

type Lang = "en" | "ru";
type Messages = Record<string, string>;
const CATALOG: Record<Lang, Messages> = {
  en: JSON.parse(readFileSync(new URL("../i18n/en.json", import.meta.url), "utf8")) as Messages,
  ru: JSON.parse(readFileSync(new URL("../i18n/ru.json", import.meta.url), "utf8")) as Messages,
};

/** The catalog text of `id` in `lang` with `{name}` placeholders filled; a missing text fails here. */
function msg(lang: Lang, id: string, args: Record<string, string> = {}): string {
  const text = CATALOG[lang][id];
  if (typeof text !== "string" || text === "") throw new Error(`i18n/${lang}.json has no text for ${id}`);
  return text.replace(/\{([a-z][a-z0-9_]*)\}/g, (whole, name: string) => (Object.hasOwn(args, name) ? args[name] : whole));
}
const en = (id: string, args?: Record<string, string>) => msg("en", id, args);
const ru = (id: string, args?: Record<string, string>) => msg("ru", id, args);

const HOTKEY = "Ctrl+Alt+K"; // not the default of the settings fixture: the page must read settings_get
const READY = { root: "C:\\Calls", id: "2026-10-29_100000" };

interface OpenOptions {
  list?: CallList;
  detail?: CallDetail;
  lang?: Lang;
}

async function openCalls(page: Page, options: OpenOptions = {}): Promise<void> {
  const view = firstRunView();
  view.settings.ui_language = options.lang ?? "en";
  view.settings.calls.hotkey = HOTKEY;
  await installTauriMock(page, {
    view,
    callsList: options.list ?? callsListAll(),
    callsDetail: options.detail ?? callsDetail(),
    windowLabel: "calls",
  });
  await bootPage(page, "/calls", page.getByTestId("calls-page"));
}

const rows = (page: Page) => page.getByTestId("call-row");
const readyRow = (page: Page) => rows(page).filter({ hasText: "Weekly sync" });
const alert = (page: Page) => page.getByRole("alert");

async function openReadyDetail(page: Page): Promise<void> {
  await readyRow(page).getByTestId("call-select").click();
  await expect(page.getByTestId("call-detail")).toBeVisible();
}

/** Lets the page's pending microtasks and a frame settle without a timer (for "nothing shown"). */
async function settle(page: Page): Promise<void> {
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
}

test("AC-1: 3 calls show newest first, in core order, with title, date and time, duration and state", async ({ page }) => {
  const list = callsList(3);
  await openCalls(page, { list });
  await expect(rows(page)).toHaveCount(3);
  const expected = [
    { title: "Call 30.10 14:05", date: "30.10.2026 14:05", duration: "—", state: en("calls.state.recording") },
    { title: "Call 30.10 13:00", date: "30.10.2026 13:00", duration: "30:00", state: en("calls.state.queued") },
    { title: "Call 30.10 12:00", date: "30.10.2026 12:00", duration: "40:00", state: en("calls.state.transcribing") },
  ];
  expect(list.calls.map((c) => c.title)).toEqual(expected.map((e) => e.title)); // the fixture is what the table says
  for (const [i, want] of expected.entries()) {
    const row = rows(page).nth(i);
    await expect(row.getByTestId("call-title")).toHaveText(want.title);
    await expect(row.getByTestId("call-date")).toHaveText(want.date);
    await expect(row.getByTestId("call-duration")).toHaveText(want.duration);
    await expect(row.getByTestId("call-state")).toHaveText(want.state);
  }
  expect((await calls(page, "calls_list")).length).toBeGreaterThanOrEqual(1);
});

test("AC-1 D1: the rows follow calls_list order verbatim, even when it is not newest first", async ({ page }) => {
  const list = callsList(3);
  list.calls.reverse(); // oldest first: any client-side sort would put 14:05 back on top
  await openCalls(page, { list });
  await expect(rows(page)).toHaveCount(3);
  await expect(page.getByTestId("call-title")).toHaveText(["Call 30.10 12:00", "Call 30.10 13:00", "Call 30.10 14:05"]);
});

test("AC-1 D2: the date and time are the written digits of startedAt, not converted", async ({ page }) => {
  const list = callsList(2);
  list.calls[0].startedAt = "2026-10-30T23:30:00+03:00"; // a Date conversion moves this on any other zone
  list.calls[1].startedAt = "2026-12-31T23:59:59-05:00";
  await openCalls(page, { list });
  await expect(page.getByTestId("call-date")).toHaveText(["30.10.2026 23:30", "31.12.2026 23:59"]);
});

test("AC-2: every state badge appears (12 rows), failed with each reason, recovered and damaged", async ({ page }) => {
  const list = callsListAll();
  expect(list.calls).toHaveLength(12);
  await openCalls(page, { list });
  await expect(rows(page)).toHaveCount(12);
  const failedIds: Record<string, string> = {
    key: "calls.failed.key",
    network: "calls.failed.network",
    timeout: "calls.failed.timeout",
    provider: "calls.failed.provider",
    storage: "calls.failed.storage",
    engineNotSetUp: "calls.failed.engine_not_set_up",
  };
  for (const [i, call] of list.calls.entries()) {
    const row = rows(page).nth(i);
    await expect(row.getByTestId("call-state")).toHaveText(en(`calls.state.${call.state}`));
    if (call.state === "failed") {
      await expect(row.getByTestId("call-reason")).toHaveText(en(failedIds[call.failReason as string]));
    } else {
      await expect(row.getByTestId("call-reason")).toHaveCount(0);
    }
  }
  await expect(rows(page).filter({ hasText: "Recovered after a crash" })).toHaveCount(1);
  await expect(rows(page).filter({ hasText: en("calls.state.queued") })).toHaveCount(1);
  await expect(page.getByTestId("call-reason")).toHaveText([
    en("calls.failed.key"),
    en("calls.failed.network"),
    en("calls.failed.timeout"),
    en("calls.failed.provider"),
    en("calls.failed.storage"),
    en("calls.failed.engine_not_set_up"),
  ]);
});

test("AC-2 D3: a damaged row offers Open folder and Delete only and does not open to detail", async ({ page }) => {
  await openCalls(page);
  const damaged = rows(page).filter({ hasText: en("calls.state.damaged") });
  await expect(damaged).toHaveCount(1);
  await expect(damaged.getByTestId("call-actions").getByRole("button")).toHaveText([
    en("calls.open_folder"),
    en("calls.delete"),
  ]);
  await expect(damaged.getByTestId("call-select")).toHaveCount(0);
  // The same page: a ready row has the full set, a recording row only Open folder.
  await expect(readyRow(page).getByTestId("call-actions").getByRole("button")).toHaveText([
    en("calls.copy"),
    en("calls.export_md"),
    en("calls.export_json"),
    en("calls.transcribe_again"),
    en("calls.open_folder"),
    en("calls.delete"),
  ]);
  await expect(rows(page).first().getByTestId("call-actions").getByRole("button")).toHaveText([
    en("calls.open_folder"),
  ]);
});

test("AC-3: an empty list shows 'No calls yet' with the hotkey from settings, and the unavailable-root line", async ({ page }) => {
  await openCalls(page, { list: callsEmptyList() });
  await expect(page.getByTestId("call-empty")).toHaveText(en("calls.empty", { hotkey: HOTKEY }));
  await expect(page.getByTestId("call-empty")).toContainText("No calls yet");
  await expect(page.getByTestId("call-root-unavailable")).toHaveText(en("calls.root_unavailable", { root: "E:\\Gone" }));
  await expect(rows(page)).toHaveCount(0);
});

test("AC-3: a non-empty list shows no empty-state line, and still shows the unavailable root", async ({ page }) => {
  await openCalls(page, { list: callsList(1) });
  await expect(rows(page)).toHaveCount(1);
  await expect(page.getByTestId("call-empty")).toHaveCount(0);
  await expect(page.getByTestId("call-root-unavailable")).toHaveText(en("calls.root_unavailable", { root: "E:\\Gone" }));
});

test("AC-4: the detail shows time, speaker colour and label, and text", async ({ page }) => {
  await openCalls(page);
  await openReadyDetail(page);
  expect((await calls(page, "calls_get")).map((c) => c.args)).toEqual([READY]);
  const lines = page.getByTestId("call-line");
  await expect(lines).toHaveCount(2);
  await expect(page.getByTestId("line-time")).toHaveText(["00:00", "00:01"]);
  await expect(page.getByTestId("line-speaker")).toHaveText(["Me", "Other party"]);
  await expect(page.getByTestId("line-text")).toHaveText(["Hello there", "Hi"]);
  const colours = await page
    .getByTestId("speaker-swatch")
    .evaluateAll((els) => els.map((el) => getComputedStyle(el).backgroundColor));
  expect(colours).toHaveLength(2);
  expect(colours[0]).not.toBe(colours[1]);
  for (const colour of colours) expect(colour).not.toBe("rgba(0, 0, 0, 0)");
});

test("AC-5: a search for 'contract' highlights the matches in <mark> and keeps every line", async ({ page }) => {
  await openCalls(page, { detail: callsDetailWithTexts(["We sign the Contract today", "Hi"]) });
  await openReadyDetail(page);
  await page.getByLabel(en("calls.search")).fill("contract");
  const first = page.getByTestId("call-line").first();
  await expect(first.locator("mark")).toHaveCount(1);
  await expect(first.locator("mark")).toHaveText("Contract"); // original case kept
  await expect(page.getByTestId("call-line")).toHaveCount(2);
  await expect(page.getByTestId("line-text")).toHaveText(["We sign the Contract today", "Hi"]);
  await expect(page.getByText(en("calls.no_matches"))).toHaveCount(0);
});

test("AC-5: an unmatched search shows 'No matches' and no marks", async ({ page }) => {
  await openCalls(page, { detail: callsDetailWithTexts(["We sign the Contract today", "Hi"]) });
  await openReadyDetail(page);
  await expect(page.getByText(en("calls.no_matches"))).toHaveCount(0);
  await page.getByLabel(en("calls.search")).fill("zzz");
  await expect(page.getByText(en("calls.no_matches"))).toBeVisible();
  await expect(page.locator("mark")).toHaveCount(0);
});

test("AC-5 D5: transcript text reaches the page as text, never as markup", async ({ page }) => {
  await openCalls(page, { detail: callsDetailWithTexts(["<b>bold</b> contract <img src=x onerror=alert(1)>", "Hi"]) });
  await openReadyDetail(page);
  await page.getByLabel(en("calls.search")).fill("contract");
  const first = page.getByTestId("call-line").first();
  await expect(first.getByTestId("line-text")).toHaveText("<b>bold</b> contract <img src=x onerror=alert(1)>");
  await expect(first.locator("b, img")).toHaveCount(0);
  await expect(first.locator("mark")).toHaveText("contract");
});

test("AC-6: Copy invokes calls_copy_markdown { root, id } of that row", async ({ page }) => {
  await openCalls(page);
  await readyRow(page).getByRole("button", { name: en("calls.copy") }).click();
  await expect.poll(async () => (await calls(page, "calls_copy_markdown")).map((c) => c.args)).toEqual([READY]);
  await settle(page);
  await expect(alert(page)).toHaveCount(0);
});

test("AC-6 failure branch: an export refused with ioFailed access_denied shows the access_denied text", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await expect(alert(page)).toHaveCount(0); // nothing is shown before the refusal
  await queueCallsResult(page, "calls_export", { reject: callsError("ioFailed") });
  await readyRow(page).getByRole("button", { name: en("calls.export_md") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.access_denied"));
  expect((await calls(page, "calls_export")).map((c) => c.args)).toEqual([{ ...READY, format: "md" }]);
});

test("AC-6 failure branch: a refused copy shows its reason too", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await queueCallsResult(page, "calls_copy_markdown", { reject: { code: "ioFailed", reason: "disk_full" } });
  await readyRow(page).getByRole("button", { name: en("calls.copy") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.disk_full"));
});

test("AC-6 D4: an unknown reason shows the 'other' text, not the raw word", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await queueCallsResult(page, "calls_export", { reject: { code: "ioFailed", reason: "relative" } });
  await readyRow(page).getByRole("button", { name: en("calls.export_json") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.other"));
  expect((await calls(page, "calls_export")).map((c) => c.args)).toEqual([{ ...READY, format: "json" }]);
});

test("AC-6 D4: a cancelled export (saved: false) shows nothing", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await queueCallsResult(page, "calls_export", { outcome: { saved: false } });
  await readyRow(page).getByRole("button", { name: en("calls.export_md") }).click();
  await expect.poll(async () => (await calls(page, "calls_export")).length).toBe(1);
  await settle(page);
  await expect(alert(page)).toHaveCount(0);
});

test("AC-6 failure branch: a refused Open folder shows its reason", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await expect(alert(page)).toHaveCount(0);
  await queueCallsResult(page, "calls_open_folder", { reject: { code: "ioFailed", reason: "missing" } });
  await readyRow(page).getByRole("button", { name: en("calls.open_folder") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.missing"));
  expect((await calls(page, "calls_open_folder")).map((c) => c.args)).toEqual([READY]);
});

// T-255 failure branch: a notFound and a rejection that is not a CallError never name a folder:
// nothing is known to have touched one. A non-CallError rejection shows the base id calls.error.io
// (decisions #377: EN "Could not complete the action.", RU "Не удалось выполнить действие."); since
// T-154 (decisions #422 Q4) a notFound shows its own calls.error.not_found ("This call is no longer
// available."). Each test is red on the id it expects, and keeps the negative (/folder/i, /папк/i),
// which does not depend on what the catalog says; the exact texts are pinned in view.test.ts.
const BASE_ACTIONS = [
  { cmd: "calls_copy_markdown", label: "calls.copy", args: READY },
  { cmd: "calls_export", label: "calls.export_md", args: { ...READY, format: "md" } },
  { cmd: "calls_open_folder", label: "calls.open_folder", args: READY },
] as const;

const BASE_REJECTIONS = [
  { name: "notFound", id: "calls.error.not_found", reject: () => callsError("notFound") },
  { name: "a non-CallError rejection", id: "calls.error.io", reject: () => "ipc refused: command not allowed" },
] as const;

for (const lang of ["en", "ru"] as const) {
  const text = lang === "en" ? en : ru;
  const folder = lang === "en" ? /folder/i : /папк/i;
  for (const action of BASE_ACTIONS) {
    for (const rejection of BASE_REJECTIONS) {
      test(`T-255 failure branch (${lang}): ${action.cmd} rejected with ${rejection.name} shows ${rejection.id}, naming no folder`, async ({ page }) => {
        await openCalls(page, { lang, list: lang === "ru" ? callsListRu() : callsListAll() });
        await expect(readyRow(page)).toBeVisible();
        await expect(alert(page)).toHaveCount(0); // nothing is shown before the refusal
        await queueCallsResult(page, action.cmd, { reject: rejection.reject() });
        await readyRow(page).getByRole("button", { name: text(action.label) }).click();
        await expect(alert(page)).toHaveText(text(rejection.id));
        await expect(alert(page)).not.toContainText(folder);
        expect((await calls(page, action.cmd)).map((c) => c.args)).toEqual([action.args]);
      });
    }
  }
}

test("AC-4 failure branch: a refused calls_get shows its reason and no detail", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await expect(alert(page)).toHaveCount(0);
  await queueCallsResult(page, "calls_get", { reject: { code: "ioFailed", reason: "access_denied" } });
  await readyRow(page).getByTestId("call-select").click();
  await expect(alert(page)).toHaveText(en("calls.error.io.access_denied"));
  await expect(page.getByTestId("call-detail")).toHaveCount(0);
});

test("AC-1 failure branch: a refused calls_list (refetch after calls://changed) shows its reason", async ({ page }) => {
  await openCalls(page);
  await expect(rows(page)).toHaveCount(12);
  await expect(alert(page)).toHaveCount(0);
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await queueCallsResult(page, "calls_list", { reject: { code: "ioFailed", reason: "disk_full" } });
  await emit(page, "calls://changed", READY);
  await expect(alert(page)).toHaveText(en("calls.error.io.disk_full"));
});

test("AC-1 failure branch: after a refused calls_list, the next successful refetch clears the alert and shows the list", async ({ page }) => {
  await openCalls(page);
  await expect(rows(page)).toHaveCount(12);
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await queueCallsResult(page, "calls_list", { reject: { code: "ioFailed", reason: "disk_full" } });
  await emit(page, "calls://changed", READY);
  await expect(alert(page)).toHaveText(en("calls.error.io.disk_full"));
  await setCallsList(page, callsList(2));
  await emit(page, "calls://changed", READY);
  await expect(rows(page)).toHaveCount(2);
  await expect(alert(page)).toHaveCount(0);
});

test("AC-4 failure branch: after a refused calls_get, a successful detail refetch (calls://changed) clears the alert and shows the detail", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await queueCallsResult(page, "calls_get", { reject: { code: "ioFailed", reason: "access_denied" } });
  await readyRow(page).getByTestId("call-select").click();
  await expect(alert(page)).toHaveText(en("calls.error.io.access_denied"));
  await emit(page, "calls://changed", READY);
  await expect(page.getByTestId("call-detail")).toBeVisible();
  await expect(alert(page)).toHaveCount(0);
});

test("a refused action's alert is not cleared by a later successful list refetch", async ({ page }) => {
  await openCalls(page);
  await expect(readyRow(page)).toBeVisible();
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await queueCallsResult(page, "calls_copy_markdown", { reject: { code: "ioFailed", reason: "disk_full" } });
  await readyRow(page).getByRole("button", { name: en("calls.copy") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.disk_full"));
  await setCallsList(page, callsList(2));
  await emit(page, "calls://changed", READY);
  await expect(rows(page)).toHaveCount(2);
  await expect(alert(page)).toHaveText(en("calls.error.io.disk_full"));
});

test("AC-6: Open folder invokes calls_open_folder { root, id } of the damaged row's own root", async ({ page }) => {
  await openCalls(page);
  const damaged = rows(page).filter({ hasText: en("calls.state.damaged") });
  await damaged.getByRole("button", { name: en("calls.open_folder") }).click();
  await expect
    .poll(async () => (await calls(page, "calls_open_folder")).map((c) => c.args))
    .toEqual([{ root: "D:\\Old calls", id: "2026-10-26_081507-2" }]);
});

test("AC-7: RU renders: damaged title as core wrote it, state, actions and the root line", async ({ page }) => {
  await openCalls(page, { lang: "ru", list: callsListRu() });
  const damaged = rows(page).filter({ hasText: ru("calls.state.damaged") });
  await expect(damaged).toHaveCount(1);
  await expect(damaged.getByTestId("call-title")).toHaveText("Звонок 26.10 08:15");
  await expect(damaged.getByTestId("call-actions").getByRole("button")).toHaveText([
    ru("calls.open_folder"),
    ru("calls.delete"),
  ]);
  await expect(rows(page).filter({ hasText: ru("calls.state.recovered") })).toHaveCount(1);
  await expect(page.getByTestId("call-reason").first()).toHaveText(ru("calls.failed.key"));
  await expect(page.getByTestId("call-root-unavailable")).toHaveText(ru("calls.root_unavailable", { root: "E:\\Gone" }));
});

test("AC-7: RU renders the empty list with the hotkey", async ({ page }) => {
  await openCalls(page, { lang: "ru", list: callsEmptyList() });
  await expect(page.getByTestId("call-empty")).toHaveText(ru("calls.empty", { hotkey: HOTKEY }));
});

test("AC-7: RU renders the detail search texts", async ({ page }) => {
  await openCalls(page, { lang: "ru", list: callsListRu() });
  await readyRow(page).getByTestId("call-select").click();
  await page.getByLabel(ru("calls.search")).fill("zzz");
  await expect(page.getByText(ru("calls.no_matches"))).toBeVisible();
});

test("D8: calls://changed refetches the list", async ({ page }) => {
  await openCalls(page);
  await expect(rows(page)).toHaveCount(12);
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await setCallsList(page, callsList(2));
  await emit(page, "calls://changed", READY);
  await expect(rows(page)).toHaveCount(2);
});

test("D8: calls://changed for the open call refetches its detail", async ({ page }) => {
  await openCalls(page);
  await openReadyDetail(page);
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await emit(page, "calls://changed", READY);
  await expect.poll(async () => (await calls(page, "calls_get")).length).toBe(2);
});

test("D8: calls://open selects that call", async ({ page }) => {
  await openCalls(page);
  await expect(rows(page)).toHaveCount(12);
  await expect.poll(() => listeners(page, "calls://open")).toBeGreaterThan(0);
  await emit(page, "calls://open", READY);
  await expect(page.getByTestId("call-detail")).toBeVisible();
  expect((await calls(page, "calls_get")).map((c) => c.args)).toEqual([READY]);
});

test("D8: settings://changed with another language re-renders and refetches the list", async ({ page }) => {
  await openCalls(page);
  await expect(rows(page).first().getByTestId("call-state")).toHaveText(en("calls.state.recording"));
  await expect.poll(() => listeners(page, "settings://changed")).toBeGreaterThan(0);
  const before = (await calls(page, "calls_list")).length;
  const view = firstRunView();
  view.settings.ui_language = "ru";
  view.settings.calls.hotkey = HOTKEY;
  await setCallsList(page, callsListRu());
  await emit(page, "settings://changed", view);
  await expect(rows(page).first().getByTestId("call-state")).toHaveText(ru("calls.state.recording"));
  await expect(rows(page).filter({ hasText: "Звонок 26.10 08:15" })).toHaveCount(1);
  expect((await calls(page, "calls_list")).length).toBeGreaterThan(before);
});

// ---- T-154: inline rename of the title and the speakers, delete with confirmation ----------
//
// Locator contract this block adds (the developer implements the page against it):
// - the detail's heading is the `h2` of `call-detail`; its Rename button is `call-rename` (text
//   calls.rename), shown only when canRename(state); `call-speakers` holds one `speaker-rename`
//   button (text calls.rename) per speaker, in `speakers` order, under the same rule; no list row
//   has a Rename button (decisions #422 Q1);
// - a Rename button opens an inline editor: a text input labelled calls.rename_title_label (title)
//   or calls.rename_speaker_label (speaker), prefilled with the current wire name, and buttons
//   calls.rename_save and calls.rename_cancel; Enter = Save; Escape = Cancel; Cancel and Escape
//   send nothing;
// - the name is handed to the shell exactly as typed (no trim, no validation: core decides);
//   on success the editor closes and the shown names come from the shell's answer; on a refusal
//   the editor stays open with the typed text and the page's one role=alert shows the mapped text;
// - Delete (a row's calls.delete) opens a modal role=alertdialog with calls.delete_confirm and the
//   buttons calls.delete_keep and calls.delete; Keep and Escape send nothing; Delete sends one
//   calls_delete { root, id }, then the page refetches the list; a deleted open call closes its detail.
const RECORDING_ROW = 0;
const READY_ROW = 3;
const DAMAGED_ROW = 11;
const heading = (page: Page) => page.getByTestId("call-detail").getByRole("heading", { level: 2 });
const rowTitle = (page: Page, n: number) => rows(page).nth(n).getByTestId("call-title");
const lineSpeakers = (page: Page) => page.getByTestId("line-speaker");

const LANGS = [
  { lang: "en", t: en },
  { lang: "ru", t: ru },
] as const;

async function openLang(page: Page, lang: Lang): Promise<void> {
  await openCalls(page, { lang, list: lang === "ru" ? callsListRu() : callsListAll() });
}

async function startTitleEdit(page: Page, t: typeof en): Promise<ReturnType<Page["getByLabel"]>> {
  await openReadyDetail(page);
  await page.getByTestId("call-rename").click();
  const input = page.getByLabel(t("calls.rename_title_label"));
  await expect(input).toBeVisible();
  return input;
}

for (const { lang, t } of LANGS) {
  test(`T-154 (1) (${lang}): renaming the title sends calls_rename with the text exactly as typed; heading and row show the returned title`, async ({ page }) => {
    await openLang(page, lang);
    const input = await startTitleEdit(page, t);
    await expect(input).toHaveValue("Weekly sync"); // prefilled with the current wire title
    await input.fill("Weekly sync 2");
    await input.press("Enter");
    await expect(heading(page)).toHaveText("Weekly sync 2");
    await expect(rowTitle(page, READY_ROW)).toHaveText("Weekly sync 2");
    expect((await calls(page, "calls_rename")).map((c) => c.args)).toEqual([{ ...READY, title: "Weekly sync 2" }]);
    await expect(page.getByLabel(t("calls.rename_title_label"))).toHaveCount(0); // the editor closed
    await expect(alert(page)).toHaveCount(0);
  });

  test(`T-154 (2) (${lang}): renaming speaker s1 sends calls_rename_speaker; every s1 line label shows the new name`, async ({ page }) => {
    await openLang(page, lang);
    await openReadyDetail(page);
    await expect(lineSpeakers(page)).toHaveText(["Me", "Other party"]);
    await page.getByTestId("call-speakers").getByTestId("speaker-rename").nth(1).click();
    const input = page.getByLabel(t("calls.rename_speaker_label"));
    await expect(input).toHaveValue("Other party");
    await input.fill("Colleague");
    await page.getByRole("button", { name: t("calls.rename_save") }).click();
    await expect(lineSpeakers(page)).toHaveText(["Me", "Colleague"]);
    expect((await calls(page, "calls_rename_speaker")).map((c) => c.args)).toEqual([
      { ...READY, speaker: "s1", name: "Colleague" },
    ]);
    await expect(page.getByLabel(t("calls.rename_speaker_label"))).toHaveCount(0);
    await expect(alert(page)).toHaveCount(0);
  });
}

test("T-154 (1) invariant: the page sends the title untrimmed and unvalidated (core's check_name decides)", async ({ page }) => {
  await openCalls(page);
  const input = await startTitleEdit(page, en);
  await input.fill("  Padded  ");
  await page.getByRole("button", { name: en("calls.rename_save") }).click();
  await expect.poll(async () => (await calls(page, "calls_rename")).map((c) => c.args)).toEqual([
    { ...READY, title: "  Padded  " },
  ]);
  await expect(heading(page)).toHaveText("Padded"); // the shown text is the shell's answer; whitespace folds in the DOM only
});

for (const { lang, t } of LANGS) {
  test(`T-154 (3) failure branch (${lang}): calls_rename refused with emptyName keeps the old title, the editor open, and shows calls.error.empty_name`, async ({ page }) => {
    await openLang(page, lang);
    const input = await startTitleEdit(page, t);
    await expect(alert(page)).toHaveCount(0); // nothing is shown before the refusal
    await queueCallsResult(page, "calls_rename", { reject: callsError("emptyName") });
    await input.fill("   ");
    await input.press("Enter");
    await expect(alert(page)).toHaveText(t("calls.error.empty_name"));
    expect((await calls(page, "calls_rename")).map((c) => c.args)).toEqual([{ ...READY, title: "   " }]);
    await expect(heading(page)).toHaveText("Weekly sync");
    await expect(rowTitle(page, READY_ROW)).toHaveText("Weekly sync");
    await expect(page.getByLabel(t("calls.rename_title_label"))).toHaveValue("   "); // still open, typed text kept
    await expect(page.getByTestId("calls-page")).not.toContainText("emptyName");
  });

  test(`T-154 (3) failure branch (${lang}): calls_rename_speaker refused with emptyName keeps the old name, the editor open, and shows calls.error.empty_name`, async ({ page }) => {
    await openLang(page, lang);
    await openReadyDetail(page);
    await page.getByTestId("call-speakers").getByTestId("speaker-rename").first().click();
    const input = page.getByLabel(t("calls.rename_speaker_label"));
    await expect(alert(page)).toHaveCount(0);
    await queueCallsResult(page, "calls_rename_speaker", { reject: callsError("emptyName") });
    await input.fill("   ");
    await input.press("Enter");
    await expect(alert(page)).toHaveText(t("calls.error.empty_name"));
    expect((await calls(page, "calls_rename_speaker")).map((c) => c.args)).toEqual([
      { ...READY, speaker: "me", name: "   " },
    ]);
    await expect(lineSpeakers(page)).toHaveText(["Me", "Other party"]);
    await expect(page.getByLabel(t("calls.rename_speaker_label"))).toHaveValue("   ");
    await expect(page.getByTestId("calls-page")).not.toContainText("emptyName");
  });
}

test("T-154 (3) failure branch: after a refusal the next successful rename closes the editor and clears the alert", async ({ page }) => {
  await openCalls(page);
  const input = await startTitleEdit(page, en);
  await queueCallsResult(page, "calls_rename", { reject: callsError("emptyName") }); // one shot: the retry succeeds
  await input.fill("   ");
  await input.press("Enter");
  await expect(alert(page)).toHaveText(en("calls.error.empty_name"));
  await input.fill("Retry");
  await input.press("Enter");
  await expect(heading(page)).toHaveText("Retry");
  await expect(alert(page)).toHaveCount(0);
  await expect(page.getByLabel(en("calls.rename_title_label"))).toHaveCount(0);
});

const RENAME_REFUSALS = [
  { key: "recordingCall", id: "calls.error.recording" },
  { key: "notFound", id: "calls.error.not_found" },
  { key: "ioFailed", id: "calls.error.io.access_denied" },
] as const;
for (const refusal of RENAME_REFUSALS) {
  test(`T-154 (3) failure branch: calls_rename refused with ${refusal.key} shows ${refusal.id} and keeps the title and the editor`, async ({ page }) => {
    await openCalls(page);
    const input = await startTitleEdit(page, en);
    await queueCallsResult(page, "calls_rename", { reject: callsError(refusal.key) });
    await input.fill("Other name");
    await input.press("Enter");
    await expect(alert(page)).toHaveText(en(refusal.id));
    await expect(heading(page)).toHaveText("Weekly sync");
    await expect(rowTitle(page, READY_ROW)).toHaveText("Weekly sync");
    await expect(page.getByLabel(en("calls.rename_title_label"))).toHaveValue("Other name");
  });
}

test("T-154 (3) failure branch: a rejection that is not a CallError on rename shows the base text, never its own text", async ({ page }) => {
  await openCalls(page);
  const input = await startTitleEdit(page, en);
  await queueCallsResult(page, "calls_rename", { reject: "ipc refused: secret-canary" });
  await input.fill("Other name");
  await input.press("Enter");
  await expect(alert(page)).toHaveText(en("calls.error.io"));
  await expect(page.getByTestId("calls-page")).not.toContainText("secret-canary");
  await expect(heading(page)).toHaveText("Weekly sync");
});

async function askDelete(page: Page, row: ReturnType<typeof rows>, t: typeof en): Promise<void> {
  await row.getByRole("button", { name: t("calls.delete") }).click();
  await expect(page.getByRole("alertdialog")).toBeVisible();
}
const dialogDelete = (page: Page, t: typeof en) =>
  page.getByRole("alertdialog").getByRole("button", { name: t("calls.delete"), exact: true });

for (const { lang, t } of LANGS) {
  test(`T-154 (4) (${lang}): Delete asks first (alertdialog with calls.delete_confirm); Keep sends nothing`, async ({ page }) => {
    await openLang(page, lang);
    await askDelete(page, readyRow(page), t);
    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toContainText(t("calls.delete_confirm"));
    expect((await calls(page, "calls_delete")).length).toBe(0); // opening the dialog deletes nothing
    await dialog.getByRole("button", { name: t("calls.delete_keep") }).click();
    await expect(dialog).toHaveCount(0);
    await settle(page);
    expect((await calls(page, "calls_delete")).length).toBe(0);
    await expect(readyRow(page)).toBeVisible();
  });

  test(`T-154 (4) (${lang}): confirming sends one calls_delete { root, id }, then the list is refetched and the row is gone`, async ({ page }) => {
    await openLang(page, lang);
    await askDelete(page, readyRow(page), t);
    const without = lang === "ru" ? callsListRu() : callsListAll();
    without.calls.splice(READY_ROW, 1);
    await setCallsList(page, without);
    const listsBefore = (await calls(page, "calls_list")).length;
    await dialogDelete(page, t).click();
    await expect(rows(page)).toHaveCount(11);
    await expect(readyRow(page)).toHaveCount(0);
    expect((await calls(page, "calls_delete")).map((c) => c.args)).toEqual([READY]);
    expect((await calls(page, "calls_list")).length).toBeGreaterThan(listsBefore);
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
    await expect(alert(page)).toHaveCount(0);
  });
}

test("T-154 (4): Escape keeps the call and sends nothing", async ({ page }) => {
  await openCalls(page);
  await askDelete(page, readyRow(page), en);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await settle(page);
  expect((await calls(page, "calls_delete")).length).toBe(0);
  await expect(readyRow(page)).toBeVisible();
});

test("T-154 (4): deleting the open call closes its detail and leaves no error alert, even if a later calls://changed would refetch it as notFound", async ({ page }) => {
  await openCalls(page);
  await openReadyDetail(page);
  await expect.poll(() => listeners(page, "calls://changed")).toBeGreaterThan(0);
  await askDelete(page, readyRow(page), en);
  const without = callsListAll();
  without.calls.splice(READY_ROW, 1);
  await setCallsList(page, without);
  await dialogDelete(page, en).click();
  await expect(rows(page)).toHaveCount(11);
  await expect(page.getByTestId("call-detail")).toHaveCount(0);
  await queueCallsResult(page, "calls_get", { reject: callsError("notFound") });
  await emit(page, "calls://changed", READY);
  await settle(page);
  await expect(alert(page)).toHaveCount(0);
  expect((await calls(page, "calls_get")).length).toBe(1); // only the open; the deleted call is not fetched again
});

test("T-154 (5): the recording row has no Delete and no Rename, and its detail has no Rename either", async ({ page }) => {
  const list = callsListAll();
  const detail = callsDetail();
  detail.summary = structuredClone(list.calls[RECORDING_ROW]); // a recording call's detail, derived from the fixture row
  expect(detail.summary.state).toBe("recording");
  await openCalls(page, { list, detail });
  const row = rows(page).nth(RECORDING_ROW);
  await expect(row.getByTestId("call-actions").getByRole("button")).toHaveText([en("calls.open_folder")]);
  await expect(row.getByRole("button", { name: en("calls.delete") })).toHaveCount(0);
  await expect(row.getByRole("button", { name: en("calls.rename") })).toHaveCount(0);
  await row.getByTestId("call-select").click();
  await expect(page.getByTestId("call-detail")).toBeVisible();
  await expect(page.getByTestId("call-rename")).toHaveCount(0);
  await expect(page.getByTestId("speaker-rename")).toHaveCount(0);
  await expect(page.getByRole("button", { name: en("calls.rename") })).toHaveCount(0);
  expect((await calls(page, "calls_delete")).length).toBe(0);
});

test("T-154 (5): a queued call's detail offers Rename (every state but recording and damaged)", async ({ page }) => {
  const list = callsListAll();
  const detail = callsDetail();
  detail.summary = structuredClone(list.calls[1]);
  expect(detail.summary.state).toBe("queued");
  await openCalls(page, { list, detail });
  await rows(page).nth(1).getByTestId("call-select").click();
  await expect(page.getByTestId("call-rename")).toBeVisible();
  await expect(page.getByTestId("speaker-rename")).toHaveCount(detail.speakers.length);
});

for (const { lang, t } of LANGS) {
  test(`T-154 (6) failure branch (${lang}): calls_delete refused with inUse shows exactly the in-use text with the file; the row stays`, async ({ page }) => {
    await openLang(page, lang);
    await askDelete(page, readyRow(page), t);
    await expect(alert(page)).toHaveCount(0); // nothing is shown before the refusal
    await queueCallsResult(page, "calls_delete", { reject: callsError("inUse") });
    await dialogDelete(page, t).click();
    await expect(alert(page)).toHaveText(t("calls.error.in_use", { file: "mic.opus" }));
    expect((await calls(page, "calls_delete")).map((c) => c.args)).toEqual([READY]);
    await expect(readyRow(page)).toBeVisible();
    await expect(page.getByTestId("calls-page")).not.toContainText("inUse");
  });
}

test("T-154 (6) failure branch: the in-use text is the wire's file, as text (no markup, no 'undefined')", async ({ page }) => {
  await openCalls(page);
  await askDelete(page, readyRow(page), en);
  await queueCallsResult(page, "calls_delete", { reject: { code: "inUse", file: "<b>a</b>.opus" } });
  await dialogDelete(page, en).click();
  await expect(alert(page)).toHaveText(en("calls.error.in_use", { file: "<b>a</b>.opus" }));
  await expect(alert(page).locator("b")).toHaveCount(0);
});

test("T-154 (6) failure branch: inUse without a file shows the 'other' io text, never 'undefined'", async ({ page }) => {
  await openCalls(page);
  await askDelete(page, readyRow(page), en);
  await queueCallsResult(page, "calls_delete", { reject: { code: "inUse" } });
  await dialogDelete(page, en).click();
  await expect(alert(page)).toHaveText(en("calls.error.io.other"));
  await expect(alert(page)).not.toContainText("undefined");
});

const DELETE_REFUSALS = [
  { key: "recordingCall", id: "calls.error.recording" },
  { key: "notFound", id: "calls.error.not_found" },
  { key: "ioFailed", id: "calls.error.io.access_denied" },
] as const;
for (const lang of ["en", "ru"] as const) {
  const t = lang === "en" ? en : ru;
  for (const refusal of DELETE_REFUSALS) {
    test(`T-154 (6, 8) failure branch (${lang}): calls_delete refused with ${refusal.key} shows ${refusal.id}`, async ({ page }) => {
      await openLang(page, lang);
      await askDelete(page, readyRow(page), t);
      await queueCallsResult(page, "calls_delete", { reject: callsError(refusal.key) });
      await dialogDelete(page, t).click();
      await expect(alert(page)).toHaveText(t(refusal.id));
      expect((await calls(page, "calls_delete")).map((c) => c.args)).toEqual([READY]);
      await expect(readyRow(page)).toBeVisible();
      if (refusal.key === "notFound") await expect(alert(page)).not.toContainText(lang === "en" ? /folder/i : /папк/i);
    });
  }
}

test("T-154 (7): the damaged row offers Open folder and Delete; its Delete confirms and invokes calls_delete with the damaged row's own root", async ({ page }) => {
  await openCalls(page);
  const damaged = rows(page).nth(DAMAGED_ROW);
  await expect(damaged).toContainText(en("calls.state.damaged"));
  await expect(damaged.getByRole("button")).toHaveText([en("calls.open_folder"), en("calls.delete")]);
  await askDelete(page, damaged, en);
  await expect(page.getByRole("alertdialog")).toContainText(en("calls.delete_confirm"));
  expect((await calls(page, "calls_delete")).length).toBe(0);
  await dialogDelete(page, en).click();
  await expect
    .poll(async () => (await calls(page, "calls_delete")).map((c) => c.args))
    .toEqual([{ root: "D:\\Old calls", id: "2026-10-26_081507-2" }]);
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
});

test("T-154 (7) (ru): the damaged row's Delete asks in Russian and Keep sends nothing", async ({ page }) => {
  await openLang(page, "ru");
  await askDelete(page, rows(page).nth(DAMAGED_ROW), ru);
  await expect(page.getByRole("alertdialog")).toContainText(ru("calls.delete_confirm"));
  await page.getByRole("alertdialog").getByRole("button", { name: ru("calls.delete_keep") }).click();
  await settle(page);
  expect((await calls(page, "calls_delete")).length).toBe(0);
});

test("T-154 (8): a refused rename_speaker with notFound shows calls.error.not_found", async ({ page }) => {
  await openCalls(page);
  await openReadyDetail(page);
  await page.getByTestId("call-speakers").getByTestId("speaker-rename").first().click();
  await queueCallsResult(page, "calls_rename_speaker", { reject: callsError("notFound") });
  await page.getByLabel(en("calls.rename_speaker_label")).fill("X");
  await page.getByRole("button", { name: en("calls.rename_save") }).click();
  await expect(alert(page)).toHaveText(en("calls.error.not_found"));
  await expect(lineSpeakers(page)).toHaveText(["Me", "Other party"]);
});

for (const { lang, t } of LANGS) {
  test(`T-154 (9) (${lang}): the editors are labelled; Cancel and Escape send nothing and keep the names; no list row offers Rename`, async ({ page }) => {
    await openLang(page, lang);
    await expect(page.getByRole("button", { name: t("calls.rename") })).toHaveCount(0); // none before a detail is open
    await openReadyDetail(page);
    await expect(page.getByTestId("call-rename")).toHaveText(t("calls.rename"));
    await expect(page.getByTestId("speaker-rename")).toHaveText([t("calls.rename"), t("calls.rename")]);
    await expect(rows(page).getByRole("button", { name: t("calls.rename") })).toHaveCount(0);
    await expect(rows(page).getByTestId("call-rename")).toHaveCount(0);

    await page.getByTestId("call-rename").click();
    const title = page.getByLabel(t("calls.rename_title_label"));
    await title.fill("Never sent");
    await page.getByRole("button", { name: t("calls.rename_cancel") }).click();
    await expect(page.getByLabel(t("calls.rename_title_label"))).toHaveCount(0);
    await expect(heading(page)).toHaveText("Weekly sync");

    await page.getByTestId("call-rename").click();
    await page.getByLabel(t("calls.rename_title_label")).fill("Never sent either");
    await page.keyboard.press("Escape");
    await expect(page.getByLabel(t("calls.rename_title_label"))).toHaveCount(0);

    await page.getByTestId("speaker-rename").nth(1).click();
    await page.getByLabel(t("calls.rename_speaker_label")).fill("Nobody");
    await page.keyboard.press("Escape");
    await expect(page.getByLabel(t("calls.rename_speaker_label"))).toHaveCount(0);

    await settle(page);
    expect((await calls(page, "calls_rename")).length).toBe(0);
    expect((await calls(page, "calls_rename_speaker")).length).toBe(0);
    await expect(heading(page)).toHaveText("Weekly sync");
    await expect(rowTitle(page, READY_ROW)).toHaveText("Weekly sync");
    await expect(lineSpeakers(page)).toHaveText(["Me", "Other party"]);
  });
}

test("T-154 (9): the damaged row has no Rename and no detail", async ({ page }) => {
  await openCalls(page);
  const damaged = rows(page).nth(DAMAGED_ROW);
  await expect(damaged.getByRole("button", { name: en("calls.rename") })).toHaveCount(0);
  await expect(damaged.getByTestId("call-select")).toHaveCount(0);
});

// ---- T-148: Transcribe and Transcribe again ----------------------------------------------
// Locator contract: the row's `call-actions` holds a button named calls.transcribe on a
// recovered row, calls.transcribe_again on failed and ready rows (actionsFor, D3); a click
// invokes `calls_transcribe { root, id }` once, then the row's `call-state` shows the state the
// shell answered (calls.state.queued, from the answer and the refetch, never set by the page);
// a refusal shows the D4 alert and leaves the row as it was.

const actionNames = (lang: Lang, state: string): string[] => {
  const t = lang === "en" ? en : ru;
  switch (state) {
    case "ready":
      return ["calls.copy", "calls.export_md", "calls.export_json", "calls.transcribe_again", "calls.open_folder", "calls.delete"].map((id) => t(id));
    case "failed":
      return ["calls.transcribe_again", "calls.open_folder", "calls.delete"].map((id) => t(id));
    case "recovered":
      return ["calls.transcribe", "calls.open_folder", "calls.delete"].map((id) => t(id));
    case "recording":
      return [t("calls.open_folder")];
    default:
      return ["calls.open_folder", "calls.delete"].map((id) => t(id));
  }
};

for (const lang of ["en", "ru"] as const) {
  test(`T-148 AC-1 (${lang}): Transcribe on recovered, Transcribe again on failed and ready, neither on recording, queued, transcribing, damaged`, async ({ page }) => {
    const list = lang === "ru" ? callsListRu() : callsListAll();
    await openCalls(page, { lang, list });
    await expect(rows(page)).toHaveCount(list.calls.length);
    expect(new Set(list.calls.map((c) => c.state)).size).toBe(7); // every state is on the page
    for (const [i, call] of list.calls.entries()) {
      await expect(rows(page).nth(i).getByTestId("call-actions").getByRole("button")).toHaveText(actionNames(lang, call.state));
    }
  });
}

const rowOf = (page: Page, list: CallList, state: string, nth = 0) => {
  const index = list.calls.map((c, i) => [c, i] as const).filter(([c]) => c.state === state)[nth][1];
  return { row: rows(page).nth(index), call: list.calls[index], index };
};

for (const target of [
  { state: "recovered", nth: 0, button: "calls.transcribe" },
  { state: "failed", nth: 0, button: "calls.transcribe_again" },
  { state: "failed", nth: 5, button: "calls.transcribe_again" },
  { state: "ready", nth: 0, button: "calls.transcribe_again" },
] as const) {
  test(`T-148 AC-2: Transcribe on a ${target.state} row (#${target.nth}) invokes calls_transcribe once and the row becomes Queued`, async ({ page }) => {
    const list = callsListAll();
    await openCalls(page, { list });
    const { row, call, index } = rowOf(page, list, target.state, target.nth);
    const before = list.calls.map((c) => en(`calls.state.${c.state}`));
    await row.getByRole("button", { name: en(target.button), exact: true }).click();
    await expect(row.getByTestId("call-state")).toHaveText(en("calls.state.queued"));
    expect((await calls(page, "calls_transcribe")).map((c) => c.args)).toEqual([{ root: call.root, id: call.id }]);
    await expect(row.getByTestId("call-reason")).toHaveCount(0);
    await expect(row.getByTestId("call-actions").getByRole("button")).toHaveText(actionNames("en", "queued"));
    await expect(alert(page)).toHaveCount(0);
    // The shown state is the shell's: the list is refetched, and no other row changed.
    await expect.poll(async () => (await calls(page, "calls_list")).length).toBeGreaterThanOrEqual(2);
    const expected = [...before];
    expected[index] = en("calls.state.queued");
    await expect(page.getByTestId("call-state")).toHaveText(expected);
  });
}

test("T-148 AC-2: after Transcribe again on the ready call the row loses copy and export", async ({ page }) => {
  await openCalls(page);
  await readyRow(page).getByRole("button", { name: en("calls.transcribe_again"), exact: true }).click();
  await expect(readyRow(page).getByTestId("call-state")).toHaveText(en("calls.state.queued"));
  await expect(readyRow(page).getByTestId("call-actions").getByRole("button")).toHaveText([
    en("calls.open_folder"),
    en("calls.delete"),
  ]);
});

test("T-148 AC-2: an open ready call's detail is refetched after Transcribe again (its transcript is removed)", async ({ page }) => {
  await openCalls(page);
  await openReadyDetail(page);
  const before = (await calls(page, "calls_get")).length;
  await readyRow(page).getByRole("button", { name: en("calls.transcribe_again"), exact: true }).click();
  await expect(readyRow(page).getByTestId("call-state")).toHaveText(en("calls.state.queued"));
  await expect.poll(async () => (await calls(page, "calls_get")).length).toBeGreaterThan(before);
});

for (const refusal of [
  { name: "recordingCall", key: "recordingCall", id: "calls.error.recording" },
  { name: "ioFailed", key: "ioFailed", id: "calls.error.io.access_denied" },
  { name: "notFound", key: "notFound", id: "calls.error.not_found" },
] as const) {
  for (const target of [
    { state: "recovered", button: "calls.transcribe" },
    { state: "ready", button: "calls.transcribe_again" },
  ] as const) {
    test(`T-148 AC-3 failure branch: a ${refusal.name} refusal on a ${target.state} row shows ${refusal.id} and the row keeps its state and button`, async ({ page }) => {
      const list = callsListAll();
      await openCalls(page, { list });
      const { row, call } = rowOf(page, list, target.state);
      await expect(alert(page)).toHaveCount(0); // nothing is shown before the refusal
      await queueCallsResult(page, "calls_transcribe", { reject: callsError(refusal.key) });
      await row.getByRole("button", { name: en(target.button), exact: true }).click();
      await expect(alert(page)).toHaveText(en(refusal.id));
      expect((await calls(page, "calls_transcribe")).map((c) => c.args)).toEqual([{ root: call.root, id: call.id }]);
      await expect(row.getByTestId("call-state")).toHaveText(en(`calls.state.${target.state}`));
      await expect(row.getByTestId("call-actions").getByRole("button")).toHaveText(actionNames("en", target.state));
    });
  }
}
