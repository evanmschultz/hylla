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
import "./useTabs";
import "@/modules/phoneNav/TerminalsList";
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
  const { useTabs } = await import("./useTabs");
  return { useTabs };
}

beforeEach(() => {
  invoke.mockReset();
  callbacks.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

/**
 * One app: the desktop, the phone and the browser all open the graph and the
 * board as tabs in the window the user is already in. That no window is asked
 * for is locked end to end by `kanban-reachable.spec.ts` and
 * `graph-reachable.spec.ts`, which record every window request.
 */
describe("graph and kanban open as tabs in the one window", () => {
  const builds = [
    { name: "desktop app", setup: () => tauriRuntime() },
    { name: "phone app", setup: () => vi.stubEnv("MODE", "mobile") },
    { name: "plain browser", setup: () => {} },
  ];

  for (const build of builds) {
    it(`${build.name}: one tab per kind, active, reused on reopen`, async () => {
      viewport(false);
      build.setup();
      const { useTabs } = await load();
      const { result } = renderHook(() => useTabs());

      act(() => {
        result.current.openFeatureTab("kanban");
      });
      const kanban = result.current.tabs.filter((t) => t.kind === "kanban");
      expect(kanban).toHaveLength(1);
      expect(result.current.activeId).toBe(kanban[0].id);

      act(() => {
        result.current.openFeatureTab("graph");
      });
      act(() => {
        result.current.openFeatureTab("kanban");
      });
      expect(
        result.current.tabs.filter((t) => t.kind === "kanban"),
      ).toHaveLength(1);
      expect(
        result.current.tabs.filter((t) => t.kind === "graph"),
      ).toHaveLength(1);
      expect(result.current.activeId).toBe(kanban[0].id);
    });
  }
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

// DL-645 item 1: the phone never owns a terminal, and opening the phone app
// starts none on the computer: a fresh phone opens on the board, and a
// terminal starts only when the person asks for one.
describe("a fresh phone starts on the board", () => {
  it("opens the board, active, with no terminal to start", async () => {
    vi.stubEnv("MODE", "mobile");
    const { useTabs } = await load();
    const { result } = renderHook(() => useTabs());
    expect({
      kinds: result.current.tabs.map((t) => t.kind),
      active: result.current.tabs.find((t) => t.id === result.current.activeId)
        ?.kind,
    }).toEqual({ kinds: ["kanban"], active: "kanban" });
  });
});

// F1, DL-653 item 1: a terminal a phone starts is a normal desktop tab at
// once. It joins the tabs without taking the screen from what the person is
// doing, its pane takes the running shell when first shown, and a terminal a
// tab already holds gets no second tab.
describe("a terminal opened elsewhere", () => {
  it("gets a tab of its own, out of the way, bound to its shell", async () => {
    tauriRuntime();
    const { useTabs } = await load();
    const { result } = renderHook(() => useTabs());
    const before = result.current.activeId;
    let added: number | null = null;
    act(() => {
      added = result.current.adoptShellTab(57);
    });
    const tab = result.current.tabs.find((t) => t.id === added);
    expect({
      kind: tab?.kind,
      pane: tab?.kind === "terminal" ? tab.paneTree : null,
      active: result.current.activeId,
    }).toEqual({
      kind: "terminal",
      pane: {
        kind: "leaf",
        id: tab?.kind === "terminal" ? tab.activeLeafId : -1,
        pty: 57,
      },
      active: before,
    });

    act(() => {
      added = result.current.adoptShellTab(57);
    });
    expect({
      again: added,
      tabs: result.current.tabs.filter(
        (t) =>
          t.kind === "terminal" &&
          t.paneTree.kind === "leaf" &&
          t.paneTree.pty === 57,
      ).length,
    }).toEqual({ again: null, tabs: 1 });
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
    const { TerminalsList } = await import("@/modules/phoneNav/TerminalsList");
    const { attachRemote } = await import(
      "@/modules/terminal/lib/remote-bridge"
    );
    const tabs = renderHook(() => useTabs());
    render(
      createElement(TerminalsList, {
        terminals: [],
        activeId: 0,
        onPick: () => {},
        onNew: () => {},
        desktop: {
          device: "iPhone",
          onAttach: tabs.result.current.attachDesktopSessionTab,
        },
        shells: { of: () => null, subscribe: () => () => {} },
      }),
    );

    const row = await screen.findByRole("button", { name: /^Terminal 7/ });
    const named = row.firstElementChild;
    fireEvent.click(row);
    const attached = tabs.result.current.tabs.find(
      (t) => t.kind === "terminal" && t.remote !== undefined,
    );
    if (attached?.kind !== "terminal" || !attached.remote) {
      throw new Error("no attached terminal tab");
    }
    // One shell, one name: the row it was picked from and the tab it opens.
    // It is the terminal's own name, never one the reader gave this tab.
    expect(attached.sessionTitle).toBe(named?.textContent);
    expect(attached.sessionTitle).toBe("Terminal 7");
    expect(attached.customTitle).toBeUndefined();
    expect(tabs.result.current.activeId).toBe(attached.id);
    expect(attached.remote.sessionId).toBe(7);

    const seen: string[] = [];
    const pty = attachRemote(attached.remote, {
      onData: (bytes) => seen.push(`data:${new TextDecoder().decode(bytes)}`),
      onSize: (c, r) => seen.push(`size:${c}x${r}`),
      onReplayBegin: (t) => seen.push(`replay:${t}`),
      onReplaySizes: (sizes) => seen.push(`sizes:${sizes.length}`),
      onReplayEnd: () => seen.push("replay-end"),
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

    // An ended session takes no typing, and says so rather than dropping it.
    await expect(pty.write("ls\r")).rejects.toThrow(/Typing was not sent/);
    const write = invoke.mock.calls.find(([c]) => c === "pty_write");
    expect(write).toBeUndefined();
  });

  it("opening a shell that is already open goes to its tab", async () => {
    viewport(true);
    const { useTabs } = await load();
    const { desktopSession } = await import(
      "@/modules/sidebar/lib/desktopSession"
    );
    const { result } = renderHook(() => useTabs());
    const open = (sessionId: number, shellPid: number) => {
      let id = -1;
      act(() => {
        id = result.current.attachDesktopSessionTab({
          ...desktopSession("iPhone"),
          sessionId,
          shellPid,
        });
      });
      return id;
    };
    const mirrors = () =>
      result.current.tabs.filter(
        (t) => t.kind === "terminal" && t.remote !== undefined,
      );

    const first = open(7, 4242);
    const other = open(8, 4300);
    expect(result.current.activeId).toBe(other);
    // The same shell again, twice: no new tab, and the first one is shown.
    expect(open(7, 4242)).toBe(first);
    expect(open(7, 4242)).toBe(first);
    expect(mirrors()).toHaveLength(2);
    expect(result.current.activeId).toBe(first);

    // The desktop restarted and gave the number to another shell: that is a
    // different terminal, so it gets its own tab.
    const reused = open(7, 5555);
    expect(reused).not.toBe(first);
    expect(mirrors()).toHaveLength(3);
  });

  // A kept tab whose terminal the desktop lists running again: its view never
  // attached, so the same tab takes a fresh one in place. Sending it to its
  // own tab by the "already open" rule would leave the dead view on screen.
  it("a tab mirroring the terminal takes a fresh view of it in place", async () => {
    viewport(true);
    const { useTabs } = await load();
    const { desktopSession } = await import(
      "@/modules/sidebar/lib/desktopSession"
    );
    const { result } = renderHook(() => useTabs());
    const remote = { ...desktopSession("iPhone"), sessionId: 7, shellPid: 42 };
    let tabId = -1;
    act(() => {
      tabId = result.current.attachDesktopSessionTab(remote);
    });
    const leafOf = (id: number) => {
      const t = result.current.tabs.find((x) => x.id === id);
      return t?.kind === "terminal" ? t.activeLeafId : null;
    };
    const before = leafOf(tabId);
    let mirrored = -1;
    act(() => {
      mirrored = result.current.mirrorLeafTab(before ?? -1, remote);
    });
    const after = leafOf(tabId);
    expect({
      same: mirrored === tabId,
      fresh: after !== null && after !== before,
      tabs: result.current.tabs.filter(
        (t) => t.kind === "terminal" && t.remote?.sessionId === 7,
      ).length,
    }).toEqual({ same: true, fresh: true, tabs: 1 });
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
        onReplaySizes: () => {},
        onReplayEnd: () => {},
        onClose: () => {},
      },
    );
    await pty.write("ls\r");
    const write = invoke.mock.calls.find(([c]) => c === "pty_write");
    expect(new TextDecoder().decode(write?.[1] as Uint8Array)).toBe("ls\r");
    expect(write?.[2]).toEqual({ headers: { "x-pty-id": "9" } });
  });
});
