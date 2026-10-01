// @vitest-environment jsdom

import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  calls: [] as { cmd: string; args?: unknown }[],
  claimed: [] as [number, number][],
  gone: [] as number[],
  launches: [] as [number, string][],
  phone: false,
  saved: [] as unknown[],
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: unknown) => {
    h.calls.push({ cmd, args });
    if (cmd === "pty_detach_all") return [5, 9];
    return null;
  }),
}));
vi.mock("./store", () => ({
  loadAll: async () => ({
    spaces: [
      {
        id: "default",
        name: "Default",
        root: null,
        env: { kind: "local" },
        createdAt: 0,
        updatedAt: 0,
      },
    ],
    activeId: "default",
    states: new Map([["default", { tabs: h.saved, activeTabIndex: 0 }]]),
  }),
  saveActiveId: async () => {},
  saveSpacesList: async () => {},
}));
vi.mock("@/modules/ai/lib/native", () => ({
  native: { workspaceAuthorize: async () => {} },
}));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: { getState: () => ({ init: async () => {} }) },
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => h.phone,
}));
vi.mock("@/modules/terminal/lib/useTerminalSession", () => ({
  claimGoneShell: (leaf: number) => h.gone.push(leaf),
  claimRestoredPty: (leaf: number, pty: number) => h.claimed.push([leaf, pty]),
  claimRestoreLaunch: (leaf: number, cmd: string) =>
    h.launches.push([leaf, cmd]),
  disposeSession: () => {},
}));

import { detachForReload } from "@/modules/terminal/lib/reattach";
import type { SerializedTab } from "./serialize";
import type { SpaceMeta } from "./store";
import { hydrateSpaces, useSpacesBoot } from "./useSpacesBoot";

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

async function boot(): Promise<Tab[]> {
  await detachForReload();
  let replaced: Tab[] = [];
  const booted = vi.fn();
  let next = 100;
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
    }),
  );
  await waitFor(() => expect(booted).toHaveBeenCalled());
  return replaced;
}

beforeEach(() => {
  h.calls = [];
  h.claimed = [];
  h.gone = [];
  h.launches = [];
  h.phone = false;
  h.saved = [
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
});

describe("booting after a reload", () => {
  it("hands each live shell to its leaf and gives the rest tabs of their own, ending none", async () => {
    const tabs = await boot();
    const tree = (tabs[0] as TerminalTab).paneTree;
    const leafIds =
      tree.kind === "split" ? tree.children.map((c) => c.id) : [tree.id];

    // 9 has no saved leaf: a shell opened just before a crash, say.
    expect(tabs).toHaveLength(2);
    const recovered = tabs[1] as TerminalTab;
    expect(recovered.paneTree).toEqual({
      kind: "leaf",
      id: recovered.activeLeafId,
      pty: 9,
    });
    expect(recovered.title).toBe("Recovered shell");
    expect(h.claimed).toEqual([
      [leafIds[0], 5],
      [recovered.activeLeafId, 9],
    ]);
    // Shell 3 is gone: its leaf starts a new one and says why.
    expect(h.gone).toEqual([leafIds[1]]);
    expect(h.calls.map((c) => c.cmd)).toEqual(["pty_detach_all"]);
  });

  it("hands each leaf its saved launch command, whether or not its shell lived", async () => {
    h.saved = [
      {
        kind: "terminal",
        tree: {
          kind: "split",
          dir: "row",
          children: [
            { kind: "leaf", pty: 5, launch: "tmux new -A -s orch" },
            { kind: "leaf", pty: 3, launch: "zellij attach -c work" },
            { kind: "leaf" },
          ],
        },
      },
    ];
    const tabs = await boot();
    const tree = (tabs[0] as TerminalTab).paneTree;
    const ids = tree.kind === "split" ? tree.children.map((c) => c.id) : [];

    // The session layer drops the first unrun: its shell (5) came back live.
    // Shell 9 has no saved leaf and gets a tab of its own, with no command.
    expect(h.claimed.filter(([leaf]) => ids.includes(leaf))).toEqual([
      [ids[0], 5],
    ]);
    expect(h.launches).toEqual([
      [ids[0], "tmux new -A -s orch"],
      [ids[1], "zellij attach -c work"],
    ]);
  });

  it("the phone ends no desktop shell and claims none", async () => {
    h.phone = true;
    const tabs = await boot();
    expect(h.calls.map((c) => c.cmd)).not.toContain("pty_close");
    expect(tabs).toHaveLength(1);
    expect(h.claimed.map(([, pty]) => pty)).toEqual([5]);
  });
});
