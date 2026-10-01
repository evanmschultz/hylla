// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const shells = vi.hoisted(() => ({
  bound: new Map<number, number>(),
  listeners: new Set<() => void>(),
}));

vi.mock("@/modules/terminal/lib/useTerminalSession", () => ({
  // The boot's own claims on shells; no test here restores one.
  claimGoneShell: () => {},
  claimRestoredPty: () => {},
  claimRestoreLaunch: () => {},
  ptyIdForLeaf: (leafId: number) => shells.bound.get(leafId) ?? null,
  subscribeAnyPtyId: (cb: () => void) => {
    shells.listeners.add(cb);
    return () => shells.listeners.delete(cb);
  },
}));

const saved = vi.hoisted(() => ({
  calls: [] as unknown[],
  /** The saved file: each space's state as last written. */
  file: new Map<string, unknown>(),
  /** What the boot read from that file: each space's last open tab. */
  initialActiveIndex: {} as Record<string, number>,
}));
vi.mock("./store", () => ({
  saveState: async (space: string, state: unknown) => {
    saved.calls.push(state);
    saved.file.set(space, state);
  },
}));

vi.mock("./useSpaces", () => ({
  useSpaces: {
    getState: () => ({ initialActiveIndex: saved.initialActiveIndex }),
  },
}));

import { hydrateSpaces } from "./useSpacesBoot";
import type { SerializedTab } from "./serialize";
import type { SpaceMeta } from "./store";
import { useSpacePersistence } from "./useSpacePersistence";

const last = () => saved.calls[saved.calls.length - 1];

const tab = {
  id: 1,
  kind: "terminal",
  spaceId: "s1",
  title: "shell",
  paneTree: { kind: "leaf", id: 2, cwd: "/a" },
  activeLeafId: 2,
} as Tab;

beforeEach(() => {
  vi.useFakeTimers();
  shells.bound.clear();
  shells.listeners.clear();
  saved.calls = [];
  saved.file.clear();
  saved.initialActiveIndex = {};
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("useSpacePersistence", () => {
  /** Without this save a reload finds no binding and ends the shell. */
  it("a leaf binding a shell saves the workspace with that shell's id", () => {
    renderHook(() =>
      useSpacePersistence({
        tabs: [tab],
        activeId: 1,
        activeSpaceId: "s1",
        enabled: true,
      }),
    );
    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(JSON.stringify(last())).not.toContain('"pty"');

    shells.bound.set(2, 57);
    act(() => {
      for (const cb of shells.listeners) cb();
    });
    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(JSON.stringify(last())).toContain('"pty":57');
  });

  /**
   * A phone saved by a build that opened one terminal as many tabs: seven
   * copies of terminal 1 in one space, one more in a second space, and a
   * space holding only copies. It opens with one tab for the terminal, and
   * the file is rewritten to say the same, in every space.
   */
  it("an upgraded phone's saved copies of one terminal are rewritten as one", () => {
    const copy: SerializedTab = {
      kind: "desktop-session",
      sessionId: 1,
      shellPid: 4242,
      customTitle: "desktop 1",
    };
    const board: SerializedTab = { kind: "feature", feature: "kanban" };
    const space = (id: string): SpaceMeta => ({
      id,
      name: id,
      root: null,
      env: { kind: "local" } as SpaceMeta["env"],
      createdAt: 0,
      updatedAt: 0,
    });
    const spaces = [space("work"), space("play"), space("only-copies")];
    const before = new Map([
      ["work", { tabs: [copy, copy, copy, board, copy, copy, copy, copy] }],
      ["play", { tabs: [copy, board] }],
      ["only-copies", { tabs: [copy, copy] }],
    ]);
    for (const [id, st] of before) saved.file.set(id, st);
    saved.initialActiveIndex = { work: 6, play: 0, "only-copies": 1 };

    let next = 100;
    const tabs = hydrateSpaces(
      spaces,
      before,
      "work",
      () => next++,
      (sessionId, shellPid) => ({
        connection: {} as never,
        sessionId,
        shellPid,
      }),
    );
    // One row per terminal, across every space.
    expect(
      tabs.filter((t) => t.kind === "terminal").map((t) => t.spaceId),
    ).toEqual(["work"]);

    renderHook(() =>
      useSpacePersistence({
        tabs,
        activeId: tabs[0].id,
        activeSpaceId: "work",
        enabled: true,
      }),
    );
    act(() => {
      vi.advanceTimersByTime(3000);
    });

    const one = { kind: "desktop-session", sessionId: 1, shellPid: 4242 };
    expect(Object.fromEntries(saved.file)).toEqual({
      work: {
        tabs: [one, { kind: "feature", feature: "kanban" }],
        activeTabIndex: 0,
      },
      play: {
        tabs: [{ kind: "feature", feature: "kanban" }],
        activeTabIndex: 0,
      },
      // A space left with nothing is saved as nothing: its copies would
      // otherwise sit in the file for good.
      "only-copies": { tabs: [], activeTabIndex: 0 },
    });
    expect(JSON.stringify([...saved.file.values()])).not.toContain("desktop 1");
  });
});
