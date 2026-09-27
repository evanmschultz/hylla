// @vitest-environment jsdom

import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  calls: [] as { cmd: string; args?: unknown }[],
  claimed: [] as [number, number][],
  launches: [] as [number, string][],
  phone: false,
  saved: [] as unknown[],
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: unknown) => {
    h.calls.push({ cmd, args });
    if (cmd === "pty_detach_all") return [5, 9];
    if (cmd === "pty_reap_unclaimed") return 1;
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
  claimRestoredPty: (leaf: number, pty: number) => h.claimed.push([leaf, pty]),
  claimRestoreLaunch: (leaf: number, cmd: string) =>
    h.launches.push([leaf, cmd]),
  disposeSession: () => {},
}));

import { detachForReload } from "@/modules/terminal/lib/reattach";
import { useSpacesBoot } from "./useSpacesBoot";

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
  it("hands each live shell to its leaf and ends the rest before any tab warms", async () => {
    const tabs = await boot();
    const tree = (tabs[0] as TerminalTab).paneTree;
    const leafIds =
      tree.kind === "split" ? tree.children.map((c) => c.id) : [tree.id];

    expect(h.claimed).toEqual([[leafIds[0], 5]]);
    expect(h.calls.map((c) => c.cmd)).toEqual([
      "pty_detach_all",
      "pty_reap_unclaimed",
    ]);
    expect(h.calls[1].args).toEqual({ keep: [5] });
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
    expect(h.claimed).toEqual([[ids[0], 5]]);
    expect(h.launches).toEqual([
      [ids[0], "tmux new -A -s orch"],
      [ids[1], "zellij attach -c work"],
    ]);
  });

  it("the phone ends no desktop shell", async () => {
    h.phone = true;
    await boot();
    expect(h.calls.map((c) => c.cmd)).not.toContain("pty_reap_unclaimed");
  });
});
