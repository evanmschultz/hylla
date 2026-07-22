/**
 * Pure {@link GraphView} → graphology `Graph` builder — the data-model seam
 * between the typed Hylla wire (`hylla_fe_api::GraphView`) and the sigma/FA2
 * renderer (FE1c mounts it). Kept pure + side-effect-free so it unit-tests
 * offline and re-runs idempotently on every `graph_view` refetch.
 *
 * WHY a builder (not raw view in the store): sigma consumes a graphology
 * `Graph`; folding/selection/enrichment styling all read NODE ATTRIBUTES, so
 * the wire→attr projection is decided ONCE here (never re-derived per frame in
 * a reducer). `has_children` → the fold/expand affordance attr; the slim
 * `GraphViewEdge` `edge_family` + `relation_kind` → edge attrs the edge reducer
 * colors by. Consumes the SLIM flat wire (FE2A): `GraphNode` is id/name/kind/
 * has_children/enriched top-level, NOT a `Node` superset — no `core`/`enrichment`.
 */

import Graph from "graphology";

import type { EdgeFamily, GraphView } from "@/lib/hylla";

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
   * (observable, never silent — SPEC §1.1.22). */
  droppedEdges: number;
};

/** The fully-typed graphology model this unit produces. */
export type HyllaGraph = Graph<
  GraphNodeAttributes,
  GraphEdgeAttributes,
  GraphMetaAttributes
>;

/**
 * Builds a directed multigraph from a decl-level {@link GraphView}.
 *
 * Multigraph: parallel edges of different families between the same pair
 * (a `contains` AND a `depends_on`) are both real relationships — collapsing
 * them would lie. Edges whose endpoint node was excluded by the decl-level
 * KIND filter (e.g. a `contains` edge into a filtered `registry.SlotAnchor`)
 * reference a node not in `view.nodes`; those are dropped and COUNTED into the
 * `droppedEdges` graph attribute — never silently swallowed (SPEC §1.1.22).
 */
export function toGraphology(view: GraphView): HyllaGraph {
  const graph: HyllaGraph = new Graph<
    GraphNodeAttributes,
    GraphEdgeAttributes,
    GraphMetaAttributes
  >({
    type: "directed",
    multi: true,
  });

  for (const gn of view.nodes) {
    graph.addNode(gn.id, {
      label: gn.name,
      kind: gn.kind,
      hasChildren: gn.has_children,
      enriched: gn.enriched,
    });
  }

  let droppedEdges = 0;
  for (const edge of view.edges) {
    // Endpoint may have been kind-filtered out of `view.nodes`; adding an edge
    // to a missing node throws in graphology, so guard + count (not silent).
    if (!graph.hasNode(edge.from) || !graph.hasNode(edge.to)) {
      droppedEdges += 1;
      continue;
    }
    graph.addDirectedEdge(edge.from, edge.to, {
      edgeFamily: edge.edge_family,
      relationKind: edge.relation_kind,
    });
  }

  // Observable, not silent: how many edges dangled past the node kind filter.
  graph.setAttribute("droppedEdges", droppedEdges);
  return graph;
}
