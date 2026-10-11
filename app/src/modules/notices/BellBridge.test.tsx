// @vitest-environment jsdom

/**
 * Every page shows the one list the desktop keeps: read when the page starts,
 * again whenever any page or phone changes it, and again when the page comes
 * back into view. The desktop's side is proven against the real work.db in
 * `src-tauri/src/bell.rs`; here the Tauri bridge is the boundary.
 */

import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const desk = vi.hoisted(() => ({ lists: 0, kept: [] as unknown[] }));
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd) => {
      if (cmd !== "hylla_bell_list") throw new Error(`asked for ${cmd}`);
      desk.lists += 1;
      return desk.kept;
    },
    { shouldMockEvents: true },
  );
});

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { BELL_CHANGED_EVENT } from "@/modules/agents/lib/bellApi";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { emit } from "@tauri-apps/api/event";
import { BellBridge } from "./BellBridge";

const kept = (id: string) => ({
  id,
  source: "terminal",
  agent: "claude",
  kind: "finished",
  tabId: 1,
  leafId: 1,
  session: 3,
  shellPid: null,
  title: null,
  questionId: null,
  origin: "elsewhere",
  at: "2026-10-11T10:00:00Z",
  read: false,
});

const ids = () => useAgentStore.getState().notifications.map((n) => n.id);

afterEach(() => {
  cleanup();
  desk.lists = 0;
  desk.kept = [];
  useAgentStore.setState({ notifications: [] });
});

describe("the bell's list on this page", () => {
  it("is read when the page starts", async () => {
    desk.kept = [kept("a")];
    render(<BellBridge />);
    await vi.waitFor(() => expect(ids()).toEqual(["a"]));
  });

  it("is read again when any page or phone changes it", async () => {
    render(<BellBridge />);
    await vi.waitFor(() => expect(desk.lists).toBe(1));
    desk.kept = [kept("b"), kept("a")];
    await act(() => emit(BELL_CHANGED_EVENT));
    await vi.waitFor(() => expect(ids()).toEqual(["b", "a"]));
  });

  it("reads once more, not once per change, after a burst of changes", async () => {
    render(<BellBridge />);
    await vi.waitFor(() => expect(desk.lists).toBe(1));
    desk.lists = 0;
    desk.kept = [kept("z")];
    await act(async () => {
      await Promise.all(
        Array.from({ length: 20 }, () => emit(BELL_CHANGED_EVENT)),
      );
    });
    await vi.waitFor(() => expect(ids()).toEqual(["z"]));
    // The read under way, then one more for everything that came meanwhile.
    expect(desk.lists).toBeLessThanOrEqual(2);
  });

  it("on a phone, is read again once the link to the desktop is up", async () => {
    // The phone's first read runs before its link is live and finds nothing;
    // the desktop's kept list must still show once the link comes up.
    setLinkStatus("connecting");
    render(<BellBridge />);
    await vi.waitFor(() => expect(desk.lists).toBe(1));
    desk.kept = [kept("d")];
    act(() => setLinkStatus("live"));
    await vi.waitFor(() => expect(ids()).toEqual(["d"]));
    // A link that drops is no reason to read: there is nothing to read from.
    const reads = desk.lists;
    act(() => setLinkStatus("lost"));
    expect(desk.lists).toBe(reads);
  });

  it("is read again when the page comes back into view", async () => {
    render(<BellBridge />);
    await vi.waitFor(() => expect(desk.lists).toBe(1));
    desk.kept = [kept("c")];
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await vi.waitFor(() => expect(ids()).toEqual(["c"]));
  });
});
