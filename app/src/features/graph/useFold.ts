/**
 * Fold/expand state for the GraphView — collapses a node's `contains` subtree so
 * a hub can be reasoned about without its declaration noise, and restores it on
 * re-toggle. WHY here (not in the store): folding is a pure VIEW concern over the
 * graphology model (no backend round-trip), so GraphPage owns one hook instance
 * and shares its narrow controls with the renderer and node inspector.
 *
 * Model: `folded` = the set of user-collapsed roots (kept VISIBLE — the affordance
 * stays clickable); `hidden` = every `contains`-descendant of any folded root,
 * recomputed from scratch on each change so NESTED folds compose correctly (a
 * node hidden by an outer fold stays hidden regardless of inner toggles). The
 * Cosmos projection drops links to hidden endpoints, so no edge bookkeeping is
 * needed here.
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import type { GraphEdgeAttributes, HyllaGraph } from "./toGraphology";

/** Fold controls surfaced to GraphCanvas + assertable in tests. */
export interface FoldControls {
  /** All `contains`-descendants of folded roots — rendered `hidden`. */
  hidden: ReadonlySet<string>;
  /** Collapse (if expanded) or expand (if folded) `node`'s subtree. No-op for a
   * leaf (`hasChildren === false`) so a mis-fire can't fold nothing. */
  toggle: (node: string) => void;
  /** Whether `node` is itself a collapsed root; null/missing nodes are false. */
  isFolded: (node: string | null) => boolean;
  /** Count of collapsed roots (DOM-surfaced for the fold acceptance assert). */
  foldedCount: number;
  /** Count of hidden descendants (DOM-surfaced; expand ⇒ returns to 0). */
  hiddenCount: number;
  /** Expands every folded root above `node`, so a pinned node is drawn. */
  reveal: (node: string) => void;
}

/** Narrow selected-node action shared by the mutually exclusive responsive controls. */
export interface SelectedFoldControl {
  /** False for no selection, a stale selection, or a leaf. */
  canFold: boolean;
  /** Exact pressed state for the selected collapsed root. */
  isFolded: boolean;
  /** Toggle the selected root; safe no-op when {@link canFold} is false. */
  toggle: () => void;
}

/** Single-sourced visible and accessible name for both responsive controls. */
export function selectedFoldLabel(isFolded: boolean): string {
  return isFolded ? "Expand selected subtree" : "Collapse selected subtree";
}

/**
 * BFS the `contains` out-edges from every `root`, collecting descendants. Each
 * root gets a visited set seeded with itself, so a malformed cycle cannot hide
 * its own origin or spin. The shared hidden union still lets a root hide when it
 * is a descendant of a different folded root.
 */
export function collectDescendants(
  graph: HyllaGraph,
  roots: ReadonlySet<string>,
): Set<string> {
  const hidden = new Set<string>();
  for (const root of roots) {
    if (!graph.hasNode(root)) continue;
    const visited = new Set([root]);
    const stack = [root];
    const descend = (
      _edge: string,
      attrs: GraphEdgeAttributes,
      _source: string,
      target: string,
    ) => {
      if (attrs.edgeFamily !== "contains" || visited.has(target)) return;
      visited.add(target);
      hidden.add(target);
      stack.push(target);
    };
    while (stack.length > 0) {
      graph.forEachOutEdge(stack.pop() as string, descend);
    }
  }
  return hidden;
}

/**
 * The folded roots above `node`: every one reached going up its `contains`
 * edges, over every container it has. Expanding them draws `node` again.
 * Each node is visited once, so a malformed cycle ends.
 */
export function foldsAbove(
  graph: HyllaGraph,
  folded: ReadonlySet<string>,
  node: string,
): Set<string> {
  const found = new Set<string>();
  if (!graph.hasNode(node)) return found;
  const visited = new Set([node]);
  const stack = [node];
  const ascend = (
    _edge: string,
    attrs: GraphEdgeAttributes,
    source: string,
  ) => {
    if (attrs.edgeFamily !== "contains" || visited.has(source)) return;
    visited.add(source);
    if (folded.has(source)) found.add(source);
    stack.push(source);
  };
  while (stack.length > 0) {
    graph.forEachInEdge(stack.pop() as string, ascend);
  }
  return found;
}

/**
 * Fold state bound to `graph`. Resets on graph identity change (a refetch
 * replaces the model wholesale — stale ids must not linger and hide nothing /
 * dangle). `null` graph ⇒ empty controls (pre-mount / loading).
 */
export function useFold(graph: HyllaGraph | null): FoldControls {
  const [folded, setFolded] = useState<ReadonlySet<string>>(() => new Set());

  // New model → drop stale folds. Idempotent under strict double-mount (sets an
  // empty set twice; harmless). Depending on `graph` identity is exact: the
  // memoized model only changes on a real head-delta refetch.
  // biome-ignore lint/correctness/useExhaustiveDependencies: graph identity is the intentional reset signal.
  useEffect(() => {
    setFolded(new Set());
  }, [graph]);

  const hidden = useMemo(
    () => (graph ? collectDescendants(graph, folded) : new Set<string>()),
    [graph, folded],
  );

  const toggle = useCallback(
    (node: string) => {
      if (!graph?.hasNode(node)) return;
      if (!graph.getNodeAttribute(node, "hasChildren")) return; // leaf: nothing to fold
      setFolded((prev) => {
        const next = new Set(prev);
        if (next.has(node)) next.delete(node);
        else next.add(node);
        return next;
      });
    },
    [graph],
  );

  const reveal = useCallback(
    (node: string) => {
      if (graph === null) return;
      setFolded((prev) => {
        const above = foldsAbove(graph, prev, node);
        if (above.size === 0) return prev;
        return new Set([...prev].filter((root) => !above.has(root)));
      });
    },
    [graph],
  );

  const isFolded = useCallback(
    (node: string | null) => node !== null && folded.has(node),
    [folded],
  );

  // Memoize the returned controls so consumers update ONLY on a real
  // fold-state/graph change. Correctness must not lean on React-Compiler
  // auto-memo of this literal.
  return useMemo(
    () => ({
      hidden,
      toggle,
      isFolded,
      foldedCount: folded.size,
      hiddenCount: hidden.size,
      reveal,
    }),
    [hidden, toggle, isFolded, folded, reveal],
  );
}
