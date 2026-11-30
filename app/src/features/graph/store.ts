/**
 * Zustand store for the graph window — the single source of truth the graph
 * UI subscribes to (narrow selectors, never the whole store). {@link useGraphData}
 * writes the data; the canvas and the panes write only the selection, its pin
 * and the open list, through the stage rules of `stage.ts`. WHY separate from the fetch hook: the
 * store is a plain state container (trivially unit-testable, StrictMode-safe —
 * `getState()` writes are idempotent), the effects/polling live in the hook.
 */

import type { GraphHead, GraphView, NodeId, Scope } from "@/lib/hylla";
import { create } from "zustand";
import { outsidePick, type PinReach, type Stage, type StepList } from "./stage";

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
  /** Inspector selection — `null` = nothing selected. */
  selection: NodeId | null;
  /** The selection is pinned: the canvas draws only its chain. */
  pinned: boolean;
  /** The open list of several next steps (see `stage.ts`), or `null`. */
  list: StepList | null;
  /** Whether a node is drawn now. The canvas registers it; while pinned, only
   * the pinned chain is drawn, so this is also the pinned chain's test. */
  isDrawn: (id: NodeId) => boolean;
  /** Whether a node can show its chain, for a pin (see `pinSelection`). The
   * canvas registers it; with no canvas nothing is drawn, so it is
   * `"filtered"`. */
  pinReach: (id: NodeId) => PinReach;
  /** Last observed cheap growth marker (F1); drives refetch in the hook. */
  head: GraphHead | null;
  /** Last fetched view; `node_total === nodes.length` is the self-consistency
   * invariant the store never breaks (it stores the payload verbatim). */
  view: GraphView | null;
  /** Monotonic refetch counter — bumped on EVERY {@link setView}. Keys the
   * Cosmos GraphCanvas subtree (GraphPage), giving each head-delta
   * view one owner that destroys its old WebGL instance before the replacement
   * creates its typed-array projection: a renderer refreshed in place can race
   * its own teardown. */
  revision: number;
  /** Current lifecycle phase — see {@link GraphStatus}. */
  status: GraphStatus;
  /** Human-readable failure message when `status === "error"`, else `null`. */
  error: string | null;

  /** Set the active scope (bootstrap / future scope picker). */
  setScope: (scope: Scope | null) => void;
  /** A pick from outside the canvas (a search hit, a concept member, a row of
   * the info box), or `null` to clear: on the pinned chain it takes the pin;
   * anywhere else the pin is dropped. */
  select: (id: NodeId | null) => void;
  /** The canvas writes the stage its clicks and keys computed. */
  setStage: (stage: Stage) => void;
  /** The canvas registers what it draws; `null` when it unmounts. */
  setDrawnTest: (test: ((id: NodeId) => boolean) | null) => void;
  /** The canvas registers its pin test; `null` when it unmounts. */
  setPinReach: (test: ((id: NodeId) => PinReach) | null) => void;
  /** Record the latest growth marker. */
  setHead: (head: GraphHead) => void;
  /** Store a fetched view; derives `ready` vs `empty` from node count. */
  setView: (view: GraphView) => void;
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
function stageOf(state: GraphState): Stage {
  return { selection: state.selection, pinned: state.pinned, list: state.list };
}

export const useGraphStore = create<GraphState>((set) => ({
  scope: null,
  selection: null,
  pinned: false,
  list: null,
  isDrawn: () => false,
  pinReach: () => "filtered",
  head: null,
  view: null,
  revision: 0,
  status: "idle",
  error: null,

  setScope: (scope) => set({ scope }),
  select: (id) =>
    set((state) => outsidePick(stageOf(state), id, state.isDrawn)),
  setStage: (stage) =>
    set({
      selection: stage.selection,
      pinned: stage.pinned,
      list: stage.list,
    }),
  setDrawnTest: (test) => set({ isDrawn: test ?? (() => false) }),
  setPinReach: (test) => set({ pinReach: test ?? (() => "filtered") }),
  setHead: (head) => set({ head }),
  setView: (view) =>
    // An empty payload is the "ingest first" state, not a (misleading) ready
    // canvas — keep the two phases distinct even once a view has arrived.
    //
    // Stale-selection reconcile: an out-of-process ingest can
    // REMOVE/REPLACE the selected node between poll ticks. If the selection is
    // absent from the refetched node set, CLEAR it — a dangling id would keep an
    // inspector panel open on a node that no longer exists (panel-safe,
    // never a false state). O(view size) once per refetch (rare, F1-gated).
    set((state) => {
      const stillPresent =
        state.selection !== null &&
        view.nodes.some((n) => n.id === state.selection);
      return {
        view,
        // Bump per refetch so GraphPage gives the new data a fresh Cosmos owner;
        // the old renderer is destroyed during the keyed subtree replacement.
        revision: state.revision + 1,
        status: view.nodes.length === 0 ? "empty" : "ready",
        error: null,
        selection: stillPresent ? state.selection : null,
        pinned: stillPresent && state.pinned,
        // The list names nodes of the old view; the new view may not hold them.
        list: null,
      };
    }),
  setLoading: () => set({ status: "loading", error: null }),
  setEmpty: () => set({ status: "empty", view: null, error: null }),
  setError: (message) => set({ status: "error", error: message }),
}));
