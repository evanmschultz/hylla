// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { createElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// Transform the graph the specs re-import while collecting, where no test
// timeout runs. Cold, it costs seconds under load inside the first spec's 5 s,
// and a spec timed out inside `act` leaves React's act queue open for the next.
import "./openFeature";
import "./useTabs";
import "@/modules/sidebar/DesktopSessions";
import "@/modules/sidebar/lib/desktopSession";
import "@/modules/terminal/lib/remote-bridge";

type Raw = { message?: unknown; end?: true; index: number };
const callbacks = new Map<number, (raw: Raw) => void>();
const invoke = vi.fn(
  async (_cmd: string, _args?: unknown, _opts?: unknown) => null as unknown,
);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown, opts?: unknown) =>
    invoke(cmd, args, opts),
  transformCallback: (fn: (raw: Raw) => void) => {
    const id = callbacks.size + 1;
    callbacks.set(id, fn);
    return id;
  },
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

const constructed = vi.fn();
// Hoisted: the mock's static field reads it when the warm-up imports load.
const getByLabel = vi.hoisted(() => vi.fn(async (_label: string) => null));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  WebviewWindow: class {
    static getByLabel = getByLabel;
    constructor(label: string, options: unknown) {
      constructed(label, options);
    }
    once(event: string, fn: (e: unknown) => void) {
      if (event === "tauri://created") fn({});
      return Promise.resolve(() => {});
    }
  },
}));

function viewport(compact: boolean): void {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: compact && query === "(max-width: 767px)",
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

/**
 * The Tauri v2 runtime probe `isTauriRuntime` reads. jsdom has no such global, so a test wanting
 * the DESKTOP arm must say so — without it the code takes the browser arm, which is the real
 * behaviour there and not a mock artefact.
 *
 * A CALLABLE `invoke` is what the probe requires: the global's name alone is worn by stubs and
 * half-initialised webviews that cannot carry a call.
 */
function tauriRuntime(): void {
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke: async () => null });
}

async function load() {
  vi.resetModules();
  const { openFeature } = await import("./openFeature");
  const { useTabs } = await import("./useTabs");
  return { openFeature, useTabs };
}

beforeEach(() => {
  constructed.mockClear();
  getByLabel.mockClear();
  invoke.mockReset();
  callbacks.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe("graph and kanban open as tabs on the phone", () => {
  it("the desktop build at phone width opens a window and adds no tab", async () => {
    viewport(true);
    tauriRuntime();
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("graph", result.current.openFeatureTab));
    expect(constructed).toHaveBeenCalledWith(
      "graph",
      expect.objectContaining({ url: "graph.html" }),
    );
    expect(result.current.tabs.some((t) => t.kind === "graph")).toBe(false);
  });

  it("phone: open graph adds a graph tab and never constructs a WebviewWindow", async () => {
    viewport(true);
    vi.stubEnv("MODE", "mobile");
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("graph", result.current.openFeatureTab));
    const graph = result.current.tabs.filter((t) => t.kind === "graph");
    expect(graph).toHaveLength(1);
    expect(result.current.activeId).toBe(graph[0].id);

    await act(() => openFeature("graph", result.current.openFeatureTab));
    expect(result.current.tabs.filter((t) => t.kind === "graph")).toHaveLength(
      1,
    );
    expect(constructed).not.toHaveBeenCalled();
    expect(getByLabel).not.toHaveBeenCalled();
  });

  it("phone: open kanban adds a kanban tab and never constructs a WebviewWindow", async () => {
    viewport(true);
    vi.stubEnv("MODE", "mobile");
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("kanban", result.current.openFeatureTab));
    const kanban = result.current.tabs.filter((t) => t.kind === "kanban");
    expect(kanban).toHaveLength(1);
    expect(result.current.activeId).toBe(kanban[0].id);
    expect(constructed).not.toHaveBeenCalled();
  });

  it("the phone build opens a tab even at desktop width", async () => {
    viewport(false);
    vi.stubEnv("MODE", "mobile");
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("graph", result.current.openFeatureTab));
    expect(result.current.tabs.some((t) => t.kind === "graph")).toBe(true);
    expect(constructed).not.toHaveBeenCalled();
  });

  it("desktop width keeps the separate window and adds no tab", async () => {
    viewport(false);
    tauriRuntime();
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("kanban", result.current.openFeatureTab));
    expect(constructed).toHaveBeenCalledWith(
      "kanban",
      expect.objectContaining({ url: "kanban.html" }),
    );
    expect(result.current.tabs.some((t) => t.kind === "kanban")).toBe(false);
  });

  /**
   * The browser build — the devserver, and the only build Playwright can drive — has no
   * WebviewWindow to construct. Without the tab arm the feature is unreachable there rather than
   * merely unwindowed, so this locks REACHABILITY, not a preference about windows.
   *
   * Its control is the test above: the same call at the same width WITH the runtime present still
   * opens a window and adds no tab, so a starter that always tabbed would fail there.
   */
  it("a plain browser at desktop width opens a tab, because it has no window to open", async () => {
    viewport(false);
    const { openFeature, useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    await act(() => openFeature("kanban", result.current.openFeatureTab));
    expect(result.current.tabs.filter((t) => t.kind === "kanban")).toHaveLength(
      1,
    );
    expect(constructed).not.toHaveBeenCalled();
    expect(getByLabel).not.toHaveBeenCalled();
  });
});

/**
 * The starting tab list is what a fresh profile meets, and nothing else asserted
 * it: deleting the home tab from `useTabs` left every other test in this file
 * green, so the first screen could be removed without a single red.
 */
describe("a fresh profile starts on the home tab", () => {
  it("opens a home tab titled Welcome, first in the list and active", async () => {
    const { useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    const [first] = result.current.tabs;
    expect(first.kind).toBe("home");
    expect(first.title).toBe("Welcome");
    // ACTIVE, not merely present: a home tab behind the terminal is a tab
    // nobody meets.
    expect(result.current.activeId).toBe(first.id);
  });

  it("starts a terminal beside it, so the shell is one click away", async () => {
    const { useTabs } = await load();
    const { result } = renderHook(() => useTabs());

    expect(
      result.current.tabs.filter((t) => t.kind === "terminal"),
    ).toHaveLength(1);
  });
});

describe("desktop sessions in the drawer", () => {
  it("drawer desktop-sessions row attaches the session in a terminal tab", async () => {
    viewport(true);
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "remote_sessions") {
        return [{ id: 7, cols: 80, rows: 24, shell_pid: 4242 }];
      }
      if (cmd === "remote_pty_attach") return { cols: 100, rows: 30 };
      return null;
    });
    const { useTabs } = await load();
    const { DesktopSessions } = await import(
      "@/modules/sidebar/DesktopSessions"
    );
    const { attachRemote } = await import(
      "@/modules/terminal/lib/remote-bridge"
    );
    const tabs = renderHook(() => useTabs());
    render(
      createElement(DesktopSessions, {
        device: "iPhone",
        onAttach: tabs.result.current.attachDesktopSessionTab,
      }),
    );

    fireEvent.click(await screen.findByRole("button", { name: /Session 7/ }));
    const attached = tabs.result.current.tabs.find(
      (t) => t.kind === "terminal" && t.remote !== undefined,
    );
    if (attached?.kind !== "terminal" || !attached.remote) {
      throw new Error("no attached terminal tab");
    }
    expect(tabs.result.current.activeId).toBe(attached.id);
    expect(attached.remote.sessionId).toBe(7);

    const seen: string[] = [];
    const pty = attachRemote(attached.remote, {
      onData: (bytes) => seen.push(`data:${new TextDecoder().decode(bytes)}`),
      onSize: (c, r) => seen.push(`size:${c}x${r}`),
      onReplayBegin: (t) => seen.push(`replay:${t}`),
      onClose: (info) => seen.push(`close:${info?.kind}`),
    });
    const call = invoke.mock.calls.find(([c]) => c === "remote_pty_attach");
    const args = call?.[1] as { id: number; device: string; onData: string };
    expect(args.id).toBe(7);
    expect(args.device).toBe("iPhone");
    const channel = Number(args.onData.replace("__CHANNEL__:", ""));
    const deliver = callbacks.get(channel);
    if (!deliver) throw new Error("onData is not a registered channel");

    deliver({ message: { size: { cols: 100, rows: 30 } }, index: 0 });
    deliver({ message: new TextEncoder().encode("hi").buffer, index: 2 });
    deliver({ message: { replay: "begin", truncated: false }, index: 1 });
    deliver({ end: true, index: 3 });
    expect(seen).toEqual([
      "size:100x30",
      "replay:false",
      "data:hi",
      "close:session-ended",
    ]);

    await pty.write("ls\r");
    const write = invoke.mock.calls.find(([c]) => c === "pty_write");
    expect(write).toBeUndefined();
  });

  it("typing into an attached session writes to that desktop pty", async () => {
    invoke.mockResolvedValue(null);
    const { desktopSession } = await import(
      "@/modules/sidebar/lib/desktopSession"
    );
    const { attachRemote } = await import(
      "@/modules/terminal/lib/remote-bridge"
    );
    const pty = attachRemote(
      { ...desktopSession("iPhone"), sessionId: 9 },
      {
        onData: () => {},
        onSize: () => {},
        onReplayBegin: () => {},
        onClose: () => {},
      },
    );
    await pty.write("ls\r");
    const write = invoke.mock.calls.find(([c]) => c === "pty_write");
    expect(new TextDecoder().decode(write?.[1] as Uint8Array)).toBe("ls\r");
    expect(write?.[2]).toEqual({ headers: { "x-pty-id": "9" } });
  });
});
