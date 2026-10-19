export type PaneId = number;

export type SplitDir = "row" | "col";

export type PaneNode =
  /**
   * `pty`: the shell a restored leaf held before a reload, until it is claimed.
   * `launch`: the user's command, typed into the new shell a restart gives it.
   */
  | { kind: "leaf"; id: PaneId; cwd?: string; pty?: number; launch?: string }
  | {
      kind: "split";
      id: PaneId;
      dir: SplitDir;
      children: PaneNode[];
      /**
       * The share of each child, in percent and in order, as the person last
       * dragged them (DL-606); absent, the panes share the room evenly.
       */
      sizes?: number[];
    };

/** A split's children, with the sizes the person gave them gone: a pane
 * joining or leaving lays the split out anew. */
function withChildren(
  split: Extract<PaneNode, { kind: "split" }>,
  children: PaneNode[],
): PaneNode {
  const { sizes: _gone, ...rest } = split;
  return children.length === split.children.length
    ? { ...split, children }
    : { ...rest, children };
}

/**
 * Sets the sizes the person gave split `splitId`. The tree is returned as it
 * was when they did not change, or when they do not fit its panes.
 */
export function setSplitSizes(
  tree: PaneNode,
  splitId: PaneId,
  sizes: number[],
): PaneNode {
  if (isLeaf(tree)) return tree;
  if (tree.id === splitId) {
    if (sizes.length !== tree.children.length) return tree;
    const was = tree.sizes;
    if (was?.length === sizes.length && was.every((s, i) => s === sizes[i]))
      return tree;
    return { ...tree, sizes: [...sizes] };
  }
  let changed = false;
  const children = tree.children.map((c) => {
    const u = setSplitSizes(c, splitId, sizes);
    if (u !== c) changed = true;
    return u;
  });
  return changed ? { ...tree, children } : tree;
}

export function isLeaf(n: PaneNode): n is Extract<PaneNode, { kind: "leaf" }> {
  return n.kind === "leaf";
}

export function leafIds(n: PaneNode): PaneId[] {
  if (isLeaf(n)) return [n.id];
  return n.children.flatMap(leafIds);
}

/** The shell each leaf was restored or adopted with, by leaf. */
export function leafPtys(n: PaneNode): Map<PaneId, number> {
  if (isLeaf(n)) return new Map(n.pty === undefined ? [] : [[n.id, n.pty]]);
  return new Map(n.children.flatMap((c) => [...leafPtys(c)]));
}

export function findLeafCwd(n: PaneNode, id: PaneId): string | undefined {
  if (isLeaf(n)) return n.id === id ? n.cwd : undefined;
  for (const c of n.children) {
    const found = findLeafCwd(c, id);
    if (found !== undefined) return found;
  }
  return undefined;
}

export function setLeafCwd(n: PaneNode, id: PaneId, cwd: string): PaneNode {
  if (isLeaf(n)) {
    if (n.id !== id || n.cwd === cwd) return n;
    return { ...n, cwd };
  }
  let changed = false;
  const next = n.children.map((c) => {
    const u = setLeafCwd(c, id, cwd);
    if (u !== c) changed = true;
    return u;
  });
  return changed ? { ...n, children: next } : n;
}

export function findLeafLaunch(n: PaneNode, id: PaneId): string | undefined {
  if (isLeaf(n)) return n.id === id ? n.launch : undefined;
  for (const c of n.children) {
    const found = findLeafLaunch(c, id);
    if (found !== undefined) return found;
  }
  return undefined;
}

/** `launch` undefined clears it. */
export function setLeafLaunch(
  n: PaneNode,
  id: PaneId,
  launch: string | undefined,
): PaneNode {
  if (isLeaf(n)) {
    if (n.id !== id || n.launch === launch) return n;
    const { launch: _old, ...rest } = n;
    return launch === undefined ? rest : { ...rest, launch };
  }
  let changed = false;
  const next = n.children.map((c) => {
    const u = setLeafLaunch(c, id, launch);
    if (u !== c) changed = true;
    return u;
  });
  return changed ? { ...n, children: next } : n;
}

/**
 * Insert a new leaf next to `targetId` in direction `dir`.
 *
 * If the target's enclosing split already runs in `dir`, the new leaf is
 * appended as a sibling there (avoids nested same-direction splits — keeps
 * the tree shallow and the resize handles aligned).
 */
export function splitLeaf(
  tree: PaneNode,
  targetId: PaneId,
  newSplitId: PaneId,
  newLeafId: PaneId,
  dir: SplitDir,
  newCwd?: string,
): PaneNode {
  if (tree.kind === "split" && tree.dir === dir) {
    const idx = tree.children.findIndex(
      (c) => c.kind === "leaf" && c.id === targetId,
    );
    if (idx >= 0) {
      const newLeaf: PaneNode = { kind: "leaf", id: newLeafId, cwd: newCwd };
      return withChildren(tree, [
        ...tree.children.slice(0, idx + 1),
        newLeaf,
        ...tree.children.slice(idx + 1),
      ]);
    }
  }
  if (isLeaf(tree)) {
    if (tree.id !== targetId) return tree;
    const newLeaf: PaneNode = { kind: "leaf", id: newLeafId, cwd: newCwd };
    return {
      kind: "split",
      id: newSplitId,
      dir,
      children: [tree, newLeaf],
    };
  }
  return {
    ...tree,
    children: tree.children.map((c) =>
      splitLeaf(c, targetId, newSplitId, newLeafId, dir, newCwd),
    ),
  };
}

/**
 * Remove a leaf and collapse single-child splits left in its wake. Returns
 * `null` when the entire subtree is gone.
 */
export function removeLeaf(tree: PaneNode, targetId: PaneId): PaneNode | null {
  if (isLeaf(tree)) return tree.id === targetId ? null : tree;
  const newChildren: PaneNode[] = [];
  for (const c of tree.children) {
    const r = removeLeaf(c, targetId);
    if (r !== null) newChildren.push(r);
  }
  if (newChildren.length === 0) return null;
  if (newChildren.length === 1) return newChildren[0];
  return withChildren(tree, newChildren);
}

export function nextLeafId(
  tree: PaneNode,
  currentId: PaneId,
  delta: 1 | -1,
): PaneId {
  const ids = leafIds(tree);
  if (ids.length === 0) return currentId;
  const idx = ids.indexOf(currentId);
  if (idx < 0) return ids[0];
  return ids[(idx + delta + ids.length) % ids.length];
}

// Closest neighbor of `leafId` within its enclosing split — prefer the
// next sibling, fall back to the previous. Used to pick the new focus
// when a pane closes (so focus stays in the same neighborhood instead of
// snapping to the first pane in the tree).
export function siblingLeafOf(tree: PaneNode, leafId: PaneId): PaneId | null {
  if (isLeaf(tree)) return null;
  for (let i = 0; i < tree.children.length; i++) {
    const c = tree.children[i];
    if (isLeaf(c) && c.id === leafId) {
      const sibling = tree.children[i + 1] ?? tree.children[i - 1];
      if (!sibling) return null;
      return leafIds(sibling)[0] ?? null;
    }
  }
  for (const c of tree.children) {
    if (!isLeaf(c)) {
      const r = siblingLeafOf(c, leafId);
      if (r !== null) return r;
    }
  }
  return null;
}

export function hasLeaf(tree: PaneNode, id: PaneId): boolean {
  return leafIds(tree).includes(id);
}
