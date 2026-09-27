// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const shells = vi.hoisted(() => ({
  bound: new Map<number, number>(),
  listeners: new Set<() => void>(),
}));

vi.mock("@/modules/terminal/lib/useTerminalSession", () => ({
  ptyIdForLeaf: (leafId: number) => shells.bound.get(leafId) ?? null,
  subscribeAnyPtyId: (cb: () => void) => {
    shells.listeners.add(cb);
    return () => shells.listeners.delete(cb);
  },
}));

const saved = vi.hoisted(() => ({ calls: [] as unknown[] }));
vi.mock("./store", () => ({
  saveState: async (_space: string, state: unknown) => {
    saved.calls.push(state);
  },
}));

vi.mock("./useSpaces", () => ({
  useSpaces: { getState: () => ({ initialActiveIndex: {} }) },
}));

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
});
