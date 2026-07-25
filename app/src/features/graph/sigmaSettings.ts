/**
 * Sigma render settings + the selection/fold-aware reducers for the product
 * GraphView — extracted from the de-risk spike (`spike/GraphSpike.tsx:34-60`)
 * and product-ized: the spike colored by synthetic `community`; the real graph
 * has no community attr, so nodes color by structural `kind` and the reducers
 * additionally drive selection HIGHLIGHT/DIM + fold HIDE.
 *
 * WHY reducers over a live {@link RenderState} (not baked node attrs): highlight
 * + fold state changes far more often than the graph does, and sigma re-runs
 * reducers per frame — closing the reducers over a ref-held {@link RenderState}
 * (see GraphCanvas) lets a single `sigma.refresh()` restyle without mutating the
 * typed graphology model (which owns only SEMANTIC attrs, never render state).
 */

import { EdgeArrowProgram, NodeCircleProgram } from "sigma/rendering";
import type { Settings } from "sigma/settings";
import type { EdgeDisplayData, NodeDisplayData } from "sigma/types";

import type { GraphEdgeAttributes, GraphNodeAttributes } from "./toGraphology";

/** Full-viewport dark canvas — fills the graph window at every breakpoint
 * (absolute inset-0 inside GraphPage's relative shell; NEVER letterboxed). */
export const SIGMA_CANVAS_STYLE: React.CSSProperties = {
  position: "absolute",
  inset: 0,
  background: "#0a0a0a",
};

/** 20 perceptually-distinct dark-theme-safe hues, keyed by a `kind` hash. */
const KIND_PALETTE: readonly string[] = [
  "#e6194b",
  "#3cb44b",
  "#ffe119",
  "#4363d8",
  "#f58231",
  "#911eb4",
  "#42d4f4",
  "#f032e6",
  "#bfef45",
  "#fabed4",
  "#469990",
  "#dcbeff",
  "#9a6324",
  "#fffac8",
  "#800000",
  "#aaffc3",
  "#808000",
  "#ffd8b1",
  "#000075",
  "#a9a9a9",
];

/** Selected node accent; related edges; dimmed (out-of-focus) node/edge greys. */
const SELECTED_COLOR = "#ffffff";
const RELATED_EDGE_COLOR = "#6b7280";
const DIM_NODE_COLOR = "#2f2f2f";
const DIM_EDGE_COLOR = "#1a1a1a";

/** Stable `kind → color` — hash so a new kind gets a deterministic hue with no
 * central registry (YAGNI: a curated legend is a later unit). */
export function kindColor(kind: string): string {
  let h = 0;
  for (let i = 0; i < kind.length; i += 1)
    h = (h * 31 + kind.charCodeAt(i)) | 0;
  return KIND_PALETTE[Math.abs(h) % KIND_PALETTE.length];
}

/**
 * Live per-frame render state the reducers read. `selection`/`hovered` = the
 * FOCUS (highlight self + `related`, dim the rest); `hidden` = folded-away
 * descendants (sigma also drops edges to hidden endpoints — no edge bookkeeping
 * needed). `relatedEdges` = edge KEYS incident to the focus (precomputed once
 * per selection change; reducers get no endpoints, so membership is by key).
 */
export interface RenderState {
  /** Clicked node id, or `null`. */
  selection: string | null;
  /** Selection + its neighbors — everything else dims when a focus is active. */
  related: ReadonlySet<string>;
  /** Edge keys incident to the selection — highlighted; others dim. */
  relatedEdges: ReadonlySet<string>;
  /** Hovered node id (transient pick), or `null`. */
  hovered: string | null;
  /** Folded-away descendant node ids — rendered `hidden`. */
  hidden: ReadonlySet<string>;
}

/** Neutral state = no focus, nothing folded (kind-colored, full opacity). */
export const EMPTY_RENDER_STATE: RenderState = {
  selection: null,
  related: new Set(),
  relatedEdges: new Set(),
  hovered: null,
  hidden: new Set(),
};

/** True iff a focus (selection or hover) is active — the dim/highlight regime. */
function hasFocus(s: RenderState): boolean {
  return s.selection !== null || s.hovered !== null;
}

/**
 * Per-node reducer: fold-hide wins, else kind-color; under a focus, the
 * selection is accented + forced-labelled, its neighbors kept, everything else
 * dimmed + delabelled so the neighborhood reads at a glance.
 *
 * MUST spread `data` first: sigma REPLACES node display data with the reducer's
 * return (it does NOT merge), so dropping the incoming `data` strips the seeded
 * `x`/`y`/`size` → sigma throws "no valid position". `data` carries the render
 * coords at runtime (typed `GraphNodeAttributes` omits them — see seedLayout).
 */
export function reduceNode(
  key: string,
  data: GraphNodeAttributes,
  s: RenderState,
): Partial<NodeDisplayData> {
  const base = { ...data, color: kindColor(data.kind), label: data.label };
  if (s.hidden.has(key)) return { ...base, hidden: true };
  if (!hasFocus(s)) return base;
  if (key === s.selection) {
    return {
      ...base,
      color: SELECTED_COLOR,
      highlighted: true,
      forceLabel: true,
      zIndex: 2,
    };
  }
  if (s.related.has(key) || key === s.hovered) {
    return { ...base, zIndex: 1, forceLabel: key === s.hovered };
  }
  return { ...base, color: DIM_NODE_COLOR, label: "", zIndex: 0 };
}

/**
 * Per-edge reducer: under a focus, edges incident to the selection stay legible
 * and the rest recede; no focus ⇒ the flat dark default edge color. Spreads
 * `data` for the same replace-not-merge reason as {@link reduceNode}.
 */
export function reduceEdge(
  key: string,
  data: GraphEdgeAttributes,
  s: RenderState,
): Partial<EdgeDisplayData> {
  if (!hasFocus(s)) return { ...data, color: DIM_EDGE_COLOR };
  if (s.relatedEdges.has(key))
    return { ...data, color: RELATED_EDGE_COLOR, zIndex: 1 };
  return { ...data, color: DIM_EDGE_COLOR, zIndex: 0 };
}

/**
 * Static sigma frame: WebGL circle nodes + arrow edges, sparse labels (dense
 * labels tank fps at corpus scale), z-index ordering ON (highlight paints over
 * dim). Reducers are NOT set here — GraphCanvas installs the {@link RenderState}-
 * closed reducers via `useSetSettings` so they see live selection/fold state.
 *
 * LOD (FE2f): `hideEdgesOnMove`/`hideLabelsOnMove` drop edge + label draws WHILE
 * the camera is moving, so pan/zoom stays responsive at ~65k under the 2s camera
 * budget (render-phase only — these do NOT touch mount, which FE2f fixes by
 * deferring FA2). NOT a data cap: the full node/edge set repaints the instant the
 * camera settles (§9 NO SILENT CAPS).
 *
 * WHY register `circle` EXPLICITLY (not lean on sigma's default merge): a graph
 * refetch (F1 head-delta) re-creates the Sigma instance AND drives partial
 * `skipIndexation` refreshes from the FA2 worker's attribute-update path; under
 * that path sigma resolves each node against `nodeProgramClasses` by
 * `defaultNodeType` and throws `no suitable program for node type "circle"` if
 * the type is absent — crashing the whole graph window into GraphErrorBoundary
 * (live-proven: DL-29 FC1, poll→refetch re-render). Pinning the program + the
 * default type here makes every (re)construction self-sufficient. `NodeCircleProgram`
 * is authored against `Attributes` (like `EdgeArrowProgram`), which is why this
 * stays `Partial<Settings>` untyped — the reducers re-narrow `data` at the call
 * site (GraphCanvas) instead of parametrizing the program classes.
 */
export function baseSigmaSettings(): Partial<Settings> {
  return {
    defaultNodeType: "circle",
    nodeProgramClasses: { circle: NodeCircleProgram },
    defaultEdgeType: "arrow",
    edgeProgramClasses: { arrow: EdgeArrowProgram },
    labelColor: { color: "#e5e5e5" },
    labelDensity: 0.07, // sparse — corpus-scale label spam tanks fps
    labelRenderedSizeThreshold: 12,
    hideEdgesOnMove: true, // LOD: skip edge draws mid pan/zoom (camera budget)
    hideLabelsOnMove: true, // LOD: skip label draws mid pan/zoom
    defaultNodeColor: "#a9a9a9",
    defaultEdgeColor: DIM_EDGE_COLOR,
    zIndex: true,
  };
}
