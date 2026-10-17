// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useSpacePersistence } from "./useSpacePersistence";

// The phone build, from before any module loads: the spaces store picks its
// phone file as it imports. Every Hylla module here is the real one; only the
// store plugin answers, through Tauri's own IPC mock, at the true boundary.
await vi.hoisted(async () => {
  vi.stubEnv("MODE", "mobile");
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

/** Each store command the phone sent, in order. */
let sent: { cmd: string; key?: string; value?: unknown }[] = [];

beforeEach(() => {
  sent = [];
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as { key?: string; value?: unknown };
      sent.push({ cmd, key: a.key, value: a.value });
      if (cmd === "plugin:store|load") return 1;
      if (cmd === "plugin:store|entries") return [];
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  clearMocks();
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: "visible",
  });
});

const file = (id: number, path: string): Tab =>
  ({
    id,
    kind: "editor",
    spaceId: "s1",
    title: path,
    path,
    dirty: false,
    preview: false,
  }) as Tab;

describe("the phone keeps the file last shown (S9)", () => {
  // iOS suspends the app as it goes to the background, timers and all, and a
  // kill from the app switcher then ends it. The store's own save waits on a
  // timer, so the file last shown never reached disk: the relaunch showed
  // the one before it.
  it("writes the saved tabs to disk as the app goes to the background", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const tabs = [file(1, "/a/3-pages.pdf"), file(2, "/a/4-notes.md")];
    renderHook(() =>
      useSpacePersistence({
        tabs,
        activeId: 2,
        activeSpaceId: "s1",
        enabled: true,
      }),
    );
    act(() => {
      Object.defineProperty(document, "visibilityState", {
        configurable: true,
        value: "hidden",
      });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    // No timer the app set runs: a suspended app runs none. Only the wait
    // below runs on real time; the pending ones stay faked and never fire.
    vi.useRealTimers();
    await waitFor(() => {
      const isLatest = (s: (typeof sent)[number]) =>
        s.cmd === "plugin:store|set" &&
        s.key === "state:s1" &&
        (s.value as { activeTabIndex?: number }).activeTabIndex === 1;
      const set = sent.length - 1 - [...sent].reverse().findIndex(isLatest);
      expect(sent.some(isLatest)).toBe(true);
      expect(set).toBeGreaterThanOrEqual(0);
      const saved = sent.findIndex(
        (s, i) => i > set && s.cmd === "plugin:store|save",
      );
      expect(saved).toBeGreaterThan(set);
    });
  });
});
