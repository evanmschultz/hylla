/**
 * Graph navigation over two sources: JSON rows become a graphology graph;
 * compact columns keep their point and edge order for the renderer.
 *
 * WHY a builder (not raw view in the store): folding/selection/enrichment
 * semantics all read NODE ATTRIBUTES, so the wire→attr projection is decided
 * ONCE here (never re-derived per frame in a reducer) before Cosmos receives
 * its render projection. `has_children` → the fold/expand affordance attr;
 * the slim `GraphViewEdge` `edge_family` + `relation_kind` → edge attrs the
 * edge reducer colors by. Consumes the SLIM flat wire (FE2A): `GraphNode` is
 * id/name/kind/has_children/enriched top-level, NOT a `Node` superset — no
 * `core`/`enrichment`.
 */

import type { EdgeFamily, GraphView } from "@/lib/hylla";
import type { CompactView, GraphSource } from "@/lib/hylla/compactGraph";
import Graph from "graphology";
import { CompactGraphModel } from "./compactModel";

/**
 * Per-node render attributes. A `type` (not `interface`) so it satisfies
 * graphology's `Attributes = {[k: string]: unknown}` structural constraint
 * (interfaces lack the implicit index signature the generic param needs).
 */
export type GraphNodeAttributes = {
  /** Display label — `GraphNode.name`. */
  label: string;
  /** Structural kind (`code.function_item`, …) — the styling/legend key. */
  kind: string;
  /** Fold/expand affordance — mirrors `GraphNode.has_children` (a `contains`
   * edge originates here IN THIS VIEW), so the FE folds without a round trip. */
  hasChildren: boolean;
  /** A grounded summary exists (`GraphNode.enriched`) — enrichment tint. */
  enriched: boolean;
};

/** Per-edge render attributes — the family + dependency verb the reducer reads. */
export type GraphEdgeAttributes = {
  /** Structural family — `GraphViewEdge.edge_family` (`contains`/`depends_on`/…). */
  edgeFamily: EdgeFamily;
  /** Dependency verb; non-null only for `depends_on` — `GraphViewEdge.relation_kind`. */
  relationKind: string | null;
};

/**
 * Graph-level (meta) attributes — graphology's 3rd generic. Typed (not cast at
 * the read site) so `getAttribute("droppedEdges")` is `number`, not `unknown`.
 */
export type GraphMetaAttributes = {
  /** Edges dropped because an endpoint was kind-filtered out of `view.nodes`
   * (observable, never silent). */
  droppedEdges: number;
};

/** Navigation accepts either graph source. Only JSON rows need a mutable graph. */
export type HyllaGraph = JsonGraph | CompactGraphModel;
export type JsonGraph = Graph<
  GraphNodeAttributes,
  GraphEdgeAttributes,
  GraphMetaAttributes
>;

/** Fresh empty directed multigraph — the ONE construction both builders share
 * (multigraph so parallel `contains`+`depends_on` between a pair both survive). */
function emptyGraph(): JsonGraph {
  return new Graph<
    GraphNodeAttributes,
    GraphEdgeAttributes,
    GraphMetaAttributes
  >({
    type: "directed",
    multi: true,
  });
}

/** Project ONE slim wire node → its render attrs. Single-sourced so the sync +
 * chunked builders can NEVER diverge on the attr shape (one edit, both paths). */
function putNode(graph: JsonGraph, gn: GraphView["nodes"][number]): void {
  graph.addNode(gn.id, {
    label: gn.name,
    kind: gn.kind,
    hasChildren: gn.has_children,
    enriched: gn.enriched,
  });
}

/** Add ONE wire edge, or report a drop. An endpoint may have been kind-filtered
 * out of `view.nodes`; adding an edge to a missing node throws in graphology, so
 * guard + COUNT (never silent). Returns 1 if dropped, else 0. */
function putEdge(graph: JsonGraph, edge: GraphView["edges"][number]): 0 | 1 {
  if (!graph.hasNode(edge.from) || !graph.hasNode(edge.to)) return 1;
  graph.addDirectedEdge(edge.from, edge.to, {
    edgeFamily: edge.edge_family,
    relationKind: edge.relation_kind,
  });
  return 0;
}

/**
 * Builds a directed multigraph from a decl-level {@link GraphView} SYNCHRONOUSLY.
 * Kept for unit tests + the small-view path; at corpus scale use
 * {@link buildGraphChunked} (this one blocks the main thread for the whole build).
 *
 * Multigraph: parallel edges of different families between the same pair
 * (a `contains` AND a `depends_on`) are both real relationships — collapsing
 * them would lie. Edges whose endpoint node was excluded by the decl-level KIND
 * filter reference a node not in `view.nodes`; those are dropped and COUNTED into
 * the `droppedEdges` graph attribute — never silently swallowed.
 */
export function toGraphology(view: GraphView): JsonGraph {
  const graph = emptyGraph();
  for (const gn of view.nodes) putNode(graph, gn);
  let droppedEdges = 0;
  for (const edge of view.edges) droppedEdges += putEdge(graph, edge);
  // Observable, not silent: how many edges dangled past the node kind filter.
  graph.setAttribute("droppedEdges", droppedEdges);
  return graph;
}

/** Nodes/edges processed between cooperative yields — {@link buildGraphChunked}.
 * Big enough that per-chunk fixed costs stay amortized, small enough that one
 * chunk's synchronous run stays well under a frame at dogfood-view scale. */
export const BUILD_CHUNK_SIZE = 8192;

/**
 * Hands the event loop back to the browser BETWEEN build chunks so a corpus-scale
 * build never starves the concurrent `graph_head` poll's in-flight body read
 * (transport.ts) nor the render loop. `scheduler.yield()` when shipped (a
 * prioritized continuation, Chromium 129+); else a `MessageChannel` macrotask —
 * NOT `setTimeout(0)`, which HTML clamps to ≥4ms after nesting (would add seconds
 * of pure clamp overhead across a many-chunk build).
 */
function yieldToMain(): Promise<void> {
  const s = (globalThis as { scheduler?: { yield?: () => Promise<void> } })
    .scheduler;
  if (typeof s?.yield === "function") return s.yield();
  return new Promise<void>((resolve) => {
    const ch = new MessageChannel();
    ch.port1.onmessage = () => resolve();
    ch.port2.postMessage(undefined);
  });
}

/**
 * Off-a-single-frame {@link toGraphology}: builds the SAME directed multigraph in
 * {@link BUILD_CHUNK_SIZE} batches separated by a {@link yieldToMain} macrotask,
 * so a ~65k-node dogfood view never blocks the main thread past one chunk.
 *
 * WHY (FE2e historical root cause): the synchronous build froze the thread
 * ~20-30s at dogfood scale → the retired SigmaContainer mount blew the 30s test
 * cap, the first camera move missed its 2s budget, AND the concurrent 2s
 * `graph_head` poll body-read was starved past the transport deadline → a false
 * `malformed JSON` decode → error state → canvas detach. Cosmos still needs the
 * same cooperative build so its projection, first painted camera frame, and
 * poll response can proceed. Yielding keeps ALL of those on the happy path
 * while STILL adding EVERY node/edge — no render/view cap (no silent cap).
 *
 * `signal` cancels a superseded build (a newer view arrived, or a StrictMode
 * throwaway mount was torn down) so a stale graph is never handed back; an
 * aborted build rejects with the signal's `reason`.
 */
export function buildGraphChunked(
  view: GraphView,
  signal?: AbortSignal,
): Promise<JsonGraph>;
export function buildGraphChunked(
  view: CompactView,
  signal?: AbortSignal,
): Promise<CompactGraphModel>;
export function buildGraphChunked(
  view: GraphSource,
  signal?: AbortSignal,
): Promise<HyllaGraph>;
export async function buildGraphChunked(
  view: GraphSource,
  signal?: AbortSignal,
): Promise<HyllaGraph> {
  if ("compact" in view) {
    if (signal?.aborted)
      throw signal.reason ?? new Error("graph build aborted");
    return new CompactGraphModel(view);
  }
  const graph = emptyGraph();
  const { nodes, edges } = view;
  for (let i = 0; i < nodes.length; i += BUILD_CHUNK_SIZE) {
    if (signal?.aborted)
      throw signal.reason ?? new Error("graph build aborted");
    const end = Math.min(i + BUILD_CHUNK_SIZE, nodes.length);
    for (let j = i; j < end; j += 1) putNode(graph, nodes[j]);
    if (end < nodes.length) await yieldToMain();
  }
  let droppedEdges = 0;
  for (let i = 0; i < edges.length; i += BUILD_CHUNK_SIZE) {
    if (signal?.aborted)
      throw signal.reason ?? new Error("graph build aborted");
    const end = Math.min(i + BUILD_CHUNK_SIZE, edges.length);
    for (let j = i; j < end; j += 1) droppedEdges += putEdge(graph, edges[j]);
    if (end < edges.length) await yieldToMain();
  }
  graph.setAttribute("droppedEdges", droppedEdges);
  return graph;
}
