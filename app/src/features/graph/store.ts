/**
 * Zustand store for the graph window — the single source of truth the graph
 * UI subscribes to (narrow selectors, never the whole store). Graph hooks share
 * publication ownership; components read. WHY separate from the fetch hook: the
 * store is a plain state container (trivially unit-testable, StrictMode-safe —
 * `getState()` writes are idempotent), the effects/polling live in the hook.
 */

import type { GraphHead, GraphView, NodeId, Scope } from "@/lib/hylla";
import { create } from "zustand";

/**
 * Lifecycle of the graph data. `empty` is DISTINCT from `ready`: an empty
 * store must surface an explicit "ingest first" affordance, NEVER a blank
 * canvas (a blank canvas reads as a broken/loading view — a false state).
 */
export type GraphStatus = "idle" | "loading" | "ready" | "empty" | "error";

/** The graph window's observable state + its (hook-only) mutators. */
export interface GraphState {
  /** Active view scope; `null` before bootstrap. `"Corpus"` = whole store. */
  scope: Scope | null;
  requestGeneration: number;
  navigationRequestSequence: number;
  revisionInvalid: boolean;
  headRequestSequence: number;
  headSucceededSequence: number;
  /** Inspector selection — `null` = nothing selected. */
  selection: NodeId | null;
  /** Last observed cheap growth marker (F1); drives refetch in the hook. */
  head: GraphHead | null;
  /** Last fetched view; `node_total === nodes.length` is the self-consistency
   * invariant the store never breaks (it stores the payload verbatim). */
  view: GraphView | null;
  /** Monotonic refetch counter — bumped on EVERY {@link setView}. Keys the
   * Cosmos GraphCanvas subtree (GraphPage), giving each head-delta
   * view one owner that destroys its old WebGL instance before the replacement
   * creates its typed-array projection. Historical root cause: the retired
   * react-sigma in-place refresh/kill path raced `sigma.refresh()` against
   * `Sigma.kill()` (emptying `nodePrograms`) and threw `no suitable program for
   * node type "circle"` → GraphErrorBoundary → poller freeze (DL-29 FC3,
   * live-proven). */
  revision: number;
  /** Current lifecycle phase — see {@link GraphStatus}. */
  status: GraphStatus;
  /** Human-readable failure message when `status === "error"`, else `null`. */
  error: string | null;

  /** Set the active scope (bootstrap / future scope picker). */
  setScope: (scope: Scope | null) => void;
  /** Select / clear the inspector node. */
  select: (id: NodeId | null) => void;
  /** Record the latest growth marker. */
  setHead: (head: GraphHead) => void;
  /** Store a fetched view; derives `ready` vs `empty` from node count. */
  setView: (view: GraphView, ready?: boolean) => void;
  /** Enter the loading phase (fetch in flight). */
  setLoading: () => void;
  /** No artifacts / no nodes → the explicit "ingest first" phase. */
  setEmpty: () => void;
  /** Enter the error phase with a surfaced message. */
  setError: (message: string) => void;
}

/**
 * The graph store. Actions are stable identities (created once) so effects can
 * depend on them without re-subscribing.
 */
export const useGraphStore = create<GraphState>((set) => ({
  scope: null,
  requestGeneration: 0,
  navigationRequestSequence: 0,
  revisionInvalid: false,
  headRequestSequence: 0,
  headSucceededSequence: 0,
  selection: null,
  head: null,
  view: null,
  revision: 0,
  status: "idle",
  error: null,

  setScope: (scope) =>
    set((state) =>
      JSON.stringify(state.scope) === JSON.stringify(scope)
        ? { scope }
        : { scope, view: null, selection: null, revisionInvalid: false },
    ),
  select: (selection) => set({ selection }),
  setHead: (head) => set({ head }),
  setView: (view, ready = true) =>
    // An empty payload is the "ingest first" state, not a (misleading) ready
    // canvas — keep the two phases distinct even once a view has arrived.
    //
    // Stale-selection reconcile (DL-27 hold): an out-of-process ingest can
    // REMOVE/REPLACE the selected node between poll ticks. If the selection is
    // absent from the refetched node set, CLEAR it — a dangling id would keep an
    // inspector panel open on a node that no longer exists (panel-safe, §1.1.22
    // never-false-state). O(view size) once per refetch (rare, F1-gated).
    set((state) => {
      if (state.revisionInvalid) return state;
      const stillPresent =
        state.selection !== null &&
        view.nodes.some((n) => n.id === state.selection);
      return {
        view,
        // Bump per refetch so GraphPage gives the new data a fresh Cosmos owner;
        // the old renderer is destroyed during the keyed subtree replacement.
        revision: state.revision + 1,
        status: ready
          ? view.nodes.length === 0
            ? "empty"
            : "ready"
          : state.status,
        error: ready ? null : state.error,
        selection: stillPresent ? state.selection : null,
      };
    }),
  setLoading: () =>
    set((state) =>
      state.revisionInvalid ? state : { status: "loading", error: null },
    ),
  setEmpty: () => set({ status: "empty", view: null, error: null }),
  setError: (message) => set({ status: "error", error: message }),
}));
