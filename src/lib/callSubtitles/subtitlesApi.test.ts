// T-313 red tests: the one IPC module of the call-subtitles page (specs/008-call-live-subtitles
// contracts/ipc.md "Window call-subtitles"; T-313 analysis invariant: the IPC names and the
// failure branch).
//
// Export contract of src/lib/callSubtitles/subtitlesApi.ts (the developer implements against it):
//   onView(handler(view)): Promise<UnlistenFn>      listen("subtitles://view")   payload SubtitleView
//   subtitlesState(): Promise<SubtitleView>        invoke("call_subtitles_state")    no args
//   drawn(rev): Promise<null>                      invoke("call_subtitles_drawn", { rev })
//   off(): Promise<null>                           invoke("call_subtitles_off")      no args
//   startDrag(): Promise<void>                     getCurrentWindow().startDragging()
//                                                  -> plugin:window|start_dragging { label }
//   startResize(direction): Promise<void>          getCurrentWindow().startResizeDragging(direction)
//                                                  -> plugin:window|start_resize_dragging { label, value: direction }
// plus the wire types (SubtitleView incl. lang / rev / style, SubtitleEntry's three kinds,
// SubtitleStyle, SubtitleTrack). The two window commands are the package's own
// (@tauri-apps/api 2.12.1 window.js, startDragging / startResizeDragging, with the label the tauri
// metadata reports): the test runs the real package over a stubbed `window.__TAURI_INTERNALS__`,
// so a module that invokes them by hand with a hard-coded label fails. The module decides
// nothing: values reach the caller as the shell sent them, and a rejection or a refused listen
// reaches the caller unchanged. Data: core's own wire (e2e/fixtures/call-subtitles-wire.json).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import wire from "../../../e2e/fixtures/call-subtitles-wire.json";

const invoke = vi.fn();
const listen = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => listen(...args) }));

const api = await import("./subtitlesApi");

const fixture = wire as unknown as Record<string, unknown>;

/**
 * The tauri internals the real window module reads and invokes through: which window is the
 * current one, and the IPC itself (vitest runs node_modules as they are, so the package's own
 * `invoke` reaches `window.__TAURI_INTERNALS__.invoke`; the mock of `@tauri-apps/api/core`
 * catches the module's direct calls).
 */
function stubCurrentWindow(label: string): void {
  vi.stubGlobal("window", {
    __TAURI_INTERNALS__: { invoke: (...args: unknown[]) => invoke(...args), metadata: { currentWindow: { label } } },
  });
}

/** The recorded calls as (command, args): the package's own invoke adds a third argument. */
const recorded = () => invoke.mock.calls.map((c) => c.slice(0, 2));

/** Tauri's eight resize directions (window.d.ts 2.12.1, `ResizeDirection`), in its order. */
const DIRECTIONS = [
  "East",
  "North",
  "NorthEast",
  "NorthWest",
  "South",
  "SouthEast",
  "SouthWest",
  "West",
] as const;

beforeEach(() => {
  invoke.mockReset();
  listen.mockReset();
  stubCurrentWindow("call-subtitles");
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("commands: name and args exactly as the contract", () => {
  it("subtitlesState invokes call_subtitles_state with no args and resolves with the view unchanged", async () => {
    invoke.mockResolvedValueOnce(structuredClone(fixture.lines_ru));
    await expect(api.subtitlesState()).resolves.toEqual(fixture.lines_ru);
    expect(invoke.mock.calls).toEqual([["call_subtitles_state"]]);
  });

  it("drawn(7) invokes call_subtitles_drawn { rev: 7 }", async () => {
    invoke.mockResolvedValueOnce(null);
    await expect(api.drawn(7)).resolves.toBeNull();
    expect(invoke.mock.calls).toEqual([["call_subtitles_drawn", { rev: 7 }]]);
  });

  it("drawn passes the rev it was given, not a constant", async () => {
    invoke.mockResolvedValue(null);
    await api.drawn(2);
    await api.drawn(9);
    expect(invoke.mock.calls).toEqual([
      ["call_subtitles_drawn", { rev: 2 }],
      ["call_subtitles_drawn", { rev: 9 }],
    ]);
  });

  it("off invokes call_subtitles_off with no args", async () => {
    invoke.mockResolvedValueOnce(null);
    await expect(api.off()).resolves.toBeNull();
    expect(invoke.mock.calls).toEqual([["call_subtitles_off"]]);
  });
});

describe("window commands: through getCurrentWindow(), with the label tauri reports", () => {
  it("startDrag invokes plugin:window|start_dragging { label } and nothing else", async () => {
    await expect(api.startDrag()).resolves.toBeUndefined();
    expect(recorded()).toEqual([["plugin:window|start_dragging", { label: "call-subtitles" }]]);
  });

  it("startResize(direction) invokes plugin:window|start_resize_dragging { label, value } for the eight directions", async () => {
    for (const direction of DIRECTIONS) {
      await expect(api.startResize(direction)).resolves.toBeUndefined();
    }
    expect(recorded()).toEqual(
      DIRECTIONS.map((direction) => ["plugin:window|start_resize_dragging", { label: "call-subtitles", value: direction }]),
    );
  });

  it("the label is the current window's, not a constant", async () => {
    stubCurrentWindow("another-window");
    await api.startDrag();
    await api.startResize("SouthEast");
    expect(recorded()).toEqual([
      ["plugin:window|start_dragging", { label: "another-window" }],
      ["plugin:window|start_resize_dragging", { label: "another-window", value: "SouthEast" }],
    ]);
  });
});

describe("failure branch: a rejection reaches the caller unchanged", () => {
  // One failing call per case (F-024): the fake rejects once, the call after it is answered.
  const cases: [string, string, () => Promise<unknown>][] = [
    ["subtitlesState", "call_subtitles_state", () => api.subtitlesState()],
    ["drawn", "call_subtitles_drawn", () => api.drawn(3)],
    ["off", "call_subtitles_off", () => api.off()],
    ["startDrag", "plugin:window|start_dragging", () => api.startDrag()],
    ["startResize", "plugin:window|start_resize_dragging", () => api.startResize("SouthEast")],
  ];

  for (const [name, command, call] of cases) {
    it(`${name} rejects with the shell's rejection as is, and only once`, async () => {
      invoke.mockRejectedValueOnce("shell refused (fake)");
      await expect(call()).rejects.toBe("shell refused (fake)");
      expect(invoke).toHaveBeenCalledTimes(1);
      expect(invoke.mock.calls[0]?.[0]).toBe(command);
      // The fake failed exactly one call: the next one is answered again.
      invoke.mockResolvedValueOnce(null);
      await call();
      expect(invoke).toHaveBeenCalledTimes(2);
    });
  }
});

describe("listeners", () => {
  it("onView listens to subtitles://view, hands the handler the payload unchanged, and returns the unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValueOnce(unlisten);
    const handler = vi.fn();
    const got = await api.onView(handler);
    expect(listen).toHaveBeenCalledTimes(1);
    expect(listen.mock.calls[0]?.[0]).toBe("subtitles://view");
    expect(got).toBe(unlisten);
    const payload = structuredClone(fixture.overflow_waiting);
    listen.mock.calls[0]?.[1]({ event: "subtitles://view", id: 1, payload });
    expect(handler.mock.calls).toEqual([[fixture.overflow_waiting]]);
  });

  it("onView: a refused listen rejects to the caller", async () => {
    listen.mockRejectedValueOnce("listen subtitles://view refused (fake)");
    await expect(api.onView(vi.fn())).rejects.toBe("listen subtitles://view refused (fake)");
    expect(listen).toHaveBeenCalledTimes(1);
  });
});
