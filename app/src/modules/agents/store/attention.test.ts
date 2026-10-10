import { afterEach, describe, expect, it } from "vitest";
import type { AgentNotification, AgentSession } from "../lib/types";
import { useAgentStore } from "./agentStore";
import { attentionByTab, attentionCount, terminalAttention } from "./attention";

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

  it("changes nothing where nothing was unread, so nothing re-renders", () => {
    const before = [notice("a", 2, "finished", true)];
    useAgentStore.setState({ notifications: before });
    useAgentStore.getState().markTabRead(2);
    expect(useAgentStore.getState().notifications).toBe(before);
  });
});
