/**
 * Provisional graph data transfer object and type cluster.
 *
 * This module defines the thin seam between graph data-sources (mock or live)
 * and graph consumers (rendering, navigation, limiting, route hydration).
 *
 * Types: GraphNode, GraphEdge, GraphMetadata, GraphDTO (declarative shape).
 *   NodeDetailResult, ArtifactSummary, DriftFinding -- for panels and picker.
 * Loaders: loadGraph(), loadNeighbors(), loadNodeDetail(), loadArtifacts(),
 *   loadConcepts(), loadDrift(), loadNodePageImage()
 *   -- all call live Wails bindings when available, else return stubs.
 */

/**
 * A graph node with stable identity, deterministic coordinates, and kind metadata.
 * Used by renderers, navigation, and limiting.
 */
export interface GraphNode {
  /** Stable unique identifier (string or number) for this node. */
  id: string | number;
  /** Optional display label. */
  label?: string;
  /** Node-kind discriminant (e.g. "code.Interface", "concept.Concept"). */
  kind?: string;
  /** LLM-generated or structurally-derived node summary. */
  summary?: string;
  /** Enrichment lifecycle status ("enriched", "enrichment_ineligible", or empty/pending). Drives canvas dimming of not-yet-enriched nodes. */
  enrichmentStatus?: string;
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
 * NodeDetailResult is the full detail for a selected graph node.
 * Maps directly from NodeDetailDTO (wails.d.ts).
 */
export interface NodeDetailResult {
  id: string;
  kind: string;
  summary: string;
  content: string;
  docstring: string;
  provenance: string;
  /** Enrichment lifecycle status: "enriched" | "enrichment_ineligible" | "". */
  enrichmentStatus?: string;
  conceptSlug?: string;
  conceptDomain?: string;
}

/**
 * DriftFinding is the FE type for a single manifest-vs-lock dependency drift
 * finding. Maps directly from DriftFindingDTO (wails.d.ts).
 *
 * kind: "version-mismatch" | "missing-lock" | "orphan-lock"
 */
export interface DriftFinding {
  /** Canonical module path or package name (e.g. "github.com/foo/bar"). */
  module: string;
  /** Package ecosystem (e.g. "go", "npm"). */
  ecosystem: string;
  /** Version seen on the manifest surface; empty when absent from manifest. */
  manifestVersion: string;
  /** Version seen on the lock surface; empty when absent from lockfile. */
  lockVersion: string;
  /** Discrepancy kind: "version-mismatch" | "missing-lock" | "orphan-lock". */
  kind: string;
}

/**
 * ArtifactSummary is the brief listing entry for the artifact picker.
 * Maps directly from ArtifactSummaryDTO (wails.d.ts).
 */
export interface ArtifactSummary {
  artifactID: string;
  branch: string;
  sourceURL: string;
  description: string;
}

/**
 * DEFAULT_ARTIFACT_ID is the artifact id used by loadGraph() when no artifact
 * prop is passed. Matches the seeded-ref contract in ui/main.go newStorage().
 */
export const DEFAULT_ARTIFACT_ID = "github.com/evanmschultz/hylla";

/**
 * DEFAULT_BRANCH is the branch used by loadGraph() when no branch prop is
 * passed. Matches the seeded-ref contract in ui/main.go newStorage().
 */
export const DEFAULT_BRANCH = "polyglot-foundation";

/**
 * isWailsAvailable returns true when the Wails IPC bridge is present in the
 * current runtime environment. Returns false during SSR, in Vitest, or when
 * running against the bare Astro dev server without the Wails host.
 *
 * SSR-safe: never throws; checks typeof window before property access.
 */
export function isWailsAvailable(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.go?.main?.App?.GraphForArtifact === "function"
  );
}

/**
 * loadGraph -- the single swap seam between mock and live data.
 *
 * When the Wails IPC binding window.go.main.App.GraphForArtifact is
 * available (live Wails host via `mage uiDev` or production build), calls it
 * with the supplied artifactID and branch and maps the response to GraphDTO.
 *
 * Falls back to the deterministic normalGraph mock fixture when the binding
 * is absent -- covering SSR, Vitest unit tests, and the bare Astro dev server.
 *
 * The single-seam contract: all consumers (GraphViewLoader, graphs.astro,
 * tests) import and call loadGraph() only; they never import the binding or
 * the fixture directly.
 *
 * @param artifactID - artifact id passed to GraphForArtifact. Defaults to
 *   DEFAULT_ARTIFACT_ID when omitted.
 * @param branch - branch passed to GraphForArtifact. Defaults to
 *   DEFAULT_BRANCH when omitted.
 */
export async function loadGraph(
  artifactID: string = DEFAULT_ARTIFACT_ID,
  branch: string = DEFAULT_BRANCH,
): Promise<GraphDTO> {
  if (isWailsAvailable()) {
    // Live path: call the Wails binding. The binding marshals Go GraphDTO to
    // JSON; field names match the GraphDTO interface (id, label, x, y, etc.)
    // via the json tags in ui/types.go GraphNodeDTO / GraphEdgeDTO.
    // Wails v2 IPC forwards JS args positionally: arg1=context, arg2=artifactID,
    // arg3=branch. Pass undefined for the context slot (mirrors the GetArtifact
    // calling convention in ArtifactLiveRow.tsx: GetArtifact(undefined as any, ref)).
    const raw = await window.go.main.App.GraphForArtifact(undefined, artifactID, branch);
    return mapRawGraphDTO(raw);
  }

  // Fallback path: lazy import keeps the fixture out of the production bundle
  // when the live path is taken. Callers that stub window.go in Vitest bypass
  // this branch via isWailsAvailable() returning true.
  const { normalGraph } = await import("../fixtures/mockGraph");
  return normalGraph;
}

// ─── Internal mapping helper ─────────────────────────────────────────────────

/**
 * mapRawGraphDTO normalises a raw Wails response (GraphDTOWails) to GraphDTO.
 * Handles optional fields gracefully; always returns a valid GraphDTO.
 * Internal: not exported — callers use the loader functions.
 */
function mapRawGraphDTO(raw: {
  nodes?: Array<{ id: string; label?: string; kind?: string; summary?: string; enrichmentStatus?: string; x: number; y: number }>;
  edges?: Array<{ id: string; source: string; target: string; label?: string }>;
  metadata?: { totalNodeCount: number; totalEdgeCount: number; returnedNodeCount: number; returnedEdgeCount: number };
}): GraphDTO {
  return {
    nodes: (raw.nodes ?? []).map((n) => ({
      id: n.id,
      label: n.label,
      kind: n.kind,
      summary: n.summary,
      enrichmentStatus: n.enrichmentStatus,
      x: n.x,
      y: n.y,
    })),
    edges: (raw.edges ?? []).map((e) => ({
      id: e.id,
      source: e.source,
      target: e.target,
      label: e.label,
    })),
    metadata: {
      totalNodeCount: raw.metadata?.totalNodeCount ?? 0,
      totalEdgeCount: raw.metadata?.totalEdgeCount ?? 0,
      returnedNodeCount: raw.metadata?.returnedNodeCount ?? 0,
      returnedEdgeCount: raw.metadata?.returnedEdgeCount ?? 0,
    },
  };
}

// ─── Additional loaders ──────────────────────────────────────────────────────

/**
 * loadNeighbors loads the neighbor subgraph of a single node.
 *
 * Calls window.go.main.App.Neighbors when Wails is available.
 * Falls back to a small stub subgraph (the same node with no neighbors)
 * when the bridge is absent.
 *
 * @param artifactID - artifact scope.
 * @param branch - branch scope.
 * @param nodeID - the node whose neighbors to expand.
 * @param direction - "out" | "in" | "both" (defaults to "both").
 */
export async function loadNeighbors(
  artifactID: string,
  branch: string,
  nodeID: string,
  direction: "out" | "in" | "both" = "both",
): Promise<GraphDTO> {
  if (isWailsAvailable()) {
    const raw = await window.go.main.App.Neighbors(undefined, artifactID, branch, nodeID, direction);
    return mapRawGraphDTO(raw);
  }
  // Stub: empty subgraph (no neighbors in mock context).
  return {
    nodes: [],
    edges: [],
    metadata: { totalNodeCount: 0, totalEdgeCount: 0, returnedNodeCount: 0, returnedEdgeCount: 0 },
  };
}

/**
 * loadNodeDetail loads the full detail for a single node.
 *
 * Calls window.go.main.App.NodeDetail when Wails is available.
 * Returns a stub NodeDetailResult when the bridge is absent.
 *
 * @param artifactID - artifact scope.
 * @param branch - branch scope.
 * @param nodeID - the node to fetch detail for.
 */
export async function loadNodeDetail(
  artifactID: string,
  branch: string,
  nodeID: string,
): Promise<NodeDetailResult> {
  if (isWailsAvailable()) {
    const raw = await window.go.main.App.NodeDetail(undefined, artifactID, branch, nodeID);
    return {
      id: raw.id,
      kind: raw.kind,
      summary: raw.summary,
      content: raw.content,
      docstring: raw.docstring,
      provenance: raw.provenance,
      enrichmentStatus: raw.enrichmentStatus,
      conceptSlug: raw.conceptSlug,
      conceptDomain: raw.conceptDomain,
    };
  }
  // Stub: minimal detail for mock context.
  return {
    id: nodeID,
    kind: "code.Unknown",
    summary: "No detail available in mock context.",
    content: "",
    docstring: "",
    provenance: "",
  };
}

/**
 * loadArtifacts lists all ingested artifacts.
 *
 * Calls window.go.main.App.ListArtifacts when Wails is available.
 * Returns a single stub entry when the bridge is absent.
 */
export async function loadArtifacts(): Promise<ArtifactSummary[]> {
  if (isWailsAvailable()) {
    const raw = await window.go.main.App.ListArtifacts(undefined);
    return raw.map((a) => ({
      artifactID: a.artifactID,
      branch: a.branch,
      sourceURL: a.sourceURL,
      description: a.description,
    }));
  }
  // Stub: single seeded artifact.
  return [
    {
      artifactID: DEFAULT_ARTIFACT_ID,
      branch: DEFAULT_BRANCH,
      sourceURL: "https://github.com/evanmschultz/hylla",
      description: "Hylla — polyglot code graph (stub)",
    },
  ];
}

/**
 * loadConcepts loads the concept subgraph for an artifact.
 *
 * The concept view renders concept.* nodes and analogous-to edges, which is
 * the killer feature of the Hylla graph explorer. Calls
 * window.go.main.App.ConceptsForArtifact when Wails is available, else
 * returns the normalGraph mock filtered to concept.* nodes.
 *
 * @param artifactID - artifact scope.
 * @param branch - branch scope.
 */
export async function loadConcepts(
  artifactID: string = DEFAULT_ARTIFACT_ID,
  branch: string = DEFAULT_BRANCH,
): Promise<GraphDTO> {
  if (isWailsAvailable()) {
    const raw = await window.go.main.App.ConceptsForArtifact(undefined, artifactID, branch);
    return mapRawGraphDTO(raw);
  }
  // Stub: small concept subgraph for mock context.
  const { mockConceptGraph } = await import("../fixtures/mockGraph");
  return mockConceptGraph;
}

/**
 * loadDrift loads manifest-vs-lock dependency drift findings for an artifact.
 *
 * Calls window.go.main.App.DriftForArtifact when Wails is available. The
 * backend returns [] when the storage adapter does not implement DriftChecker
 * (graceful degradation). Returns an empty array stub when the bridge is absent.
 *
 * This is the cross-surface vuln JOIN: findings are only visible when joining
 * manifest dep nodes against lock dep nodes — invisible to per-surface analysis.
 *
 * @param artifactID - artifact scope.
 * @param branch - branch scope.
 */
export async function loadDrift(
  artifactID: string,
  branch: string,
): Promise<DriftFinding[]> {
  if (isWailsAvailable()) {
    const raw = await window.go.main.App.DriftForArtifact(undefined, artifactID, branch);
    return raw.map((f) => ({
      module: f.module,
      ecosystem: f.ecosystem,
      manifestVersion: f.manifestVersion,
      lockVersion: f.lockVersion,
      kind: f.kind,
    }));
  }
  // Stub: no findings in mock context — graceful empty state.
  return [];
}

/**
 * loadNodePageImage fetches the lossless rendered page image for a doc.Page
 * node, returned as a base64 data-URI string by the Go binding.
 *
 * Calls window.go.main.App.NodePageImage when Wails is available. Returns ""
 * when the binding is unavailable, when the node is not a doc.Page node, or
 * when the backend BlobStore is not wired — the caller should treat "" as
 * "no image available" and show a placeholder.
 *
 * @param artifactID - artifact scope.
 * @param branch - branch scope.
 * @param nodeID - the doc.Page node to fetch the page image for.
 */
export async function loadNodePageImage(
  artifactID: string,
  branch: string,
  nodeID: string,
): Promise<string> {
  if (isWailsAvailable()) {
    return window.go.main.App.NodePageImage(undefined, artifactID, branch, nodeID);
  }
  // Stub: no image in mock context.
  return "";
}
