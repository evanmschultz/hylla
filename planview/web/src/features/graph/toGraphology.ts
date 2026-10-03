/**
 * Copied from app/src/features/graph/toGraphology.ts (`toGraphology` and the
 * types; the chunked builder is left out, a plan has about a hundred nodes).
 *
 * Pure {@link GraphView} → graphology `Graph` builder. Graphology remains the
 * semantic authority; the canvas projects this model into Cosmos's index-keyed
 * typed arrays.
 */

import type { EdgeFamily, GraphView } from "@/lib/hylla";
import Graph from "graphology";

/**
 * Per-node render attributes. A `type` (not `interface`) so it satisfies
 * graphology's `Attributes = {[k: string]: unknown}` structural constraint
 * (interfaces lack the implicit index signature the generic param needs).
 */
export type GraphNodeAttributes = {
  /** Display label — `GraphNode.name`. */
  label: string;
  /** Structural kind — the styling/legend key. */
  kind: string;
  /** A `contains` edge originates here in this view. */
  hasChildren: boolean;
  /** Drawn solid when true, faded when false. */
  enriched: boolean;
};

/** Per-edge render attributes — the family + verb the reducer reads. */
export type GraphEdgeAttributes = {
  edgeFamily: EdgeFamily;
  relationKind: string | null;
};

/** Graph-level (meta) attributes. */
export type GraphMetaAttributes = {
  /** Edges dropped because an endpoint was not in `view.nodes`. */
  droppedEdges: number;
};

/** The fully-typed graphology model this unit produces. */
export type HyllaGraph = Graph<
  GraphNodeAttributes,
  GraphEdgeAttributes,
  GraphMetaAttributes
>;

/** Fresh empty directed multigraph (parallel edges of different kinds both survive). */
function emptyGraph(): HyllaGraph {
  return new Graph<
    GraphNodeAttributes,
    GraphEdgeAttributes,
    GraphMetaAttributes
  >({
    type: "directed",
    multi: true,
  });
}

function putNode(graph: HyllaGraph, gn: GraphView["nodes"][number]): void {
  graph.addNode(gn.id, {
    label: gn.name,
    kind: gn.kind,
    hasChildren: gn.has_children,
    enriched: gn.enriched,
  });
}

/** Add ONE wire edge, or report a drop. Returns 1 if dropped, else 0. */
function putEdge(graph: HyllaGraph, edge: GraphView["edges"][number]): 0 | 1 {
  if (!graph.hasNode(edge.from) || !graph.hasNode(edge.to)) return 1;
  graph.addDirectedEdge(edge.from, edge.to, {
    edgeFamily: edge.edge_family,
    relationKind: edge.relation_kind,
  });
  return 0;
}

/**
 * Builds a directed multigraph from a {@link GraphView}. Edges whose endpoint
 * is missing are dropped and COUNTED into `droppedEdges` — never silent.
 */
export function toGraphology(view: GraphView): HyllaGraph {
  const graph = emptyGraph();
  for (const gn of view.nodes) putNode(graph, gn);
  let droppedEdges = 0;
  for (const edge of view.edges) droppedEdges += putEdge(graph, edge);
  graph.setAttribute("droppedEdges", droppedEdges);
  return graph;
}
