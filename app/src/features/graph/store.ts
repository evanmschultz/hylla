/**
 * Zustand store for the graph window — the single source of truth the graph
 * UI subscribes to (narrow selectors, never the whole store). {@link useGraphData}
 * is the ONLY one that reads the backend and writes what it read. The canvas
 * and the panes write only the selection, its pin and the open list, through
 * the stage rules of `stage.ts`; the picker writes only a
 * {@link GraphState.pick} and the page only a {@link GraphState.retry} or a
 * {@link GraphState.hide}, and the hook acts on each. WHY separate from the
 * fetch hook: the store is a plain state container (trivially unit-testable,
 * StrictMode-safe — `getState()` writes are idempotent), the effects/polling
 * live in the hook.
 */

import type { GraphHead, NodeId, Scope } from "@/lib/hylla";
import type { GraphReadTiming, GraphSource } from "@/lib/hylla/compactGraph";
import { create } from "zustand";
import { outsidePick, type PinReach, type Stage, type StepList } from "./stage";

/**
 * Lifecycle of the graph data. `empty` is DISTINCT from `ready`: an empty
 * store must surface an explicit "ingest first" affordance, NEVER a blank
 * canvas (a blank canvas reads as a broken/loading view — a false state).
 */
export type GraphStatus = "idle" | "loading" | "ready" | "empty" | "error";

/**
 * The graph read the page waits on. `stalled` is true once the wait given to
 * the answer has run out while the read still runs, or while the page waits
 * for an earlier read to end before its own starts: it is not an error, and
 * the view is used when the read ends.
 */
export interface GraphRead {
  /** When the page began to wait, in ms since the epoch. */
  since: number;
  stalled: boolean;
  /** True while the page waits for an earlier read of another scope to end
   * before its own starts. */
  waiting?: boolean;
  /** The words said once the page has waited too long, while the read still
   * runs. */
  overdue?: string;
}

/** One node picked by {@link GraphState.select}: a search hit, a row of the
 * info box, or a box in the flow. `seq` counts the picks, so the same node
 * picked twice is two picks. */
export interface NodePick {
  readonly id: NodeId | null;
  readonly seq: number;
}

/** The graph window's observable state + its (hook-only) mutators. */
export interface GraphState {
  /** Active view scope; `null` before bootstrap. `"Corpus"` = whole store. */
  scope: Scope | null;
  /** Inspector selection — `null` = nothing selected. */
  selection: NodeId | null;
  /** The selection is pinned: the canvas draws only its chain. */
  pinned: boolean;
  /** The last pick made by `select`, or `null` before the first. A new
   * object at each pick, so a reader sees the same node picked again. The
   * flow's own box clicks count too: the flow tells its own picks apart. The
   * canvas's stage is no pick. */
  nodePick: NodePick | null;
  /** The flow layout is shown. The flow selects nodes the map's view may not
   * hold, so a new view keeps a selection it lacks. */
  flowShown: boolean;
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
  /** The last fetched view, kept in its original representation. */
  view: GraphSource | null;
  timing?: GraphReadTiming;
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
  /** True while `error` is a graph read that failed, or a view the page
   * could not build or draw: no read starts again until the person presses
   * Retry or the head moves, so a failing read or renderer never runs in a
   * loop. A read that failed because the core could not be reached is not
   * marked: the next healthy head reads it again. */
  failedRead: boolean;
  /** False while `error` is one Retry cannot mend (a broken scope link). */
  retryable: boolean;
  /** The graph read running now, else `null`. */
  read: GraphRead | null;
  /** The words said over the shown view when its refresh was given up: the
   * view stays, and may be old. `null` otherwise. */
  givenUp: string | null;
  /** How many scopes the person has picked; `0` until the first pick. */
  picks: number;
  /** How many times the person has pressed Retry. */
  retries: number;
  /** The map draws the background kinds (package and lock file nodes) and
   * their edges, which the core leaves out unless asked. The page sets it
   * from the bar's switch. */
  includePackages: boolean;

  /** Set the active scope (the hook's bootstrap). */
  setScope: (scope: Scope | null) => void;
  /** The person picked `scope`: it is the scope now, with no head marker yet,
   * so the hook reads its view. A read of that same scope that runs now
   * stays shown: its view serves the pick. */
  pick: (scope: Scope) => void;
  /** The person pressed Retry: the hook reads again at once, or uses the
   * read that runs now, which stays shown. A shown view stays shown. */
  retry: () => void;
  /** The person hid the overdue alert of a first load: the read still runs,
   * and the page shows its wait again. */
  hide: () => void;
  /** A pick from outside the canvas (a search hit, a concept member, a row of
   * the info box), or `null` to clear: on the pinned chain it takes the pin;
   * anywhere else the pin is dropped. */
  select: (id: NodeId | null) => void;
  /** The canvas writes the stage its clicks and keys computed. */
  setStage: (stage: Stage) => void;
  /** The page shows the flow layout, or the map. The map's list of next steps
   * closes with the map. Back on the map, a selection its view lacks is
   * cleared, as a new view clears one. */
  setFlowShown: (shown: boolean) => void;
  /** The canvas registers what it draws; `null` when it unmounts. */
  setDrawnTest: (test: ((id: NodeId) => boolean) | null) => void;
  /** The canvas registers its pin test; `null` when it unmounts. */
  setPinReach: (test: ((id: NodeId) => PinReach) | null) => void;
  /** Record the latest growth marker. */
  setHead: (head: GraphHead) => void;
  /** Store a fetched view; derives `ready` vs `empty` from node count. */
  setView: (view: GraphSource, timing?: GraphReadTiming) => void;
  /** Enter the loading phase (fetch in flight). */
  setLoading: () => void;
  /** No artifacts / no nodes → the explicit "ingest first" phase. */
  setEmpty: () => void;
  /** Record the graph read running now, or `null` when none runs. */
  setRead: (read: GraphRead | null) => void;
  /** Enter the error phase with a surfaced message. `failedRead` marks the
   * failure of a graph read, or of building or drawing its view, which waits
   * for Retry. */
  setError: (message: string, failedRead?: boolean) => void;
  /** The read that runs now is slow, and still runs: its view is used when it
   * ends. Over a shown view the words go on the read, and the view stays;
   * with no view to show they are the error. */
  setOverdue: (message: string) => void;
  /** The refresh of the shown view was given up: keep the view and say
   * `message` over it. With no view to show it is a failed read, said in
   * `message`. */
  setGivenUp: (message: string) => void;
  /** Enter the error phase for a broken scope link, which Retry cannot mend. */
  setLinkError: (message: string) => void;
  /** Draw the background kinds (packages and lock files), or not: the hook
   * reads the view again. A shown view stays shown until the new one
   * arrives. */
  setIncludePackages: (on: boolean) => void;
}

function hasPoint(view: GraphSource, id: NodeId): boolean {
  return "compact" in view
    ? view.indexOf(id) !== undefined
    : view.nodes.some((n) => n.id === id);
}

/** The panes share the name lookup. Compact views already index their ids. */
export function viewNames(
  view: GraphSource | null,
): Pick<ReadonlyMap<NodeId, string>, "get" | "has"> {
  if (view && "compact" in view) {
    return {
      has: (id) => hasPoint(view, id),
      get(id) {
        const i = view.indexOf(id);
        return i === undefined ? undefined : view.nameAt(i);
      },
    };
  }
  return new Map((view?.nodes ?? []).map((n) => [n.id, n.name]));
}

/** True while the page shows a view: a read then refreshes it in place. */
function shownView(state: GraphState): boolean {
  return state.status === "ready" && state.view !== null;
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
  nodePick: null,
  flowShown: false,
  list: null,
  isDrawn: () => false,
  pinReach: () => "filtered",
  head: null,
  view: null,
  revision: 0,
  status: "idle",
  error: null,
  failedRead: false,
  retryable: true,
  read: null,
  givenUp: null,
  picks: 0,
  retries: 0,
  includePackages: false,

  setScope: (scope) => set({ scope }),
  pick: (scope) =>
    set((state) => ({
      ...(state.flowShown &&
      JSON.stringify(state.scope) !== JSON.stringify(scope)
        ? // The flow keeps a selection by id across views; another scope
          // holds other ids.
          { selection: null, pinned: false, list: null }
        : {}),
      scope,
      head: null,
      status: "loading",
      error: null,
      failedRead: false,
      retryable: true,
      read:
        JSON.stringify(state.scope) === JSON.stringify(scope)
          ? state.read
          : null,
      givenUp: null,
      picks: state.picks + 1,
    })),
  retry: () =>
    set((state) => ({
      status: shownView(state) ? "ready" : "loading",
      error: null,
      failedRead: false,
      retryable: true,
      givenUp: null,
      retries: state.retries + 1,
    })),
  hide: () => set({ status: "loading", error: null }),
  select: (id) =>
    set((state) => ({
      ...outsidePick(stageOf(state), id, state.isDrawn),
      nodePick: { id, seq: (state.nodePick?.seq ?? 0) + 1 },
    })),
  setStage: (stage) =>
    set({
      selection: stage.selection,
      pinned: stage.pinned,
      list: stage.list,
    }),
  setFlowShown: (shown) =>
    set((state) => {
      if (shown) return { flowShown: true, list: null };
      const held =
        state.view === null ||
        state.selection === null ||
        hasPoint(state.view, state.selection);
      return held
        ? { flowShown: false }
        : { flowShown: false, selection: null, pinned: false, list: null };
    }),
  setDrawnTest: (test) => set({ isDrawn: test ?? (() => false) }),
  setPinReach: (test) => set({ pinReach: test ?? (() => "filtered") }),
  setHead: (head) => set({ head }),
  setView: (view, timing) =>
    // An empty payload is the "ingest first" state, not a (misleading) ready
    // canvas — keep the two phases distinct even once a view has arrived.
    //
    // Stale-selection reconcile: an out-of-process ingest can
    // REMOVE/REPLACE the selected node between poll ticks. If the selection is
    // absent from the refetched node set, CLEAR it — a dangling id would keep an
    // inspector panel open on a node that no longer exists (panel-safe,
    // never a false state). O(view size) once per refetch (rare, F1-gated).
    // While the flow is shown the selection stays: the flow and the info box
    // read it by id, and say so when it is gone.
    set((state) => {
      const stillPresent =
        state.selection !== null && hasPoint(view, state.selection);
      return {
        view,
        timing,
        // Bump per refetch so GraphPage gives the new data a fresh Cosmos owner;
        // the old renderer is destroyed during the keyed subtree replacement.
        revision: state.revision + 1,
        status: view.node_total === 0 ? "empty" : "ready",
        error: null,
        failedRead: false,
        retryable: true,
        read: null,
        givenUp: null,
        selection: stillPresent || state.flowShown ? state.selection : null,
        pinned: stillPresent && state.pinned,
        // The list names nodes of the old view; the new view may not hold them.
        list: null,
      };
    }),
  setLoading: () =>
    set({
      status: "loading",
      error: null,
      failedRead: false,
      retryable: true,
      read: null,
      givenUp: null,
    }),
  setEmpty: () =>
    set({
      status: "empty",
      view: null,
      error: null,
      failedRead: false,
      retryable: true,
      read: null,
      givenUp: null,
    }),
  setRead: (read) => set({ read }),
  setError: (message, failedRead = false) =>
    set({
      status: "error",
      error: message,
      failedRead,
      retryable: true,
      read: null,
      givenUp: null,
    }),
  setOverdue: (message) =>
    set((state) => {
      const read = state.read && { ...state.read, overdue: message };
      if (shownView(state)) return { read };
      return {
        status: "error",
        error: message,
        failedRead: false,
        retryable: true,
        read,
      };
    }),
  setGivenUp: (message) =>
    set((state) =>
      shownView(state)
        ? { read: null, givenUp: message }
        : {
            status: "error",
            error: message,
            failedRead: true,
            retryable: true,
            read: null,
            givenUp: null,
          },
    ),
  setLinkError: (message) =>
    set({
      status: "error",
      error: message,
      failedRead: false,
      retryable: false,
      read: null,
      givenUp: null,
    }),
  setIncludePackages: (on) => set({ includePackages: on }),
}));
