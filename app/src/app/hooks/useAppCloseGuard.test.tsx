// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type QuitClient,
  type QuitReason,
  quitReasonOf,
  useAppCloseGuard,
} from "./useAppCloseGuard";

afterEach(cleanup);

const DIRTY: Tab = {
  id: 3,
  kind: "editor",
  title: "a.md",
  path: "/w/a.md",
  dirty: true,
  preview: false,
  spaceId: "default",
};

/** A desktop whose asks the test raises, recording what the page told it. */
function desktop(ending: () => Promise<number>) {
  const told: string[] = [];
  const asks: Record<string, () => void> = {};
  let system: ((reason: QuitReason) => void) | null = null;
  const client: QuitClient = {
    onCloseRequested: async (ask) => {
      asks.close = ask;
      told.push("listen close");
      return () => told.push("unlisten close");
    },
    onQuitAsked: async (ask) => {
      asks.quit = () => ask("quit");
      system = ask;
      told.push("listen quit");
      return () => told.push("unlisten quit");
    },
    ready: async () => {
      told.push("ready");
    },
    endingTerminals: ending,
    quit: vi.fn(async () => {
      told.push("quit");
    }),
    cancelled: async () => {
      told.push("cancelled");
    },
  };
  /** The Mac's own quit, carrying its reason. */
  const systemQuit = (reason: QuitReason) => {
    if (!system) throw new Error("nothing listens for the quit");
    system(reason);
  };
  return { client, told, asks, systemQuit };
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("useAppCloseGuard", () => {
  it("tells the app it asks only once both the close and the quit are heard", async () => {
    const { client, told } = desktop(async () => 0);
    const { unmount } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    expect(told).toEqual(["listen close", "listen quit", "ready"]);
    expect(document.documentElement.dataset.quitGuard).toBe("armed");
    unmount();
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
  });

  it("asks on a window close and on a quit, every time, and Quit quits", async () => {
    const { client, told, asks } = desktop(async () => 1);
    const tabs = { current: [DIRTY] };
    const { result } = renderHook(() => useAppCloseGuard(tabs, { client }));
    await settle();
    for (const way of ["close", "quit"]) {
      await act(async () => asks[way]());
      expect(result.current.pendingAppClose).toEqual({
        reason: "quit",
        dirtyEditors: 1,
        endingTerminals: 1,
        countError: undefined,
      });
      // The Cancel button, then the dialog closing: one Cancel.
      act(() => result.current.cancelAppClose());
      act(() => result.current.cancelAppClose());
      expect(result.current.pendingAppClose).toBeNull();
    }
    // Nothing dirty, nothing ending: still asked.
    tabs.current = [];
    const quiet = desktop(async () => 0);
    const second = renderHook(() =>
      useAppCloseGuard(tabs, { client: quiet.client }),
    );
    await settle();
    await act(async () => quiet.asks.quit());
    expect(second.result.current.pendingAppClose).toEqual({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
      countError: undefined,
    });
    await act(async () => second.result.current.confirmAppClose());
    // The dialog closing after Quit is no Cancel.
    act(() => second.result.current.cancelAppClose());
    expect(quiet.told).toContain("quit");
    expect(second.result.current.pendingAppClose).toBeNull();
    expect(told).not.toContain("quit");
    // Each Cancel tells the app, so it forgets the frame kept for a quit.
    expect(told.filter((t) => t === "cancelled")).toHaveLength(2);
    expect(quiet.told).not.toContain("cancelled");
  });

  it("still asks when the terminal count fails, and says why", async () => {
    const { client, asks } = desktop(async () => {
      throw new Error("no daemon");
    });
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    expect(result.current.pendingAppClose).toEqual({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: null,
      countError: "Error: no daemon",
    });
  });

  // DL-653 item 2: the question must know a shutdown from a quit to say
  // whether the terminals end.
  it("carries the Mac's reason for a shutdown, restart or logout into the question", async () => {
    const { client, systemQuit } = desktop(async () => 0);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    for (const reason of ["shutdown", "restart", "logout"] as const) {
      await act(async () => systemQuit(reason));
      expect(result.current.pendingAppClose?.reason).toBe(reason);
      act(() => result.current.cancelAppClose());
    }
  });

  it("reads the app's reason words, and a missing reason as a quit", () => {
    for (const word of ["quit", "shutdown", "restart", "logout"]) {
      expect(quitReasonOf(word)).toBe(word);
    }
    expect(quitReasonOf(null)).toBe("quit");
    expect(quitReasonOf(undefined)).toBe("quit");
  });

  it("listens to nothing and arms nothing where it is off", async () => {
    const { client, told } = desktop(async () => 0);
    renderHook(() =>
      useAppCloseGuard({ current: [] }, { enabled: false, client }),
    );
    await settle();
    expect(told).toEqual([]);
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
  });
});
