// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { getSlotForLeaf } from "@/modules/terminal/lib/rendererPool";
import {
  disposeSession,
  terminalDebugStats,
  useTerminalSession,
} from "@/modules/terminal/lib/useTerminalSession";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SerializedTab } from "./serialize";
import type { SpaceMeta } from "./store";
import { useSpacePersistence } from "./useSpacePersistence";
import { useSpaces } from "./useSpaces";
import { hydrateSpaces } from "./useSpacesBoot";

// Every Hylla module here is the real one: the spaces store and its saved
// file, the terminal session and its renderer. Only the desktop answers,
// through Tauri's own IPC mock, at the true boundary. Installed before any
// module loads: the terminal module listens as it imports. Until a test's own
// desktop answers, a command is refused, so a module that starts asking as it
// loads fails loud.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd) => {
      throw `the test's desktop has no ${cmd}`;
    },
    { shouldMockEvents: true },
  );
});

/** Every write to the saved spaces file, as the desktop received it. */
let calls: unknown[] = [];
/** The saved file: each space's state as last written. */
const file = new Map<string, unknown>();
/** The pty id the desktop gives the next shell it opens. */
const PTY = 57;
const STATE = "state:";
const hosts: HTMLElement[] = [];

/** jsdom has no media queries; xterm asks for one. */
function noMediaQueries(query: string): MediaQueryList {
  return {
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  } as unknown as MediaQueryList;
}

const last = () => calls[calls.length - 1];

beforeEach(() => {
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
  vi.stubGlobal("matchMedia", noMediaQueries);
  calls = [];
  file.clear();
  useSpaces.getState().hydrate([], null, {});
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      if (cmd === "hylla_app_store_set") {
        const { store, key, value } = args as {
          store: string;
          key: string;
          value: unknown;
        };
        if (store === "spaces" && key.startsWith(STATE)) {
          calls.push(value);
          file.set(key.slice(STATE.length), value);
        }
        return null;
      }
      if (cmd === "pty_open") return PTY;
      // Each answers nothing on the desktop either.
      if (cmd === "pty_resize" || cmd === "pty_close") return null;
      throw `the test's desktop has no ${cmd}`;
    },
    { shouldMockEvents: true },
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  for (const s of terminalDebugStats().sessions) disposeSession(s.leafId);
  clearMocks();
  for (const host of hosts.splice(0)) host.remove();
});

let nextLeaf = 7000;

/** A terminal leaf with no shell bound yet: its session is not started. */
function idleLeaf(): number {
  return nextLeaf++;
}

/** Starts the leaf's real session; the desktop opens its shell as `PTY`. */
async function bindShell(leafId: number): Promise<void> {
  const el = document.createElement("div");
  document.body.append(el);
  hosts.push(el);
  renderHook(() =>
    useTerminalSession({ leafId, container: { current: el }, visible: true }),
  );
  await waitFor(() => expect(getSlotForLeaf(leafId)).not.toBeNull());
  await waitFor(() =>
    expect(
      terminalDebugStats().sessions.find((s) => s.leafId === leafId)?.pty,
    ).toBe(true),
  );
}

describe("useSpacePersistence", () => {
  /** Without this save a reload finds no binding and ends the shell. */
  it("a leaf binding a shell saves the workspace with that shell's id", async () => {
    const leafId = idleLeaf();
    const tab = {
      id: 1,
      kind: "terminal",
      spaceId: "s1",
      title: "shell",
      paneTree: { kind: "leaf", id: leafId, cwd: "/a" },
      activeLeafId: leafId,
    } as Tab;
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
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
    expect(last()).toBeDefined();
    expect(JSON.stringify(last())).not.toContain('"pty"');

    // The shell is bound by the session itself, which waits on real time.
    vi.useRealTimers();
    await bindShell(leafId);
    // The binding is seen, and saved after the save's own wait.
    await waitFor(
      () => expect(JSON.stringify(last())).toContain(`"pty":${PTY}`),
      { timeout: 5_000 },
    );
  });

  /**
   * A phone saved by a build that opened one terminal as many tabs: seven
   * copies of terminal 1 in one space, one more in a second space, and a
   * space holding only copies. It opens with one tab for the terminal, and
   * the file is rewritten to say the same, in every space.
   */
  it("an upgraded phone's saved copies of one terminal are rewritten as one", () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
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
    // What the boot read from the file: each space's last open tab.
    useSpaces
      .getState()
      .hydrate(spaces, "work", { work: 6, play: 0, "only-copies": 1 });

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
    expect(Object.fromEntries(file)).toEqual({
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
    expect(JSON.stringify([...file.values()])).not.toContain("desktop 1");
  });

  /**
   * DL-660 item 3: the phone reopens to what it showed last. iOS ends an app
   * in the background with no word to the page, so a view saved only after a
   * wait is lost to a kill inside it, and the phone reopens on the board.
   */
  it("the phone writes the view it moves to into its file at once", async () => {
    vi.resetModules();
    vi.stubEnv("MODE", "mobile");
    const phoneFile = new Map<string, unknown>();
    /** In order: each key set, and `save` for each write to the file. */
    const writes: string[] = [];
    const files = new Map<number, string>();
    mockIPC(
      (cmd, raw) => {
        const args = (raw ?? {}) as Record<string, unknown>;
        switch (cmd) {
          case "plugin:store|load": {
            const rid = files.size + 1;
            files.set(rid, args.path as string);
            return rid;
          }
          case "plugin:store|get_store":
            return null;
          case "plugin:store|entries":
            return [];
          case "plugin:store|set":
            if (files.get(args.rid as number) === "hylla-spaces.json") {
              writes.push(args.key as string);
              phoneFile.set(args.key as string, args.value);
            }
            return null;
          case "plugin:store|save":
            if (files.get(args.rid as number) === "hylla-spaces.json") {
              writes.push("save");
            }
            return null;
          case "plugin:store|clear":
            return null;
          default:
            throw `the test's phone has no ${cmd}`;
        }
      },
      { shouldMockEvents: true },
    );
    try {
      const fresh = await import("./useSpacePersistence");
      const board = {
        id: 1,
        kind: "kanban",
        spaceId: "s1",
        title: "Board",
      } as Tab;
      const leafId = idleLeaf();
      const terminal = {
        id: 2,
        kind: "terminal",
        spaceId: "s1",
        title: "desktop 4",
        paneTree: { kind: "leaf", id: leafId },
        activeLeafId: leafId,
        remote: { connection: {} as never, sessionId: 4, shellPid: 404 },
      } as Tab;
      const tabs = [board, terminal];
      const { rerender } = renderHook(
        ({ activeId }: { activeId: number }) =>
          fresh.useSpacePersistence({
            tabs,
            activeId,
            activeSpaceId: "s1",
            enabled: true,
          }),
        { initialProps: { activeId: 1 } },
      );
      await waitFor(
        () =>
          expect(phoneFile.get("state:s1")).toMatchObject({
            activeTabIndex: 0,
          }),
        { timeout: 5_000 },
      );
      writes.length = 0;

      // The reader opens the terminal; the page is ended a moment later.
      rerender({ activeId: 2 });
      await waitFor(
        () => {
          expect(phoneFile.get("state:s1")).toMatchObject({
            activeTabIndex: 1,
          });
          expect(writes).toEqual(["state:s1", "save"]);
        },
        { timeout: 1_000 },
      );
    } finally {
      vi.unstubAllEnvs();
      vi.resetModules();
    }
  });
});
