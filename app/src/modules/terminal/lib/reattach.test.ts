import { hydrateTabs, serializeTabs } from "@/modules/spaces/lib/serialize";
import type { TerminalTab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import { findLeafLaunch, isLeaf, type PaneNode, setLeafLaunch } from "./panes";
import { claimLiveShells, restoredLaunches } from "./reattach";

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

  it("claims only live shells, once each; a closed shell's pane goes with it", () => {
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
    const { tabs: out, claims } = claimLiveShells(tabs, new Set([5]));
    expect([...claims]).toEqual([[3, 5]]);
    // 6 is closed, so its pane is gone, never a new shell (DL-660 item 2);
    // 8 lost only a duplicate claim on a shell that lives on.
    expect(out.flatMap((t) => leaves((t as TerminalTab).paneTree))).toEqual([
      { id: 3, pty: 5 },
      { id: 8, pty: undefined },
    ]);
    expect((out[0] as TerminalTab).activeLeafId).toBe(3);
  });

  it("a tab whose every shell was closed does not come back", () => {
    const { tabs, claims } = claimLiveShells(
      [
        tab(1, { kind: "leaf", id: 3, pty: 1 }),
        tab(2, { kind: "leaf", id: 4 }),
      ],
      new Set(),
    );
    expect(claims.size).toBe(0);
    // A pane saved before its shell started had none to close: it starts one.
    expect(tabs.map((t) => t.id)).toEqual([2]);
  });
});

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
