import {
  hydrateTabs,
  type SerializedTab,
  serializeTabs,
} from "@/modules/spaces/lib/serialize";
import type { TerminalTab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import { findLeafLaunch, isLeaf, type PaneNode, setLeafLaunch } from "./panes";
import {
  type BootShells,
  claimLiveShells,
  restoredLaunches,
  settleUnreadShells,
} from "./reattach";

function tab(id: number, tree: PaneNode): TerminalTab {
  return {
    id,
    kind: "terminal",
    spaceId: "default",
    title: "shell",
    paneTree: tree,
    activeLeafId: 0,
  };
}

function leaves(node: PaneNode): { id: number; pty?: number }[] {
  if (isLeaf(node)) return [{ id: node.id, pty: node.pty }];
  return node.children.flatMap(leaves);
}

describe("a reload's shells", () => {
  it("survive a save and restore: each leaf names the shell it held", () => {
    const saved = serializeTabs(
      [
        tab(1, {
          kind: "split",
          id: 2,
          dir: "row",
          children: [
            { kind: "leaf", id: 3 },
            { kind: "leaf", id: 4 },
          ],
        }),
      ],
      (leafId) => (leafId === 3 ? 17 : leafId === 4 ? 18 : null),
    );
    let next = 100;
    const [restored] = hydrateTabs(saved, "default", () => next++);
    expect(
      leaves((restored as TerminalTab).paneTree).map((l) => l.pty),
    ).toEqual([17, 18]);
  });

  it("a leaf not yet shown keeps the shell it was restored with", () => {
    const saved = serializeTabs(
      [tab(1, { kind: "leaf", id: 3, pty: 9 })],
      () => null,
    );
    expect(saved).toEqual([
      { kind: "terminal", tree: { kind: "leaf", pty: 9 } },
    ]);
  });

  it("claims only live shells, once each; a shell a person closed takes its pane with it", () => {
    const tabs = [
      tab(1, {
        kind: "split",
        id: 2,
        dir: "row",
        children: [
          { kind: "leaf", id: 3, pty: 5 },
          { kind: "leaf", id: 4, pty: 6 },
        ],
      }),
      tab(7, { kind: "leaf", id: 8, pty: 5 }),
    ];
    const {
      tabs: out,
      claims,
      ended,
    } = claimLiveShells(tabs, read({ live: [5], closed: [6] }));
    expect([...claims]).toEqual([[3, 5]]);
    // 6 was closed, so its pane is gone, never a new shell (DL-660 item 2);
    // 8 lost only a duplicate claim on a shell that lives on.
    expect(out.flatMap((t) => leaves((t as TerminalTab).paneTree))).toEqual([
      { id: 3, pty: 5 },
      { id: 8, pty: undefined },
    ]);
    expect((out[0] as TerminalTab).activeLeafId).toBe(3);
    expect(ended.size).toBe(0);
  });

  it("a tab whose every shell a person closed does not come back", () => {
    const { tabs, claims } = claimLiveShells(
      [
        tab(1, { kind: "leaf", id: 3, pty: 1 }),
        tab(2, { kind: "leaf", id: 4 }),
      ],
      read({ closed: [1] }),
    );
    expect(claims.size).toBe(0);
    // A pane saved before its shell started had none to close: it starts one.
    expect(tabs.map((t) => t.id)).toEqual([2]);
  });

  // DL-661 item 2: nobody closed it, so it stays, says why, and starts nothing.
  it("a tab whose shell ended with no person closing it stays, saying why", () => {
    const saved = [
      tab(1, {
        kind: "split",
        id: 2,
        dir: "row",
        children: [
          { kind: "leaf", id: 3, pty: 5 },
          { kind: "leaf", id: 4, pty: 6 },
        ],
      }),
      tab(7, { kind: "leaf", id: 8, pty: 9 }),
    ];
    for (const why of ["restart", "stopped"] as const) {
      const { tabs, claims, ended } = claimLiveShells(
        saved,
        read({ live: [5], closed: [], ended: why }),
      );
      expect(tabs.map((t) => t.id)).toEqual([1, 7]);
      expect([...claims]).toEqual([[3, 5]]);
      // Each keeps the shell it named, so a relaunch before the person acts
      // still says it ended rather than starting one.
      expect(tabs.flatMap((t) => leaves((t as TerminalTab).paneTree))).toEqual([
        { id: 3, pty: 5 },
        { id: 4, pty: 6 },
        { id: 8, pty: 9 },
      ]);
      expect([...ended]).toEqual([
        [4, { kind: "ended", why }],
        [8, { kind: "ended", why }],
      ]);
    }
  });

  // DL-661 item 3: what cannot be read changes nothing.
  it("a failed read changes no saved tab and claims no shell", () => {
    const stored: SerializedTab[] = [
      {
        kind: "terminal",
        tree: {
          kind: "split",
          dir: "row",
          children: [
            { kind: "leaf", cwd: "/w", active: true, pty: 5 },
            { kind: "leaf", pty: 6, launch: "tmux new -A -s orch" },
          ],
        },
        customTitle: "work",
      },
      // As the app saves them: each tab marks the pane last used.
      { kind: "terminal", tree: { kind: "leaf", active: true, pty: 1 } },
      { kind: "terminal", tree: { kind: "leaf", active: true } },
    ];
    let next = 100;
    const restored = hydrateTabs(
      JSON.parse(JSON.stringify(stored)),
      "default",
      () => next++,
    );
    const { tabs, claims, ended } = claimLiveShells(restored, {
      kind: "failed",
      error: "terminal sessions on /x: connection refused",
    });
    expect(claims.size).toBe(0);
    // What the next save writes is byte for byte what was saved.
    expect(JSON.stringify(serializeTabs(tabs, () => null))).toBe(
      JSON.stringify(stored),
    );
    // Every pane that named a shell says it could not be read; none starts.
    expect([...ended.values()]).toEqual([
      { kind: "unread", error: "terminal sessions on /x: connection refused" },
      { kind: "unread", error: "terminal sessions on /x: connection refused" },
      { kind: "unread", error: "terminal sessions on /x: connection refused" },
    ]);
  });
});

// DL-661 item 3, then "Try again": the panes whose shells could not be read
// are read again, and only they change. An old shell may still be running, so
// a live one is taken back rather than replaced by a new shell.
describe("reading the shells again for panes the first read could not", () => {
  const tabs = [
    tab(1, {
      kind: "split",
      id: 2,
      dir: "row",
      children: [
        { kind: "leaf", id: 3, pty: 5 },
        { kind: "leaf", id: 4, pty: 6 },
      ],
    }),
    tab(7, { kind: "leaf", id: 8, pty: 9 }),
    // Opened after the failed read: it holds shell 20 and was never unread.
    tab(10, { kind: "leaf", id: 11 }),
  ];
  const unread = new Set([3, 4, 8]);
  const held = (leafId: number) => (leafId === 11 ? 20 : null);

  it("takes back a live shell, closes a closed one, says why another ended, and gives an untabbed live shell a tab", () => {
    const plan = settleUnreadShells(
      tabs,
      read({ live: [5, 20, 30], closed: [6], ended: "restart" }),
      (leafId) => unread.has(leafId),
      held,
    );
    expect(plan).toEqual({
      claims: new Map([[3, 5]]),
      closed: [4],
      ended: new Map([[8, { kind: "ended", why: "restart" }]]),
      untabbed: [30],
    });
  });

  it("a read that fails again changes nothing but the words", () => {
    const plan = settleUnreadShells(
      tabs,
      { kind: "failed", error: "terminal sessions on /x: refused" },
      (leafId) => unread.has(leafId),
      held,
    );
    const still = { kind: "unread", error: "terminal sessions on /x: refused" };
    expect(plan).toEqual({
      claims: new Map(),
      closed: [],
      ended: new Map([
        [3, still],
        [4, still],
        [8, still],
      ]),
      untabbed: [],
    });
  });
});

function read({
  live = [],
  closed = [],
  ended = "stopped",
}: {
  live?: number[];
  closed?: number[];
  ended?: "restart" | "stopped";
}): BootShells {
  return { kind: "read", live: new Set(live), closed: new Set(closed), ended };
}

describe("a declared launch command", () => {
  const split = (): PaneNode => ({
    kind: "split",
    id: 2,
    dir: "row",
    children: [
      { kind: "leaf", id: 3 },
      { kind: "leaf", id: 4 },
    ],
  });

  it("is set on one terminal, cleared, and left alone elsewhere", () => {
    const set = setLeafLaunch(split(), 4, "tmux new -A -s orch");
    expect(findLeafLaunch(set, 4)).toBe("tmux new -A -s orch");
    expect(findLeafLaunch(set, 3)).toBeUndefined();
    const cleared = setLeafLaunch(set, 4, undefined);
    expect(findLeafLaunch(cleared, 4)).toBeUndefined();
    expect(cleared).toEqual(split());
    // Same value: the tree is returned as is, so nothing re-saves.
    expect(setLeafLaunch(set, 4, "tmux new -A -s orch")).toBe(set);
  });

  it("survives a save and a relaunch on the leaf it was set on", () => {
    const tree = setLeafLaunch(split(), 4, "tmux new -A -s orch");
    const saved = serializeTabs([tab(1, tree)], () => null);
    // What reaches the store is plain JSON.
    const stored = JSON.parse(JSON.stringify(saved));
    let next = 100;
    const [restored] = hydrateTabs(stored, "default", () => next++);
    const out = (restored as TerminalTab).paneTree;
    const ids = out.kind === "split" ? out.children.map((c) => c.id) : [];

    expect([...restoredLaunches([restored])]).toEqual([
      [ids[1], "tmux new -A -s orch"],
    ]);
  });

  it("is never read from a tab mirroring a desktop session", () => {
    const mirrored: TerminalTab = {
      ...tab(1, { kind: "leaf", id: 3, launch: "tmux attach" }),
      remote: { sessionId: 1 } as unknown as TerminalTab["remote"],
    };
    expect(restoredLaunches([mirrored]).size).toBe(0);
  });
});
