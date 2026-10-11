// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentNotification, AgentSession } from "../lib/types";

// A read mark is written to the desktop, which keeps the notices (proven
// against the real work.db in `src-tauri/src/bell.rs`).
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, args) => {
    if (cmd !== "hylla_bell_read") throw new Error(`asked for ${cmd}`);
    return ((args as { ids: string[] }).ids ?? []).length;
  });
});

import { useAgentStore } from "./agentStore";
import {
  attentionByTab,
  attentionCount,
  terminalAttention,
  terminalNewsItems,
} from "./attention";

const waiting = (leafId: number, tabId: number): AgentSession => ({
  leafId,
  tabId,
  agent: "claude",
  status: "waiting",
  startedAt: 0,
  lastActivityAt: 0,
  attentionSince: 0,
});
const working = (leafId: number, tabId: number): AgentSession => ({
  ...waiting(leafId, tabId),
  status: "working",
});
const notice = (
  id: string,
  tabId: number,
  kind: AgentNotification["kind"],
  read = false,
): AgentNotification => ({
  id,
  source: "terminal",
  leafId: tabId * 10,
  tabId,
  agent: "claude",
  kind,
  at: 0,
  read,
});

describe("what wants the reader, counted one way", () => {
  const state = {
    sessions: { 10: waiting(10, 1), 20: working(20, 2), 30: waiting(30, 3) },
    localAgent: { status: "waiting" },
    notifications: [
      notice("a", 2, "finished"),
      // The notice that an agent waits is that same wait: never counted twice.
      notice("b", 1, "attention"),
      notice("c", 2, "error"),
      notice("d", 3, "finished", true),
      notice("e", 1, "question"),
    ],
  };

  it("counts every waiting agent and every unread notice for the bell and the sidebar button", () => {
    // Waiting: tabs 1 and 3 and the local agent. Unread: a, c, e.
    expect(attentionCount(state)).toBe(6);
  });

  it("leaves board notices to the board's own count on the phone's Terminals item", () => {
    expect(terminalAttention(state)).toBe(5);
  });

  it("says it per terminal tab, leaving out tabs with nothing", () => {
    expect([...attentionByTab(state).entries()].sort()).toEqual([
      [1, 1],
      [2, 2],
      [3, 1],
    ]);
  });

  it("counts a notice another page kept, in no tab here: its numbers are that page's", () => {
    const away = { ...notice("z", 2, "finished"), elsewhere: true };
    const s = { ...state, notifications: [away] };
    expect(attentionCount(s)).toBe(4);
    expect([...attentionByTab(s).entries()].sort()).toEqual([
      [1, 1],
      [3, 1],
    ]);
    expect(
      terminalNewsItems(s).find((i) => i.key === "notice:z")?.tabId,
    ).toBeNull();
  });
});

describe("a terminal seen is a terminal read", () => {
  afterEach(() => useAgentStore.setState({ notifications: [] }));

  it("marks only that tab's terminal notices read, never a board notice", () => {
    useAgentStore.setState({
      notifications: [
        notice("a", 2, "finished"),
        notice("b", 3, "finished"),
        notice("c", 2, "question"),
      ],
    });
    useAgentStore.getState().markTabRead(2);
    const read = Object.fromEntries(
      useAgentStore.getState().notifications.map((n) => [n.id, n.read]),
    );
    expect(read).toEqual({ a: true, b: false, c: false });
  });

  it("never marks read a notice another page kept under the same tab number", () => {
    useAgentStore.setState({
      notifications: [{ ...notice("a", 2, "finished"), elsewhere: true }],
    });
    useAgentStore.getState().markTabRead(2);
    expect(useAgentStore.getState().notifications[0].read).toBe(false);
  });

  it("changes nothing where nothing was unread, so nothing re-renders", () => {
    const before = [notice("a", 2, "finished", true)];
    useAgentStore.setState({ notifications: before });
    useAgentStore.getState().markTabRead(2);
    expect(useAgentStore.getState().notifications).toBe(before);
  });
});
