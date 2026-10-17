// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs/lib/useTabs";
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

/** What the desktop answers to a second read of its shells. */
const desktop = vi.hoisted(() => ({
  read: null as unknown,
  refuse: null as string | null,
  asked: 0,
}));

// The desktop answers at the true boundary, Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd) => {
      if (cmd === "pty_shells_read") {
        desktop.asked += 1;
        if (desktop.refuse !== null) throw desktop.refuse;
        return desktop.read;
      }
      return cmd === "pty_sessions" ? [] : null;
    },
    { shouldMockEvents: true },
  );
});

const session = await import("@/modules/terminal/lib/useTerminalSession");
const { askShellsAgain } = await import("@/modules/terminal/lib/reattach");
const { useShellsReadAgain } = await import("./useTerminalsElsewhere");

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
});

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

  it("a read that fails again keeps every tab, with the new detail", async () => {
    desktop.refuse = "terminal sessions: still refused";
    const { closed, adopted } = mounted();
    await askShellsAgain();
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
