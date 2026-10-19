// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs/lib/useTabs";
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

/** What the desktop answers to a second read of its shells. */
const desktop = vi.hoisted(() => ({
  read: null as unknown,
  refuse: null as string | null,
  asked: 0,
  opened: [] as Record<string, unknown>[],
}));

// The desktop answers at the true boundary, Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd, args) => {
      if (cmd === "pty_shells_read") {
        desktop.asked += 1;
        if (desktop.refuse !== null) throw desktop.refuse;
        return desktop.read;
      }
      if (cmd === "pty_open") {
        desktop.opened.push((args ?? {}) as Record<string, unknown>);
        return 101;
      }
      return cmd === "pty_sessions" ? [] : null;
    },
    { shouldMockEvents: true },
  );
});

const session = await import("@/modules/terminal/lib/useTerminalSession");
const { askShellsAgain } = await import("@/modules/terminal/lib/reattach");
const { useShellsReadAgain } = await import("./useTerminalsElsewhere");
const pool = await import("@/modules/terminal/lib/rendererPool");

/** A desktop tab whose one pane names terminal `pty`. */
const tab = (id: number, leaf: number, pty: number) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: "zsh",
    activeLeafId: leaf,
    paneTree: { kind: "leaf", id: leaf, pty },
  }) as unknown as Tab;

const tabs = [tab(1, 30, 7), tab(2, 40, 8), tab(3, 50, 9)];
const unread = { kind: "unread", error: "terminal sessions: refused" } as const;

afterEach(() => {
  cleanup();
  for (const leaf of [30, 40, 50]) session.disposeSession(leaf);
  desktop.read = null;
  desktop.refuse = null;
  desktop.asked = 0;
  desktop.opened = [];
  vi.unstubAllGlobals();
  for (const host of hosts.splice(0)) host.remove();
});

const hosts: HTMLElement[] = [];

/** Shows `leafId`'s pane, as its tab coming on screen does. */
async function show(leafId: number): Promise<void> {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
  const el = document.createElement("div");
  document.body.append(el);
  hosts.push(el);
  renderHook(() =>
    session.useTerminalSession({
      leafId,
      container: { current: el },
      visible: true,
    }),
  );
  await vi.waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
}

function mounted() {
  const closed: number[] = [];
  const adopted: number[] = [];
  for (const leaf of [30, 40, 50]) session.claimEndedShell(leaf, unread);
  renderHook(() =>
    useShellsReadAgain(
      true,
      { current: tabs },
      (leaf) => closed.push(leaf),
      (pty) => adopted.push(pty),
    ),
  );
  return { closed, adopted };
}

// DL-661 item 3, proof 4: a tab whose shells could not be read offered only a
// new shell, though its old one might still be running. "Try again" reads
// them again and settles every such tab by what the read says.
describe("Try again on tabs whose shells could not be read", () => {
  it("takes back a live shell, closes a closed one, says why another ended, and tabs a live one no tab names", async () => {
    desktop.read = { live: [7, 12], closed: [8], ended: "restart" };
    const { closed, adopted } = mounted();
    await askShellsAgain();
    expect({
      asked: desktop.asked,
      notices: [30, 40, 50].map(session.endedNotice),
      closed,
      adopted,
    }).toEqual({
      asked: 1,
      notices: [null, unread, { kind: "ended", why: "restart" }],
      closed: [40],
      adopted: [12],
    });
  });

  // Proof 5 (K2): after a paused service came back, the pink "could not
  // read" banner stayed, saying what was no longer true.
  it("clears the could-not-read banner once a read works", async () => {
    const { toast } = await import("sonner");
    const dismiss = vi.spyOn(toast, "dismiss");
    desktop.refuse = "terminal sessions: the service did not answer";
    mounted();
    await askShellsAgain();
    expect(dismiss).not.toHaveBeenCalledWith("terminal-read");
    desktop.refuse = null;
    desktop.read = { live: [7, 8, 9], closed: [], ended: "stopped" };
    await askShellsAgain();
    expect(dismiss).toHaveBeenCalledWith("terminal-read");
    dismiss.mockRestore();
  });

  // The banner says the terminals could not be read. Any read of them that
  // works, as the list every surface reads, makes that untrue, Try again or
  // not.
  it("clears the could-not-read banner on any read of the terminals that works", async () => {
    const { toast } = await import("sonner");
    const { refreshTerminalNames } = await import(
      "@/modules/terminal/lib/terminalNames"
    );
    const dismiss = vi.spyOn(toast, "dismiss");
    desktop.refuse = "terminal sessions: the service did not answer";
    mounted();
    await askShellsAgain();
    const afterFailure = dismiss.mock.calls.some(
      (c) => c[0] === "terminal-read",
    );
    await refreshTerminalNames();
    expect([afterFailure, desktop.asked]).toEqual([false, 1]);
    expect(dismiss).toHaveBeenCalledWith("terminal-read");
    dismiss.mockRestore();
  });

  // The read says the shell ended with the restart: the pane is now a kept
  // tab like any other, so its new shell names the saved terminal it takes
  // the place of, and every phone showing that tab follows it there.
  it("a pane the read finds ended starts its new shell in its saved terminal's place", async () => {
    desktop.read = { live: [7], closed: [], ended: "restart" };
    mounted();
    await askShellsAgain();
    expect(session.endedNotice(50)).toEqual({ kind: "ended", why: "restart" });
    await show(50);
    await session.respawnSession(50);
    expect(desktop.opened.map((a) => a.replaces)).toEqual([9]);
  });

  // The phone's Try again on the same tab reaches this window through the
  // computer: it reads again, exactly as its own button does.
  it("reads again when a phone asks, through the computer", async () => {
    const { emit } = await import("@tauri-apps/api/event");
    const { READ_AGAIN_EVENT } = await import(
      "@/modules/terminal/lib/reattach"
    );
    desktop.read = { live: [7], closed: [], ended: "restart" };
    mounted();
    await emit(READ_AGAIN_EVENT);
    await vi.waitFor(() => expect(session.endedNotice(30)).toBe(null));
    expect(desktop.asked).toBe(1);
  });

  // Nothing here waits on a read: a phone's ask reads nothing, and says no
  // failure over tabs that show their shells.
  it("a phone's ask with no tab to read reads nothing", async () => {
    const { emit } = await import("@tauri-apps/api/event");
    const { READ_AGAIN_EVENT } = await import(
      "@/modules/terminal/lib/reattach"
    );
    renderHook(() =>
      useShellsReadAgain(
        true,
        { current: tabs },
        () => {},
        () => {},
      ),
    );
    await emit(READ_AGAIN_EVENT);
    await new Promise((r) => setTimeout(r, 20));
    expect(desktop.asked).toBe(0);
  });

  it("a read that fails again keeps every tab, with the new detail", async () => {
    desktop.refuse = "terminal sessions: still refused";
    // A phone that asked hears it through the computer, as it hears any
    // event the window says.
    const { listen } = await import("@tauri-apps/api/event");
    const { READ_AGAIN_FAILED_EVENT } = await import(
      "@/modules/terminal/lib/reattach"
    );
    const heard: unknown[] = [];
    const off = await listen(READ_AGAIN_FAILED_EVENT, (e) =>
      heard.push(e.payload),
    );
    const { closed, adopted } = mounted();
    await askShellsAgain();
    await vi.waitFor(() =>
      expect(heard).toEqual([{ error: "terminal sessions: still refused" }]),
    );
    off();
    const still = {
      kind: "unread",
      error: "terminal sessions: still refused",
    };
    expect({
      notices: [30, 40, 50].map(session.endedNotice),
      closed,
      adopted,
    }).toEqual({ notices: [still, still, still], closed: [], adopted: [] });
  });
});
