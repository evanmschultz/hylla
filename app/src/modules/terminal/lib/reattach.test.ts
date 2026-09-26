import { hydrateTabs, serializeTabs } from "@/modules/spaces/lib/serialize";
import type { TerminalTab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it, vi } from "vitest";
import { isLeaf, type PaneNode } from "./panes";
import { claimLiveShells } from "./reattach";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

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

  it("claims only live shells, once each; stale and duplicate bindings are dropped", () => {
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
    expect(out.flatMap((t) => leaves((t as TerminalTab).paneTree))).toEqual([
      { id: 3, pty: 5 },
      { id: 4, pty: undefined },
      { id: 8, pty: undefined },
    ]);
  });

  it("after a relaunch nothing is live, so no saved binding survives", () => {
    const { tabs, claims } = claimLiveShells(
      [tab(1, { kind: "leaf", id: 3, pty: 1 })],
      new Set(),
    );
    expect(claims.size).toBe(0);
    expect(leaves((tabs[0] as TerminalTab).paneTree)).toEqual([
      { id: 3, pty: undefined },
    ]);
  });
});
