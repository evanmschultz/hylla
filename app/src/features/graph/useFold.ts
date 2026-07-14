/**
 * Fold/expand state for the GraphView — collapses a node's `contains` subtree so
 * a hub can be reasoned about without its declaration noise, and restores it on
 * re-toggle. WHY here (not in the store): folding is a pure VIEW concern over the
 * graphology model (no backend round-trip), so it lives next to the renderer and
 * unit-tests offline against a real `Graph`.
 *
 * Model: `folded` = the set of user-collapsed roots (kept VISIBLE — the affordance
 * stays clickable); `hidden` = every `contains`-descendant of any folded root,
 * recomputed from scratch on each change so NESTED folds compose correctly (a
 * node hidden by an outer fold stays hidden regardless of inner toggles). Sigma
 * drops edges to hidden endpoints itself, so no edge bookkeeping is needed.
 */

import { useCallback, useEffect, useMemo, useState } from "react";

import type { HyllaGraph } from "./toGraphology";

/** Fold controls surfaced to GraphCanvas + assertable in tests. */
export interface FoldControls {
  /** All `contains`-descendants of folded roots — rendered `hidden`. */
  hidden: ReadonlySet<string>;
  /** Collapse (if expanded) or expand (if folded) `node`'s subtree. No-op for a
   * leaf (`hasChildren === false`) so a mis-fire can't fold nothing. */
  toggle: (node: string) => void;
  /** Count of collapsed roots (DOM-surfaced for the fold acceptance assert). */
  foldedCount: number;
  /** Count of hidden descendants (DOM-surfaced; expand ⇒ returns to 0). */
  hiddenCount: number;
}

/**
 * BFS the `contains` out-edges from every `root`, collecting descendants. The
 * accumulating set doubles as the visited guard, so a (malformed) `contains`
 * cycle terminates instead of spinning. Roots are NOT included (they stay
 * visible); a root that is itself another root's descendant hides via that root.
 */
export function collectDescendants(
  graph: HyllaGraph,
  roots: ReadonlySet<string>,
): Set<string> {
  const hidden = new Set<string>();
  const stack: string[] = [];
  for (const r of roots) if (graph.hasNode(r)) stack.push(r);
  while (stack.length > 0) {
    const n = stack.pop() as string;
    graph.forEachOutEdge(n, (_edge, attrs, _source, target) => {
      if (attrs.edgeFamily !== "contains") return;
      if (!hidden.has(target)) {
        hidden.add(target);
        stack.push(target);
      }
    });
  }
  return hidden;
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
  useEffect(() => {
    setFolded(new Set());
  }, [graph]);

  const hidden = useMemo(
    () => (graph ? collectDescendants(graph, folded) : new Set<string>()),
    [graph, folded],
  );

  const toggle = useCallback(
    (node: string) => {
      if (!graph || !graph.hasNode(node)) return;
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

  // Memoize the returned controls so GraphCanvas's `registerEvents` effect (deps
  // include `fold`) re-registers ONLY on a real fold-state/graph change — never
  // per render. Correctness must not lean on React-Compiler auto-memo of this
  // literal (a compiler bailout would else cascade setState/effect re-registers).
  return useMemo(
    () => ({
      hidden,
      toggle,
      foldedCount: folded.size,
      hiddenCount: hidden.size,
    }),
    [hidden, toggle, folded],
  );
}
