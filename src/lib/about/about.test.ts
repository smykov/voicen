// T-238 red tests: the one IPC/mapping module of About's open actions (analysis invariant
// U1, U2; specs/006 contracts/ipc.md "About").
//
// Export contract of src/lib/about/aboutApi.ts (the developer implements against it):
//   openProjectPage(): Promise<null>        invoke("open_project_page")       no args
//   openThirdPartyNotices(): Promise<null>  invoke("open_third_party_notices") no args
//   openLogsFolder(): Promise<null>         invoke("open_logs_folder")        no args
//   type OpenKind = "logs" | "notices" | "project"
//   openErrorMessage(kind: OpenKind, rejection: unknown): { id: MessageId; reason: MessageId }
//     id = the fixed error id of the button (logs -> error.open_logs_folder, notices ->
//     error.open_notices, project -> error.open_url); reason = the OpenError's reason when it
//     is in that button's closed set (logs_reason.* for logs, open_reason.* for the others),
//     else that set's `.other`. The rejection's own text is never returned.
// Until the module exists, this file fails on its import: that is the expected red here.
import { beforeEach, describe, expect, it, vi } from "vitest";
import en from "../../../i18n/en.json";
import ru from "../../../i18n/ru.json";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const api = await import("./aboutApi");

const EN = en as Record<string, string>;
const RU = ru as Record<string, string>;

const LOGS_REASONS = ["disk_full", "not_a_directory", "other", "permission_denied"].map((r) => `logs_reason.${r}`);
const OPEN_REASONS = ["access_denied", "no_app", "not_found", "other"].map((r) => `open_reason.${r}`);

const ERROR_ID = {
  logs: "error.open_logs_folder",
  notices: "error.open_notices",
  project: "error.open_url",
} as const;

const SETS = [
  { kind: "logs", reasons: LOGS_REASONS, other: "logs_reason.other", foreign: OPEN_REASONS[0] },
  { kind: "notices", reasons: OPEN_REASONS, other: "open_reason.other", foreign: LOGS_REASONS[0] },
  { kind: "project", reasons: OPEN_REASONS, other: "open_reason.other", foreign: LOGS_REASONS[0] },
] as const;

beforeEach(() => {
  invoke.mockReset();
});

describe("U1 the three commands: name exactly, no arguments", () => {
  it("openProjectPage invokes open_project_page with no args", async () => {
    invoke.mockResolvedValueOnce(null);
    await api.openProjectPage();
    expect(invoke.mock.calls).toEqual([["open_project_page"]]);
  });

  it("openThirdPartyNotices invokes open_third_party_notices with no args", async () => {
    invoke.mockResolvedValueOnce(null);
    await api.openThirdPartyNotices();
    expect(invoke.mock.calls).toEqual([["open_third_party_notices"]]);
  });

  it("openLogsFolder invokes open_logs_folder with no args", async () => {
    invoke.mockResolvedValueOnce(null);
    await api.openLogsFolder();
    expect(invoke.mock.calls).toEqual([["open_logs_folder"]]);
  });

  it("a rejection reaches the caller as it came (the module decides nothing)", async () => {
    const refusal = { code: "cannot_open", reason: "open_reason.no_app" };
    invoke.mockRejectedValueOnce(refusal);
    await expect(api.openProjectPage()).rejects.toBe(refusal);
  });
});

describe("U2 openErrorMessage: the error id is fixed per button", () => {
  for (const { kind, reasons } of SETS) {
    it(`${kind}: id is ${ERROR_ID[kind]} for a known reason and for garbage`, () => {
      expect(api.openErrorMessage(kind, { code: "cannot_open", reason: reasons[0] }).id).toBe(ERROR_ID[kind]);
      expect(api.openErrorMessage(kind, "ipc down").id).toBe(ERROR_ID[kind]);
      expect(api.openErrorMessage(kind, null).id).toBe(ERROR_ID[kind]);
    });
  }
});

describe("U2 openErrorMessage: a reason in the button's closed set maps to itself", () => {
  for (const { kind, reasons } of SETS) {
    for (const reason of reasons) {
      it(`${kind}: ${reason}`, () => {
        expect(api.openErrorMessage(kind, { code: "cannot_open", reason })).toEqual({
          id: ERROR_ID[kind],
          reason,
        });
      });
    }
  }
});

describe("U2 openErrorMessage: anything else renders that set's .other, never the rejection text", () => {
  const PATH = "C:/Users/someone/AppData/Local/Voicen/logs";
  const URL_TEXT = "https://example.com/secret";
  const garbage: [string, unknown][] = [
    ["a plain string", "ipc down"],
    ["null", null],
    ["undefined", undefined],
    ["a number", 7],
    ["an Error", new Error("acl refused open_logs_folder")],
    ["a code other than cannot_open", { code: "other", reason: "open_reason.no_app" }],
    ["no reason", { code: "cannot_open" }],
    ["a non-string reason", { code: "cannot_open", reason: 5 }],
    ["a path as the reason", { code: "cannot_open", reason: PATH }],
    ["a URL as the reason", { code: "cannot_open", reason: URL_TEXT }],
    ["an unknown catalog-looking reason", { code: "cannot_open", reason: "open_reason.nonexistent" }],
    ["a raw word that is a suffix of a known id", { code: "cannot_open", reason: "not_found" }],
    ["a prototype key", { code: "cannot_open", reason: "constructor" }],
  ];

  for (const { kind, other } of SETS) {
    for (const [name, rejection] of garbage) {
      it(`${kind}: ${name} -> ${other}`, () => {
        const out = api.openErrorMessage(kind, rejection);
        expect(out).toEqual({ id: ERROR_ID[kind], reason: other });
      });
    }
  }

  for (const { kind, other, foreign } of SETS) {
    it(`${kind}: a reason id of the other button's set (${foreign}) -> ${other}`, () => {
      expect(api.openErrorMessage(kind, { code: "cannot_open", reason: foreign })).toEqual({
        id: ERROR_ID[kind],
        reason: other,
      });
    });
  }

  it("the result never contains the rejection text, path or URL (invariant over every kind)", () => {
    for (const { kind } of SETS) {
      for (const text of [PATH, URL_TEXT, "ipc down"]) {
        for (const rejection of [text, { code: "cannot_open", reason: text }, new Error(text)]) {
          const out = JSON.stringify(api.openErrorMessage(kind, rejection));
          expect(out).not.toContain(text);
        }
      }
    }
  });

  it("every id it can return exists in both catalogs", () => {
    for (const { kind, reasons, other } of SETS) {
      for (const reason of [...reasons, other]) {
        const { id, reason: r } = api.openErrorMessage(kind, { code: "cannot_open", reason });
        for (const key of [id, r]) {
          expect(typeof EN[key]).toBe("string");
          expect(typeof RU[key]).toBe("string");
        }
      }
    }
  });
});

describe("labels: the three buttons exist in both catalogs", () => {
  it("EN texts are the ones of specs/006 contracts/ipc.md", () => {
    expect(EN["about.project_page"]).toBe("Project page");
    expect(EN["about.third_party"]).toBe("Third-party licenses");
    expect(EN["about.open_logs"]).toBe("Open logs folder");
  });

  it("RU texts are the analysis proposal", () => {
    expect(RU["about.project_page"]).toBe("Страница проекта");
    expect(RU["about.third_party"]).toBe("Лицензии сторонних компонентов");
    expect(RU["about.open_logs"]).toBe("Открыть папку журналов");
  });
});
