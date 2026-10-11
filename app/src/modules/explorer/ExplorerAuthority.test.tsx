import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import {
  type ExplorerRow,
  explorerTreeItemId,
  includeExplorerActiveIndex,
  resolveExplorerActiveSync,
  resolveExplorerHorizontalNavigation,
  shouldReturnExplorerFocusToTree,
} from "./FileExplorer";
import {
  type ExplorerDragSession,
  isExactExplorerSurface,
  resolveExplorerDropTarget,
  transitionExplorerDrag,
} from "./lib/useExplorerDnd";
import { EntryRow, StatusRow } from "./TreeRow";

function entry(
  path: string,
  depth: number,
  options: Partial<
    Pick<ExplorerRow & { kind: "entry" }, "isDir" | "isExpanded">
  > = {},
): ExplorerRow {
  return {
    kind: "entry",
    key: path,
    path,
    name: path.slice(path.lastIndexOf("/") + 1),
    isDir: options.isDir ?? false,
    isLink: false,
    isExpanded: options.isExpanded ?? false,
    depth,
    gitignored: false,
    gitStatusCode: null,
  };
}

function entryIndexes(rows: readonly ExplorerRow[]): {
  paths: string[];
  indexes: Map<string, number>;
} {
  const paths: string[] = [];
  const indexes = new Map<string, number>();
  rows.forEach((row, index) => {
    if (row.kind === "entry") {
      paths.push(row.path);
      indexes.set(row.path, index);
    }
  });
  return { paths, indexes };
}

describe("Explorer drag authority", () => {
  const owner = Symbol("owner");
  const nested = Symbol("nested");
  const directories = new Set(["/root/a", "/root/a/child", "/root/b"]);
  const isDir = (path: string) => directories.has(path);

  it("accepts only the exact explorer source/target surface and root", () => {
    expect(isExactExplorerSurface(owner, owner)).toBe(true);
    expect(isExactExplorerSurface(owner, nested)).toBe(false);

    const base = {
      root: "/root",
      source: "/root/a/file.txt",
      ownerSurface: owner,
      hitPathOwned: true,
      isDir,
    };
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: owner,
        hitPath: null,
      }),
    ).toBe("/root");
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: owner,
        hitPath: "/root/b/item.txt",
      }),
    ).toBe("/root/b");
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: nested,
        hitPath: "/root/b",
      }),
    ).toBeNull();
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: owner,
        hitPath: "/root/b",
        hitPathOwned: false,
      }),
    ).toBeNull();
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: owner,
        hitPath: "/outside",
      }),
    ).toBeNull();
    expect(
      resolveExplorerDropTarget({
        ...base,
        hitSurface: owner,
        hitPath: "/root/a",
      }),
    ).toBeNull();
    expect(
      resolveExplorerDropTarget({
        ...base,
        source: "/root/a",
        hitSurface: owner,
        hitPath: "/root/a/child",
      }),
    ).toBeNull();
  });

  it("lets only the owner pointer mutate or clean up and cancels on root change", () => {
    const initial: ExplorerDragSession = {
      pointerId: 7,
      root: "/root",
      workspaceKey: "local",
      source: "/root/a/file.txt",
      held: true,
      active: false,
      target: null,
    };
    const foreignMove = transitionExplorerDrag(initial, {
      type: "move",
      pointerId: 8,
      distance: 20,
      target: "/root/b",
    });
    expect(foreignMove).toEqual({
      session: initial,
      cleanup: false,
      suppressClick: false,
      move: null,
    });
    const foreignFinish = transitionExplorerDrag(initial, {
      type: "finish",
      pointerId: 8,
      commit: true,
      currentRoot: "/root",
      currentWorkspaceKey: "local",
    });
    expect(foreignFinish.cleanup).toBe(false);
    expect(foreignFinish.session).toBe(initial);
    expect(
      transitionExplorerDrag(initial, {
        type: "finish",
        pointerId: 7,
        commit: true,
        currentRoot: "/root",
        currentWorkspaceKey: "local",
      }),
    ).toEqual({
      session: null,
      cleanup: true,
      suppressClick: false,
      move: null,
    });

    const ownerMove = transitionExplorerDrag(initial, {
      type: "move",
      pointerId: 7,
      distance: 20,
      target: "/root/b",
    });
    expect(ownerMove.session).toMatchObject({
      active: true,
      target: "/root/b",
    });
    const foreignCancel = transitionExplorerDrag(ownerMove.session, {
      type: "finish",
      pointerId: 8,
      commit: false,
      currentRoot: "/root",
      currentWorkspaceKey: "local",
    });
    expect(foreignCancel.cleanup).toBe(false);
    expect(foreignCancel.session).toBe(ownerMove.session);
    const rootChange = transitionExplorerDrag(ownerMove.session, {
      type: "root-change",
    });
    expect(rootChange).toEqual({
      session: null,
      cleanup: true,
      suppressClick: true,
      move: null,
    });
    expect(
      transitionExplorerDrag(rootChange.session, {
        type: "root-change",
      }).cleanup,
    ).toBe(false);

    const ownerFinish = transitionExplorerDrag(ownerMove.session, {
      type: "finish",
      pointerId: 7,
      commit: true,
      currentRoot: "/root",
      currentWorkspaceKey: "local",
    });
    expect(ownerFinish).toEqual({
      session: null,
      cleanup: true,
      suppressClick: true,
      move: { from: "/root/a/file.txt", toDir: "/root/b" },
    });
  });

  it("lets a finger's slide end the gesture, and only a held finger drag", () => {
    const byHand: ExplorerDragSession = {
      pointerId: 7,
      root: "/root",
      workspaceKey: "local",
      source: "/root/lanes",
      held: false,
      active: false,
      target: null,
    };
    // A slide before the hold is a scroll: the gesture ends, moving nothing.
    expect(
      transitionExplorerDrag(byHand, {
        type: "move",
        pointerId: 7,
        distance: 20,
        target: "/root/info",
      }),
    ).toEqual({
      session: null,
      cleanup: true,
      suppressClick: false,
      move: null,
    });
    // A lift for another pointer is not this finger's.
    expect(
      transitionExplorerDrag(byHand, { type: "lift", pointerId: 8 }).session,
    ).toBe(byHand);
    const lifted = transitionExplorerDrag(byHand, {
      type: "lift",
      pointerId: 7,
    }).session;
    expect(lifted).toMatchObject({ held: true, active: true });
    const over = transitionExplorerDrag(lifted, {
      type: "move",
      pointerId: 7,
      distance: 20,
      target: "/root/info",
    }).session;
    expect(
      transitionExplorerDrag(over, {
        type: "finish",
        pointerId: 7,
        commit: true,
        currentRoot: "/root",
        currentWorkspaceKey: "local",
      }).move,
    ).toEqual({ from: "/root/lanes", toDir: "/root/info" });
  });

  it("cannot commit a stale drag into a replacement workspace", () => {
    const active: ExplorerDragSession = {
      pointerId: 7,
      root: "/workspace",
      workspaceKey: "local",
      source: "/workspace/source.txt",
      held: true,
      active: true,
      target: "/workspace/target",
    };
    expect(
      transitionExplorerDrag(active, {
        type: "finish",
        pointerId: 7,
        commit: true,
        currentRoot: "/workspace",
        currentWorkspaceKey: "wsl:Ubuntu",
      }),
    ).toEqual({
      session: null,
      cleanup: true,
      suppressClick: true,
      move: null,
    });
  });
});

describe("Explorer keyboard authority", () => {
  it("moves right only to a direct child of an expanded directory", () => {
    const rows = [
      entry("/root/a", 0, { isDir: true, isExpanded: true }),
      entry("/root/a/child", 1),
      entry("/root/a/child/deep", 2),
      entry("/root/sibling", 0),
    ];
    const { paths, indexes } = entryIndexes(rows);
    expect(
      resolveExplorerHorizontalNavigation(
        "ArrowRight",
        "/root/a",
        "/root",
        paths,
        rows,
        indexes,
      ),
    ).toEqual({ type: "select", path: "/root/a/child" });

    const withoutChild = [rows[0], rows[3]];
    const sparse = entryIndexes(withoutChild);
    expect(
      resolveExplorerHorizontalNavigation(
        "ArrowRight",
        "/root/a",
        "/root",
        sparse.paths,
        withoutChild,
        sparse.indexes,
      ),
    ).toEqual({ type: "none" });
  });

  it("moves left to and reveals only a visible parent", () => {
    const rows = [
      entry("/root/a", 0, { isDir: true }),
      entry("/root/a/child", 1),
      entry("/root/top", 0),
    ];
    const { paths, indexes } = entryIndexes(rows);
    expect(
      resolveExplorerHorizontalNavigation(
        "ArrowLeft",
        "/root/a/child",
        "/root",
        paths,
        rows,
        indexes,
      ),
    ).toEqual({ type: "select", path: "/root/a" });
    expect(
      resolveExplorerHorizontalNavigation(
        "ArrowLeft",
        "/root/top",
        "/root",
        paths,
        rows,
        indexes,
      ),
    ).toEqual({ type: "none" });
  });
});

describe("Explorer virtual tree semantics", () => {
  it("resynchronizes the same active path after a null transition", () => {
    const first = resolveExplorerActiveSync("/root/x", true, null, null);
    expect(first).toEqual({
      lastSyncedPath: "/root/x",
      selectPath: "/root/x",
      revealPath: "/root/x",
    });
    expect(resolveExplorerActiveSync("/root/x", true, "/root/x", null)).toEqual(
      {
        lastSyncedPath: "/root/x",
        selectPath: null,
        revealPath: "/root/x",
      },
    );
    const cleared = resolveExplorerActiveSync(
      null,
      false,
      "/root/y",
      first.lastSyncedPath,
    );
    expect(cleared).toEqual({
      lastSyncedPath: null,
      selectPath: null,
      revealPath: null,
    });
    expect(
      resolveExplorerActiveSync(
        "/root/x",
        true,
        "/root/y",
        cleared.lastSyncedPath,
      ),
    ).toEqual({
      lastSyncedPath: "/root/x",
      selectPath: "/root/x",
      revealPath: "/root/x",
    });
  });

  it("resynchronizes a path hidden and then revealed by tree visibility", () => {
    const first = resolveExplorerActiveSync("/root/dir/x", true, null, null);
    const hidden = resolveExplorerActiveSync(
      "/root/dir/x",
      false,
      null,
      first.lastSyncedPath,
    );
    expect(hidden).toEqual({
      lastSyncedPath: null,
      selectPath: null,
      revealPath: null,
    });
    expect(
      resolveExplorerActiveSync(
        "/root/dir/x",
        true,
        null,
        hidden.lastSyncedPath,
      ),
    ).toEqual({
      lastSyncedPath: "/root/dir/x",
      selectPath: "/root/dir/x",
      revealPath: "/root/dir/x",
    });
  });

  it("waits for a new invisible active path and preserves user navigation", () => {
    const first = resolveExplorerActiveSync("/root/x", true, null, null);
    const waiting = resolveExplorerActiveSync(
      "/root/y",
      false,
      "/root/x",
      first.lastSyncedPath,
    );
    expect(waiting).toEqual({
      lastSyncedPath: null,
      selectPath: null,
      revealPath: null,
    });
    expect(
      resolveExplorerActiveSync(
        "/root/y",
        true,
        "/root/x",
        waiting.lastSyncedPath,
      ),
    ).toEqual({
      lastSyncedPath: "/root/y",
      selectPath: "/root/y",
      revealPath: "/root/y",
    });
    expect(
      resolveExplorerActiveSync("/root/y", true, "/root/x", "/root/y"),
    ).toEqual({
      lastSyncedPath: "/root/y",
      selectPath: null,
      revealPath: null,
    });
  });

  it("keeps the active descendant mounted and linked to a real treeitem", () => {
    expect(includeExplorerActiveIndex([8, 9, 10], 2)).toEqual([2, 8, 9, 10]);

    const id = explorerTreeItemId(":tree:", "/root/a");
    const markup = renderToStaticMarkup(
      <div role="tree" aria-activedescendant={id} tabIndex={0}>
        <EntryRow
          treeItemId={id}
          path="/root/a"
          name="a"
          isDir
          isExpanded
          depth={0}
          actions={{
            toggle: vi.fn(),
            openLink: vi.fn(),
            beginRename: vi.fn(),
            commitRename: vi.fn(),
            cancelRename: vi.fn(),
          }}
          renameInProgress={false}
          isSelected
          isRenaming={false}
          onOpenFile={vi.fn()}
          onSelectPath={vi.fn()}
        />
      </div>,
    );

    expect(markup).toContain(`aria-activedescendant="${id}"`);
    expect(markup).toContain(`id="${id}"`);
    expect(markup).toContain('role="treeitem"');
    expect(markup).toContain('aria-level="1"');
    expect(markup).toContain('aria-expanded="true"');
    expect(markup).toContain('aria-selected="true"');
    expect(markup).toContain('tabindex="-1"');
  });

  it("returns row focus to the composite tree but preserves editors", () => {
    expect(
      shouldReturnExplorerFocusToTree({
        tagName: "BUTTON",
        isContentEditable: false,
      }),
    ).toBe(true);
    expect(
      shouldReturnExplorerFocusToTree({
        tagName: "INPUT",
        isContentEditable: false,
      }),
    ).toBe(false);
    expect(
      shouldReturnExplorerFocusToTree({
        tagName: "DIV",
        isContentEditable: true,
      }),
    ).toBe(false);
  });

  it("publishes terminal directory failures through an alert", () => {
    const markup = renderToStaticMarkup(
      <StatusRow depth={1} tone="error" message="filesystem watch failed" />,
    );
    expect(markup).toContain('role="alert"');
    expect(markup).toContain("filesystem watch failed");
  });
});
