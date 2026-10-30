// @vitest-environment jsdom

import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SerializedTab } from "./serialize";
import type { SpaceMeta } from "./store";
import { hydrateSpaces } from "./useSpacesBoot";

// Every Hylla module here is the real one: the boot, the spaces store and its
// saved file, the preferences, the terminal sessions the boot hands shells
// to. Only the native side answers, through Tauri's own IPC mock, at the true
// boundary: the desktop's commands, and on a phone the store plugin's file.
// Installed before any module loads: the terminal module listens as it
// imports. Until a test's own desktop answers, a command is refused, so a
// module that starts asking as it loads fails loud.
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

function space(id: string): SpaceMeta {
  return {
    id,
    name: id,
    root: null,
    env: { kind: "local" },
    createdAt: 0,
    updatedAt: 0,
  };
}

/** The desktop shells a space's tabs mirror, in order. */
function mirrored(tabs: Tab[], spaceId: string): number[] {
  return tabs
    .filter((t) => t.spaceId === spaceId)
    .map((t) => (t as TerminalTab).remote?.sessionId ?? -1);
}

describe("restoring a desktop shell saved in two spaces", () => {
  const desktop = (sessionId: number, shellPid?: number): SerializedTab => ({
    kind: "desktop-session",
    sessionId,
    ...(shellPid !== undefined && { shellPid }),
  });
  const reattach = (sessionId: number, shellPid?: number) => ({
    sessionId,
    shellPid,
    connection: {} as never,
  });
  const restore = (
    saved: Record<string, SerializedTab[]>,
    activeId: string | null,
  ) => {
    let next = 1;
    return hydrateSpaces(
      Object.keys(saved).map(space),
      new Map(Object.entries(saved).map(([id, tabs]) => [id, { tabs }])),
      activeId,
      () => next++,
      reattach,
    );
  };

  /**
   * One shell is one terminal on the phone. Restored once per space that
   * saved it, the list showed it twice and each copy typed into the same
   * shell.
   */
  it("brings it back once, in the first space that holds it", () => {
    const tabs = restore(
      { a: [desktop(6, 4242), desktop(7)], b: [desktop(6, 4242), desktop(8)] },
      null,
    );

    expect([mirrored(tabs, "a"), mirrored(tabs, "b")]).toEqual([[6, 7], [8]]);
  });

  // The copy the reader left on screen is the one in the space being opened.
  it("keeps the copy in the space being opened", () => {
    const tabs = restore(
      { a: [desktop(6, 4242), desktop(7)], b: [desktop(6, 4242), desktop(8)] },
      "b",
    );

    expect([mirrored(tabs, "a"), mirrored(tabs, "b")]).toEqual([[7], [6, 8]]);
    // Still listed space by space, in the spaces' own order.
    expect(tabs.map((t) => t.spaceId)).toEqual(["a", "b", "b"]);
  });

  // The desktop numbers its terminals afresh each launch: one number with two
  // known processes is two shells, and both come back.
  it("keeps two shells that only share a number", () => {
    const tabs = restore({ a: [desktop(6, 4242)], b: [desktop(6, 5151)] }, "a");

    expect([mirrored(tabs, "a"), mirrored(tabs, "b")]).toEqual([[6], [6]]);
  });
});

/** What the saved spaces file holds for the one space, "default". */
let saved: SerializedTab[] = [];
/** Every native call the page made, in order. */
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
/**
 * What was typed into the shells, in order. The shell's id rides in a header
 * the IPC mock does not hand on, so each write is told apart by when it came.
 */
let typed: string[] = [];
let nextPty = 100;
const decoder = new TextDecoder();
const hosts: HTMLElement[] = [];

const SPACES_FILE = "hylla-spaces.json";

/** The saved spaces store's keys, as either side keeps them. */
function savedEntries(): [string, unknown][] {
  return [
    ["spaces", [space("default")]],
    ["activeId", "default"],
    ["state:default", { tabs: saved, activeTabIndex: 0 }],
  ];
}

/**
 * What the desktop says of its shells as the page loads, or the failure it
 * answers with instead.
 */
let detached:
  | { live: number[]; closed: number[]; ended: "restart" | "stopped" }
  | Error;

/**
 * The native side: shells 5 and 9 are alive after the reload, unless
 * `detached` says otherwise; the spaces file holds `saved`; every other store
 * is empty.
 */
function answerNative(): void {
  const files = new Map<number, string>();
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      calls.push({ cmd, args });
      switch (cmd) {
        case "pty_detach_all":
          if (detached instanceof Error) throw detached.message;
          return detached;
        case "pty_reattach":
          return {
            cols: 80,
            rows: 24,
            replayed: "none",
            replayBytes: 0,
            exited: null,
            lost: null,
          };
        case "pty_open":
          return nextPty++;
        case "pty_write":
          typed.push(decoder.decode(raw as Uint8Array));
          return null;
        // The terminal service's names: 9 is in /w, at its prompt.
        case "pty_sessions":
          return [9].map((id) => ({
            id,
            shellPid: 900 + id,
            name: null,
            command: "zsh",
            folder: "/w",
            startedMs: null,
            outputMs: null,
            ended: null,
            service: "test",
          }));
        // Each answers nothing on the desktop either.
        case "pty_resize":
        case "pty_close":
        case "hylla_app_store_set":
          return null;
        case "hylla_app_store_entries":
          return args.store === "spaces" ? savedEntries() : [];
        case "plugin:store|load": {
          const rid = files.size + 1;
          files.set(rid, args.path as string);
          return rid;
        }
        case "plugin:store|entries":
          return files.get(args.rid as number) === SPACES_FILE
            ? savedEntries()
            : [];
        default:
          throw `the test's desktop has no ${cmd}`;
      }
    },
    { shouldMockEvents: true },
  );
}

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

/**
 * Loads the boot and the session module fresh, as a reload does, for the
 * build named: the spaces store picks the desktop or the phone file as its
 * module loads.
 */
async function load(build: "desktop" | "mobile") {
  vi.resetModules();
  if (build === "mobile") vi.stubEnv("MODE", "mobile");
  const boot = await import("./useSpacesBoot");
  const reattach = await import("@/modules/terminal/lib/reattach");
  const session = await import("@/modules/terminal/lib/useTerminalSession");
  const pool = await import("@/modules/terminal/lib/rendererPool");
  return { boot, reattach, session, pool };
}

type Loaded = Awaited<ReturnType<typeof load>>;
let loaded: Loaded | null = null;

async function boot(build: "desktop" | "mobile" = "desktop"): Promise<Tab[]> {
  loaded = await load(build);
  // As the page's entry does: a failed read is the boot's to say.
  await loaded.reattach.detachForReload().catch(() => {});
  let replaced: Tab[] = [];
  const booted = vi.fn();
  let next = 100;
  const { useSpacesBoot } = loaded.boot;
  renderHook(() =>
    useSpacesBoot({
      ready: true,
      launchCwd: null,
      home: null,
      allocId: () => next++,
      replaceTabs: (tabs) => {
        replaced = tabs;
      },
      markBooted: booted,
      setActiveSpaceForNewTabs: () => {},
      adoptWorkspaceEnv: async () => null,
      // The phone mirrors desktop terminals, as `App` hands it to the boot.
      ...(build === "mobile" && {
        reattachDesktopSession: (sessionId: number, shellPid?: number) => ({
          connection: {} as RemoteTarget["connection"],
          sessionId,
          shellPid,
        }),
      }),
    }),
  );
  await waitFor(() => expect(booted).toHaveBeenCalled());
  return replaced;
}

/**
 * Starts `leafId`'s terminal, as its pane does when shown, and returns the
 * shell it took: one handed back (`reattached`) or a new one (`opened`).
 */
async function start(
  leafId: number,
): Promise<{ reattached: number | null; opened: number | null }> {
  if (loaded === null) throw new Error("boot first");
  const { session, pool } = loaded;
  const before = calls.length;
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
  await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
  await waitFor(() =>
    expect(
      session.terminalDebugStats().sessions.find((s) => s.leafId === leafId)
        ?.pty,
    ).toBe(true),
  );
  const mine = calls.slice(before);
  const reattached = mine.find((c) => c.cmd === "pty_reattach");
  const openedAt = calls.findIndex(
    (c, i) => i >= before && c.cmd === "pty_open",
  );
  return {
    reattached: (reattached?.args.id as number | undefined) ?? null,
    // The ids are handed out in order, so a new shell's is known by count.
    opened:
      openedAt < 0
        ? null
        : 100 +
          calls.slice(0, openedAt).filter((c) => c.cmd === "pty_open").length,
  };
}

/** Shows `leafId`'s pane, as its tab coming on screen does. */
async function show(leafId: number): Promise<void> {
  if (loaded === null) throw new Error("boot first");
  const { session, pool } = loaded;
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
  await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
}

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
  typed = [];
  nextPty = 100;
  // A person closed shell 3.
  detached = { live: [5, 9], closed: [3], ended: "stopped" };
  saved = [
    {
      kind: "terminal",
      tree: {
        kind: "split",
        dir: "row",
        children: [
          { kind: "leaf", pty: 5 },
          { kind: "leaf", pty: 3 },
        ],
      },
    },
  ];
  answerNative();
});

afterEach(() => {
  cleanup();
  if (loaded !== null)
    for (const s of loaded.session.terminalDebugStats().sessions)
      loaded.session.disposeSession(s.leafId);
  loaded = null;
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  clearMocks();
  for (const host of hosts.splice(0)) host.remove();
});

/** The leaf ids of a restored terminal tab's panes, in order. */
function leavesOf(tab: Tab): number[] {
  const tree = (tab as TerminalTab).paneTree;
  return tree.kind === "split" ? tree.children.map((c) => c.id) : [tree.id];
}

describe("booting after a reload", { timeout: 30_000 }, () => {
  it("hands each live shell to its leaf and gives the rest tabs of their own, ending none", async () => {
    const tabs = await boot();
    // Shell 3 was closed: its pane is gone, never a new shell (DL-660 item 2).
    const [kept, ...closed] = leavesOf(tabs[0] as Tab);
    expect(closed).toEqual([]);

    // 9 has no saved leaf: a shell opened just before a crash, say.
    expect(tabs).toHaveLength(2);
    const recovered = tabs[1] as TerminalTab;
    expect(recovered.paneTree).toEqual({
      kind: "leaf",
      id: recovered.activeLeafId,
      pty: 9,
    });
    // Named as the terminal service names it, the name the phone shows and
    // the one its tab keeps, never a placeholder that renames itself.
    expect(recovered.title).toBe("w · zsh 9");
    // Asked once which shells live; none is ended.
    expect(calls.filter((c) => c.cmd === "pty_detach_all")).toHaveLength(1);

    // Each leaf, shown, takes the shell it was handed.
    expect(await start(kept as number)).toEqual({
      reattached: 5,
      opened: null,
    });
    expect(await start(recovered.activeLeafId)).toEqual({
      reattached: 9,
      opened: null,
    });
    expect(calls.map((c) => c.cmd)).not.toContain("pty_close");
    expect(calls.map((c) => c.cmd)).not.toContain("pty_open");
  });

  it("types each leaf's saved launch command into its new shell, never into one it took back", async () => {
    saved = [
      {
        kind: "terminal",
        tree: {
          kind: "split",
          dir: "row",
          children: [
            { kind: "leaf", pty: 5, launch: "tmux new -A -s orch" },
            { kind: "leaf", pty: 3, launch: "vim notes" },
            { kind: "leaf", launch: "zellij attach -c work" },
            { kind: "leaf" },
          ],
        },
      },
    ];
    const tabs = await boot();
    // Its shell (3) was closed: its pane, and its command, are gone.
    const [live, unstarted, plain, ...closed] = leavesOf(tabs[0] as Tab);
    expect(closed).toEqual([]);

    // Its shell (5) came back live: the command is dropped unrun.
    expect(await start(live as number)).toEqual({
      reattached: 5,
      opened: null,
    });
    expect(typed).toEqual([]);
    // Saved before its shell started: the new one is handed the command.
    expect((await start(unstarted as number)).opened).not.toBeNull();
    await waitFor(() => expect(typed).toEqual(["zellij attach -c work\r"]));
    // A leaf with no command gets none.
    expect((await start(plain as number)).opened).not.toBeNull();
    await new Promise((r) => setTimeout(r, 50));
    expect(typed).toEqual(["zellij attach -c work\r"]);
  });

  // DL-661 item 2: nobody closed shell 3; it went with the computer's restart.
  it("keeps a pane whose shell ended with nobody closing it, says why, and starts a shell only when asked", async () => {
    detached = { live: [5, 9], closed: [], ended: "restart" };
    const tabs = await boot();
    const [kept, ended] = leavesOf(tabs[0] as Tab);
    expect(ended).toBeDefined();
    expect(await start(kept as number)).toEqual({
      reattached: 5,
      opened: null,
    });

    const before = calls.length;
    await show(ended as number);
    expect(loaded?.session.endedNotice(ended as number)).toEqual({
      kind: "ended",
      why: "restart",
    });
    await new Promise((r) => setTimeout(r, 50));
    expect(
      calls
        .slice(before)
        .map((c) => c.cmd)
        .filter((c) => ["pty_open", "pty_reattach", "pty_close"].includes(c)),
    ).toEqual([]);

    // The person asks for one. It names the saved terminal it takes the
    // place of, so every phone showing that tab follows it there.
    await loaded?.session.respawnSession(ended as number);
    const opened = calls.slice(before).filter((c) => c.cmd === "pty_open");
    expect(opened.map((c) => c.args.replaces)).toEqual([3]);
    expect(loaded?.session.endedNotice(ended as number)).toBeNull();
  });

  // DL-661 item 3: what cannot be read changes nothing, and starts nothing.
  it("keeps every saved tab as it was when the desktop cannot say which shells live", async () => {
    detached = new Error("terminal sessions on /x: connection refused");
    // As the app saves it: the pane last used is marked.
    saved = [
      {
        kind: "terminal",
        tree: {
          kind: "split",
          dir: "row",
          children: [
            { kind: "leaf", active: true, pty: 5 },
            { kind: "leaf", pty: 3 },
          ],
        },
      },
    ];
    const tabs = await boot();
    const { serializeTabs } = await import("./serialize");
    expect(JSON.stringify(serializeTabs(tabs, () => null))).toBe(
      JSON.stringify(saved),
    );
    expect(loaded?.reattach.bootShells()).toEqual({
      kind: "failed",
      error: "terminal sessions on /x: connection refused",
    });
    for (const leaf of leavesOf(tabs[0] as Tab)) await show(leaf);
    await new Promise((r) => setTimeout(r, 50));
    expect(
      calls
        .map((c) => c.cmd)
        .filter((c) => ["pty_open", "pty_reattach", "pty_close"].includes(c)),
    ).toEqual([]);
    expect(
      leavesOf(tabs[0] as Tab).map((l) => loaded?.session.endedNotice(l)),
    ).toEqual([
      {
        kind: "unread",
        error: "terminal sessions on /x: connection refused",
      },
      {
        kind: "unread",
        error: "terminal sessions on /x: connection refused",
      },
    ]);
  });

  // DL-645 item 1: the phone never owns a terminal. What an earlier build
  // saved as the phone's own shell comes back as the mirror of that shell,
  // which the desktop holds as its own; nothing is ended, bound or started.
  it("the phone ends no desktop shell and brings the one it saved back as its mirror", async () => {
    const tabs = await boot("mobile");
    // 9 is no tab here: the phone's launch mirror decides what it shows.
    expect(
      tabs.map((t) =>
        t.kind === "terminal"
          ? { mirrors: t.remote?.sessionId, panes: leavesOf(t).length }
          : t.kind,
      ),
    ).toEqual([{ mirrors: 5, panes: 1 }]);
    expect(
      calls
        .map((c) => c.cmd)
        .filter((c) => ["pty_close", "pty_reattach", "pty_open"].includes(c)),
    ).toEqual([]);
  });

  // A phone with no terminal saved starts none on the computer at launch:
  // it opens on the board, and a terminal starts only when the person asks.
  it("the phone with no terminal saved starts none on the computer", async () => {
    saved = [];
    const tabs = await boot("mobile");
    expect(tabs.map((t) => t.kind)).toEqual(["kanban"]);
    expect(calls.map((c) => c.cmd)).not.toContain("pty_open");
  });
});
