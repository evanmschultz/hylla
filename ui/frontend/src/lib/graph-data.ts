/**
 * Provisional graph data transfer object and type cluster.
 *
 * This module defines the thin seam between graph data-sources (mock or live)
 * and graph consumers (rendering, navigation, limiting, route hydration).
 *
 * Types: GraphNode, GraphEdge, GraphMetadata, GraphDTO (declarative shape).
 * Loader: loadGraph() — the single swap seam. Returns mock data now; swap to
 *   `window.go.main.App.Graph*(...)` in a future drop without touching consumers.
 */

/**
 * A graph node with stable identity and deterministic coordinates.
 * Used by renderers, navigation, and limiting.
 */
export interface GraphNode {
  /** Stable unique identifier (string or number) for this node. */
  id: string | number;
  /** Optional display label. */
  label?: string;
  /** SVG x-coordinate (deterministic, not force-layout). */
  x: number;
  /** SVG y-coordinate (deterministic, not force-layout). */
  y: number;
}

/**
 * A graph edge connecting two nodes.
 * Used by renderers and limiting.
 */
export interface GraphEdge {
  /** Stable unique identifier (string or number) for this edge. */
  id: string | number;
  /** Source node id (must exist in nodes array). */
  source: string | number;
  /** Target node id (must exist in nodes array). */
  target: string | number;
  /** Optional display label. */
  label?: string;
}

/**
 * Cap, window, and level-of-detail metadata for a returned graph view.
 * Used by limiting and rendering to enforce pagination, node/edge caps,
 * and LOD behavior.
 */
export interface GraphMetadata {
  /** Total number of nodes in the full graph (before capping). */
  totalNodeCount: number;
  /** Total number of edges in the full graph (before capping). */
  totalEdgeCount: number;
  /** Number of nodes returned in this view (after capping). */
  returnedNodeCount: number;
  /** Number of edges returned in this view (after capping). */
  returnedEdgeCount: number;
  /** Page/window size (how many nodes per page). Optional; defaults to 40. */
  windowSize?: number;
  /** Current page/window number (0-indexed). Optional; defaults to 0. */
  pageNumber?: number;
  /** Maximum nodes to render before applying LOD. Optional; defaults to 80. */
  maxRenderedNodes?: number;
  /** Maximum edges to render before applying LOD. Optional; defaults to 140. */
  maxRenderedEdges?: number;
}

/**
 * Provisional graph DTO: the complete data-source seam shape.
 * This is the single import point for graph consumers (mock or live).
 * A data-source loader function returns this shape; renderers, navigation,
 * and limiting consume it directly.
 */
export interface GraphDTO {
  /** Array of nodes in this view. */
  nodes: GraphNode[];
  /** Array of edges in this view. */
  edges: GraphEdge[];
  /** Metadata about cap, window, and LOD state. */
  metadata: GraphMetadata;
}

/**
 * loadGraph — the single swap seam between mock and live data.
 *
 * Current behaviour: resolves with the deterministic `normalGraph` mock.
 * Future: swap the body to `window.go.main.App.Graph*(...)` without touching
 * any consumer (GraphViewLoader, graphs.astro, tests).
 *
 * Import contract: this function is browser-safe. It does NOT reference
 * `window` or any Wails binding — those land in the live swap.
 */
export async function loadGraph(): Promise<GraphDTO> {
  // Lazy import keeps the fixture module out of the main bundle when
  // loadGraph is replaced by the live Wails binding in a future drop.
  const { normalGraph } = await import("../fixtures/mockGraph");
  return normalGraph;
}
