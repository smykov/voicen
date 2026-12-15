// T-143 red tests: the pure half of the Calls page (D2 to D5; analysis invariant).
//
// Export contract of src/lib/calls/view.ts:
//   formatStartedAt(startedAt: string): string      "DD.MM.YYYY HH:MM" from the written digits (D2)
//   formatDuration(ms: number | null): string        "H:MM:SS", "MM:SS" under 1 h, null -> "—" (D2)
//   formatLineTime(startMs: number): string          same form as the duration (D2)
//   actionsFor(state: CallState): CallAction[]       CallAction = "copy" | "exportMd" | "exportJson" | "transcribe" | "transcribeAgain" | "openFolder" | "delete" (D3, T-148)
//   segmentsFor(text: string, query: string): { text: string; mark: boolean }[]   case-insensitive (D5)
//   countMatches(lines: { text: string }[], query: string): number
//   noMatches(lines: { text: string }[], query: string): boolean   non-empty query and zero matches (D5)
//   callErrorMessage(error: unknown): { id, args }   T-154 (renamed from callErrorMessageId): every CallError code -> a catalog id plus
//                                                    its args ({} when none): ioFailed{reason} -> calls.error.io.<reason>|.other,
//                                                    inUse{file} -> calls.error.in_use {file} (no file -> calls.error.io.other),
//                                                    emptyName -> .empty_name, recordingCall -> .recording, notFound -> .not_found (D4)
//   canRename(state: CallState): boolean             T-154: every state but recording and damaged
//   failedMessageId(reason: FailReason): string      "engineNotSetUp" -> calls.failed.engine_not_set_up
//   speakerColor(id: "me" | "s1"): string            a fixed CSS colour per speaker id (D6)
import { describe, expect, it } from "vitest";
import en from "../../../i18n/en.json";
import ru from "../../../i18n/ru.json";
import wire from "../../../e2e/fixtures/calls-wire.json";
import {
  ACTION_LABEL,
  actionsFor,
  callErrorMessage,
  canRename,
  countMatches,
  failedMessageId,
  formatDuration,
  formatLineTime,
  formatStartedAt,
  noMatches,
  segmentsFor,
  speakerColor,
} from "./view";

const EN = en as Record<string, string>;
const RU = ru as Record<string, string>;
const REASONS = ["missing", "not_a_folder", "access_denied", "disk_full", "other"] as const;

describe("D2 formatStartedAt: the written digits, no timezone conversion", () => {
  // A value near midnight: a Date/UTC conversion shifts day or hour on any host zone other
  // than the written offset, so the check does not depend on the test host's TZ.
  it("with an offset: +03:00 late evening stays 23:30 on the same day", () => {
    expect(formatStartedAt("2026-10-30T23:30:00+03:00")).toBe("30.10.2026 23:30");
  });
  it("with a negative offset across a year end", () => {
    expect(formatStartedAt("2026-12-31T23:59:59-05:00")).toBe("31.12.2026 23:59");
  });
  it("with Z", () => {
    expect(formatStartedAt("2026-01-01T00:05:00Z")).toBe("01.01.2026 00:05");
  });
  it("without an offset (damaged call)", () => {
    expect(formatStartedAt("2026-10-26T08:15:07")).toBe("26.10.2026 08:15");
  });
  it("the fixture's every startedAt matches its own title digits when the title is the default", () => {
    for (const c of wire.list.calls) {
      const m = /^Call (\d\d)\.(\d\d) (\d\d):(\d\d)$/.exec(c.title);
      if (m === null) continue;
      expect(formatStartedAt(c.startedAt)).toBe(`${m[1]}.${m[2]}.${c.startedAt.slice(0, 4)} ${m[3]}:${m[4]}`);
    }
  });
});

describe("D2 durations and line times", () => {
  it("MM:SS under one hour, H:MM:SS from one hour, whole seconds floored", () => {
    expect(formatDuration(1_800_000)).toBe("30:00");
    expect(formatDuration(60_000)).toBe("01:00");
    expect(formatDuration(59_999)).toBe("00:59");
    expect(formatDuration(3_600_000)).toBe("1:00:00");
    expect(formatDuration(3_725_000)).toBe("1:02:05");
  });
  it("null shows a dash", () => {
    expect(formatDuration(null)).toBe("—");
  });
  it("a line time is startMs in the same form", () => {
    expect(formatLineTime(0)).toBe("00:00");
    expect(formatLineTime(1500)).toBe("00:01");
    expect(formatLineTime(3_661_000)).toBe("1:01:01");
  });
});

describe("D3 actionsFor: one pure function of the state (T-148: Transcribe, Transcribe again)", () => {
  it("ready: copy, both exports, Transcribe again, open folder, delete", () => {
    expect(actionsFor("ready")).toEqual(["copy", "exportMd", "exportJson", "transcribeAgain", "openFolder", "delete"]);
  });
  it("failed: Transcribe again, open folder, delete", () => {
    expect(actionsFor("failed")).toEqual(["transcribeAgain", "openFolder", "delete"]);
  });
  it("recovered: Transcribe, open folder, delete", () => {
    expect(actionsFor("recovered")).toEqual(["transcribe", "openFolder", "delete"]);
  });
  it("recording: open folder only", () => {
    expect(actionsFor("recording")).toEqual(["openFolder"]);
  });
  it("damaged: open folder and delete only", () => {
    expect(actionsFor("damaged")).toEqual(["openFolder", "delete"]);
  });
  for (const state of ["queued", "transcribing"] as const) {
    it(`${state}: open folder and delete`, () => {
      expect(actionsFor(state)).toEqual(["openFolder", "delete"]);
    });
  }
  it("transcribe exactly on recovered, transcribeAgain exactly on failed and ready, over all seven states", () => {
    const states = ["recording", "queued", "transcribing", "ready", "failed", "recovered", "damaged"] as const;
    for (const state of states) {
      const got = actionsFor(state) as string[];
      expect([state, got.includes("transcribe")]).toEqual([state, state === "recovered"]);
      expect([state, got.includes("transcribeAgain")]).toEqual([state, state === "failed" || state === "ready"]);
    }
  });
  it("the buttons are named by the catalog: calls.transcribe and calls.transcribe_again", () => {
    const labels = ACTION_LABEL as Record<string, string>;
    expect(labels.transcribe).toBe("calls.transcribe");
    expect(labels.transcribeAgain).toBe("calls.transcribe_again");
  });
});

describe("D5 search: case-insensitive substring, text and mark segments", () => {
  it("an empty query is one plain segment", () => {
    expect(segmentsFor("Hello there", "")).toEqual([{ text: "Hello there", mark: false }]);
  });
  it("marks every match and keeps the original case", () => {
    expect(segmentsFor("The Contract and the contract", "CONTRACT")).toEqual([
      { text: "The ", mark: false },
      { text: "Contract", mark: true },
      { text: " and the ", mark: false },
      { text: "contract", mark: true },
    ]);
  });
  it("Cyrillic is case-insensitive", () => {
    expect(segmentsFor("Договор подписан. договор", "ДОГОВОР")).toEqual([
      { text: "Договор", mark: true },
      { text: " подписан. ", mark: false },
      { text: "договор", mark: true },
    ]);
  });
  it("markup in the text stays text (segments are plain strings)", () => {
    const segs = segmentsFor("<b>x</b> contract", "contract");
    expect(segs.map((s) => s.text).join("")).toBe("<b>x</b> contract");
    expect(segs.filter((s) => s.mark)).toEqual([{ text: "contract", mark: true }]);
  });
  it("the segments always rebuild the text", () => {
    for (const q of ["", "e", "ll", "zzz", "HELLO THERE"]) {
      expect(segmentsFor("Hello there", q).map((s) => s.text).join("")).toBe("Hello there");
    }
  });
  it("counts matches over all lines; noMatches only for a non-empty query with none", () => {
    const lines = [{ text: "Hello there" }, { text: "Hi" }];
    expect(countMatches(lines, "h")).toBe(3);
    expect(noMatches(lines, "h")).toBe(false);
    expect(countMatches(lines, "contract")).toBe(0);
    expect(noMatches(lines, "contract")).toBe(true);
    expect(noMatches(lines, "")).toBe(false);
    expect(noMatches([], "")).toBe(false);
  });
});

const NO_ARGS = {};
const PLACEHOLDER = /\{([a-z][a-z0-9_]*)\}/g;
const placeholders = (text: string) => [...text.matchAll(PLACEHOLDER)].map((m) => m[1]).sort();

describe("D4 error to message (id plus args)", () => {
  for (const reason of REASONS) {
    it(`ioFailed ${reason} -> calls.error.io.${reason}, no args`, () => {
      expect(callErrorMessage({ code: "ioFailed", reason })).toEqual({ id: `calls.error.io.${reason}`, args: NO_ARGS });
    });
  }
  it("the fixture's ioFailed (access_denied) maps to its own id", () => {
    expect(callErrorMessage(wire.errors.ioFailed)).toEqual({ id: "calls.error.io.access_denied", args: NO_ARGS });
  });
  it("an unknown or absent reason maps to .other", () => {
    for (const reason of ["relative", "../x", undefined, 7]) {
      expect(callErrorMessage({ code: "ioFailed", reason })).toEqual({ id: "calls.error.io.other", args: NO_ARGS });
    }
  });
  it("T-154: inUse with a file -> calls.error.in_use carrying the file", () => {
    expect(callErrorMessage(wire.errors.inUse)).toEqual({ id: "calls.error.in_use", args: { file: "mic.opus" } });
    expect(callErrorMessage({ code: "inUse", file: "a b.opus" })).toEqual({
      id: "calls.error.in_use",
      args: { file: "a b.opus" },
    });
  });
  it("T-154: inUse with no file (absent or not a string) -> calls.error.io.other, never 'undefined'", () => {
    for (const bad of [{ code: "inUse" }, { code: "inUse", file: 42 }, { code: "inUse", file: null }]) {
      const got = callErrorMessage(bad);
      expect(got).toEqual({ id: "calls.error.io.other", args: NO_ARGS });
      expect(JSON.stringify(got)).not.toContain("undefined");
    }
  });
  it("T-154: emptyName, recordingCall and notFound have their own ids, no args", () => {
    expect(callErrorMessage(wire.errors.emptyName)).toEqual({ id: "calls.error.empty_name", args: NO_ARGS });
    expect(callErrorMessage(wire.errors.recordingCall)).toEqual({ id: "calls.error.recording", args: NO_ARGS });
    expect(callErrorMessage(wire.errors.notFound)).toEqual({ id: "calls.error.not_found", args: NO_ARGS });
  });
  it("anything that is not a CallError maps to the base calls.error.io; its text is never carried", () => {
    const inputs: unknown[] = [
      "ipc refused: command not allowed secret-canary",
      new Error("secret-canary"),
      null,
      undefined,
      42,
      {},
      { code: "somethingNew", message: "secret-canary" },
      { code: "notfound" },
    ];
    for (const input of inputs) {
      const got = callErrorMessage(input);
      expect(got, String(input)).toEqual({ id: "calls.error.io", args: NO_ARGS });
    }
  });
  it("every message the mapper can return exists in EN and RU, and its args fill exactly the text's placeholders", () => {
    const inputs: unknown[] = [
      ...REASONS.map((reason) => ({ code: "ioFailed", reason })),
      { code: "ioFailed" },
      { code: "ioFailed", reason: "nope" },
      ...Object.values(wire.errors),
      { code: "inUse" },
      "plain text",
    ];
    for (const input of inputs) {
      const { id, args } = callErrorMessage(input);
      for (const [lang, catalog] of [["en", EN], ["ru", RU]] as const) {
        expect(catalog[id], `${lang} ${id}`).toBeTruthy();
        expect(placeholders(catalog[id]), `${lang} ${id} placeholders`).toEqual(Object.keys(args).sort());
      }
    }
  });
});

describe("T-154 canRename: one pure function of the state", () => {
  for (const state of ["ready", "queued", "transcribing", "failed", "recovered"] as const) {
    it(`${state}: rename is offered`, () => {
      expect(canRename(state)).toBe(true);
    });
  }
  for (const state of ["recording", "damaged"] as const) {
    it(`${state}: no rename (core refuses recordingCall / ioFailed)`, () => {
      expect(canRename(state)).toBe(false);
    });
  }
  it("the recording call offers neither rename nor delete", () => {
    expect(canRename("recording")).toBe(false);
    expect(actionsFor("recording")).not.toContain("delete");
  });
});

describe("T-154 catalog: the owner-decided texts (decisions #422 Q3-Q5)", () => {
  const texts: [string, string, string][] = [
    ["calls.rename", "Rename", "Переименовать"],
    ["calls.rename_save", "Save", "Сохранить"],
    ["calls.rename_cancel", "Cancel", "Отмена"],
    ["calls.rename_title_label", "Call title", "Название звонка"],
    ["calls.rename_speaker_label", "Speaker name", "Имя участника"],
    ["calls.delete_keep", "Keep", "Оставить"],
    ["calls.error.not_found", "This call is no longer available.", "Этот звонок больше недоступен."],
    ["calls.error.in_use", "Could not delete: {file} is in use", "Не удалось удалить: файл {file} используется"],
  ];
  for (const [id, wantEn, wantRu] of texts) {
    it(`${id}`, () => {
      expect(EN[id]).toBe(wantEn);
      expect(RU[id]).toBe(wantRu);
    });
  }
  it("calls.error.not_found names no folder (the T-255 negative holds)", () => {
    expect(EN["calls.error.not_found"]).not.toMatch(/folder/i);
    expect(RU["calls.error.not_found"]).not.toMatch(/папк/i);
  });
});

describe("catalog: the new calls.error.io.* ids exist in EN and RU", () => {
  for (const reason of REASONS) {
    it(`calls.error.io.${reason}`, () => {
      expect(EN[`calls.error.io.${reason}`]).toBeTruthy();
      expect(RU[`calls.error.io.${reason}`]).toBeTruthy();
    });
  }
});

describe("failed reasons and speaker colours", () => {
  it("every FailReason of the fixture maps to an existing calls.failed.* id", () => {
    const reasons = wire.list.calls.flatMap((c) => ("failReason" in c ? [c.failReason as never] : []));
    expect(reasons.length).toBe(6);
    for (const r of reasons) {
      const id = failedMessageId(r);
      expect(EN[id], `en ${id}`).toBeTruthy();
      expect(RU[id], `ru ${id}`).toBeTruthy();
    }
    expect(failedMessageId("engineNotSetUp" as never)).toBe("calls.failed.engine_not_set_up");
    expect(failedMessageId("key" as never)).toBe("calls.failed.key");
  });
  it("D6: a fixed, distinct colour per speaker id", () => {
    expect(speakerColor("me")).toBeTruthy();
    expect(speakerColor("s1")).toBeTruthy();
    expect(speakerColor("me")).not.toBe(speakerColor("s1"));
    expect(speakerColor("me")).toBe(speakerColor("me"));
  });
});
