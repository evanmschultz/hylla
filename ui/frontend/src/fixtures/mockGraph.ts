/**
 * mockGraph.ts — deterministic GraphDTO fixtures for tests and the mock seam.
 *
 * Three exports:
 *   normalGraph  — 22 nodes / 28 edges with STABLE ids, x/y coords, full
 *                  GraphMetadata. Includes n1/n2/n3 + e1/e2 so the legacy
 *                  fixture/graph-view.astro Playwright spec continues to pass.
 *   largeGraph   — 160 nodes / 290 edges for cap/LOD coverage tests.
 *   errorGraph   — a DTO that signals a data-fetch failure (empty nodes/edges,
 *                  metadata with zero counts) used by error-state tests.
 *
 * No live imports — this file is only imported by graph-data.ts (loadGraph
 * seam) and by test files. Components MUST NOT import it directly.
 */

import type { GraphDTO, GraphEdge, GraphNode } from "../lib/graph-data";

// ─── viewBox space ────────────────────────────────────────────────────────────
// All coordinates are in an 800×500 viewBox. Nodes are positioned on a rough
// layered grid so the rendered graph looks structured (left-to-right topology).

// ─── normalGraph ─────────────────────────────────────────────────────────────
// 22 nodes arranged in 4 layers. Includes the legacy n1/n2/n3 and e1/e2 ids.

const NORMAL_NODES: ReadonlyArray<GraphNode> = [
  // Layer 0 — entry points
  { id: "n1",  label: "cmd/hylla",            kind: "code.Package",   x: 80,  y: 100 },
  { id: "n2",  label: "internal/core",         kind: "code.Package",   x: 80,  y: 220 },
  { id: "n3",  label: "internal/graph",        kind: "code.Package",   x: 80,  y: 340 },
  { id: "n4",  label: "internal/ingest",       kind: "code.Package",   x: 80,  y: 460 },

  // Layer 1 — adapters
  { id: "n5",  label: "internal/dgraph",       kind: "code.Package",   x: 260, y: 80  },
  { id: "n6",  label: "internal/config",       kind: "code.Package",   x: 260, y: 180 },
  { id: "n7",  label: "internal/storage",      kind: "code.Package",   x: 260, y: 280 },
  { id: "n8",  label: "internal/llm",          kind: "code.Package",   x: 260, y: 380 },
  { id: "n9",  label: "internal/extractor",    kind: "code.Package",   x: 260, y: 460 },

  // Layer 2 — shared types / ports
  { id: "n10", label: "types.ArtifactDTO",     kind: "code.Struct",    x: 460, y: 60  },
  { id: "n11", label: "types.GraphDTO",        kind: "code.Struct",    x: 460, y: 140 },
  { id: "n12", label: "types.IngestResult",    kind: "code.Struct",    x: 460, y: 220 },
  { id: "n13", label: "ports.ArtifactStore",   kind: "code.Interface", x: 460, y: 300 },
  { id: "n14", label: "ports.GraphStore",      kind: "code.Interface", x: 460, y: 380 },
  { id: "n15", label: "ports.LLMClient",       kind: "code.Interface", x: 460, y: 460 },

  // Layer 3 — leaf functions / symbols
  { id: "n16", label: "Ingest()",              kind: "code.Function",  x: 660, y: 80  },
  { id: "n17", label: "Query()",               kind: "code.Function",  x: 660, y: 160 },
  { id: "n18", label: "Extract()",             kind: "code.Function",  x: 660, y: 240 },
  { id: "n19", label: "Store()",               kind: "code.Function",  x: 660, y: 320 },
  { id: "n20", label: "Graph()",               kind: "code.Function",  x: 660, y: 400 },
  { id: "n21", label: "Summarise()",           kind: "code.Function",  x: 660, y: 460 },

  // Extra cross-cutting node
  { id: "n22", label: "cmd/hylla.main()",      kind: "code.Function",  x: 80,  y: 30  },
] as const;

const NORMAL_EDGES: ReadonlyArray<GraphEdge> = [
  // Legacy ids kept for backward-compat with fixture/graph-view pw spec.
  { id: "e1",  source: "n1",  target: "n2",  label: "imports"  },
  { id: "e2",  source: "n2",  target: "n16", label: "calls"    },

  // Layer 0 → adapters
  { id: "e3",  source: "n1",  target: "n5",  label: "uses"     },
  { id: "e4",  source: "n1",  target: "n6",  label: "uses"     },
  { id: "e5",  source: "n2",  target: "n7",  label: "depends"  },
  { id: "e6",  source: "n2",  target: "n8",  label: "depends"  },
  { id: "e7",  source: "n3",  target: "n5",  label: "queries"  },
  { id: "e8",  source: "n4",  target: "n9",  label: "drives"   },
  { id: "e9",  source: "n22", target: "n1",  label: "invokes"  },

  // Adapters → ports
  { id: "e10", source: "n5",  target: "n13", label: "impl"     },
  { id: "e11", source: "n5",  target: "n14", label: "impl"     },
  { id: "e12", source: "n7",  target: "n13", label: "wraps"    },
  { id: "e13", source: "n8",  target: "n15", label: "impl"     },

  // Adapters → types
  { id: "e14", source: "n5",  target: "n11", label: "produces" },
  { id: "e15", source: "n2",  target: "n10", label: "produces" },
  { id: "e16", source: "n4",  target: "n12", label: "returns"  },

  // Ports → leaf functions
  { id: "e17", source: "n13", target: "n19", label: "calls"    },
  { id: "e18", source: "n14", target: "n17", label: "calls"    },
  { id: "e19", source: "n14", target: "n20", label: "calls"    },
  { id: "e20", source: "n15", target: "n21", label: "calls"    },
  { id: "e21", source: "n9",  target: "n18", label: "calls"    },

  // Cross-cutting
  { id: "e22", source: "n3",  target: "n11", label: "returns"  },
  { id: "e23", source: "n6",  target: "n10", label: "reads"    },
  { id: "e24", source: "n16", target: "n12", label: "returns"  },
  { id: "e25", source: "n2",  target: "n16", label: "schedules"},
  { id: "e26", source: "n1",  target: "n3",  label: "imports"  },
  { id: "e27", source: "n1",  target: "n4",  label: "imports"  },
  { id: "e28", source: "n17", target: "n11", label: "returns"  },
] as const;

/**
 * normalGraph — 22-node representative graph.
 * Metadata reports the full counts equal to returned counts (no windowing).
 */
export const normalGraph: GraphDTO = {
  nodes: NORMAL_NODES as GraphNode[],
  edges: NORMAL_EDGES as GraphEdge[],
  metadata: {
    totalNodeCount: 22,
    totalEdgeCount: 28,
    returnedNodeCount: 22,
    returnedEdgeCount: 28,
    windowSize: 40,
    pageNumber: 0,
    maxRenderedNodes: 80,
    maxRenderedEdges: 140,
  },
};

// ─── largeGraph ──────────────────────────────────────────────────────────────
// 160 nodes / 290 edges: exceeds default maxRenderedNodes (80) + maxRenderedEdges (140).
// Metadata signals caps so GraphView can show the "N of M" windowed indicator.

function buildLargeGraph(): GraphDTO {
  const nodes: GraphNode[] = [];
  const edges: GraphEdge[] = [];

  const COLS = 10;
  const ROWS = 16;
  const COL_STEP = 72;
  const ROW_STEP = 30;

  for (let r = 0; r < ROWS; r++) {
    for (let c = 0; c < COLS; c++) {
      const idx = r * COLS + c;
      nodes.push({
        id: `lg-n${idx}`,
        label: `sym-${r}-${c}`,
        x: 20 + c * COL_STEP,
        y: 20 + r * ROW_STEP,
      });
    }
  }

  // Forward edges within each row.
  for (let r = 0; r < ROWS; r++) {
    for (let c = 0; c < COLS - 1; c++) {
      const src = r * COLS + c;
      const tgt = r * COLS + c + 1;
      edges.push({
        id: `lg-e-h-${r}-${c}`,
        source: `lg-n${src}`,
        target: `lg-n${tgt}`,
        label: "next",
      });
    }
  }

  // Downward edges connecting rows.
  for (let r = 0; r < ROWS - 1; r++) {
    for (let c = 0; c < COLS; c++) {
      const src = r * COLS + c;
      const tgt = (r + 1) * COLS + c;
      edges.push({
        id: `lg-e-v-${r}-${c}`,
        source: `lg-n${src}`,
        target: `lg-n${tgt}`,
        label: "uses",
      });
    }
  }

  // Diagonal cross-edges for density.
  for (let r = 0; r < ROWS - 1; r++) {
    for (let c = 0; c < COLS - 1; c++) {
      const src = r * COLS + c;
      const tgt = (r + 1) * COLS + (c + 1);
      edges.push({
        id: `lg-e-d-${r}-${c}`,
        source: `lg-n${src}`,
        target: `lg-n${tgt}`,
        label: "refs",
      });
    }
  }

  const totalNodes = nodes.length;       // 160
  const totalEdges = edges.length;       // 429
  const MAX_NODES = 80;
  const MAX_EDGES = 140;

  const cappedNodes = nodes.slice(0, MAX_NODES);
  // Only include edges whose BOTH endpoints are within the capped node set.
  // This matches the real-backend contract: a windowed response never returns
  // edges whose source/target isn't in the returned nodes slice.
  const cappedNodeIds = new Set(cappedNodes.map((n) => n.id));
  const eligibleEdges = edges.filter(
    (e) => cappedNodeIds.has(e.source) && cappedNodeIds.has(e.target),
  );
  // Further limit to MAX_EDGES to simulate the edge-cap.
  const cappedEdges = eligibleEdges.slice(0, MAX_EDGES);

  return {
    nodes: cappedNodes,
    edges: cappedEdges,
    metadata: {
      totalNodeCount: totalNodes,
      totalEdgeCount: totalEdges,
      returnedNodeCount: MAX_NODES,
      returnedEdgeCount: cappedEdges.length,
      windowSize: 80,
      pageNumber: 0,
      maxRenderedNodes: MAX_NODES,
      maxRenderedEdges: MAX_EDGES,
    },
  };
}

/**
 * largeGraph — 160-total-node / 290+-edge fixture for cap + LOD tests.
 * Metadata: totalNodeCount=160, returnedNodeCount=80 (capped).
 */
export const largeGraph: GraphDTO = buildLargeGraph();

// ─── errorGraph ──────────────────────────────────────────────────────────────
// Represents a failed or empty data fetch. Consumers treat zero-length
// nodes+edges with zero total counts as an error/empty state.

/**
 * errorGraph — zero-node / zero-edge DTO representing a fetch failure.
 * Used by error-state test scenarios.
 */
export const errorGraph: GraphDTO = {
  nodes: [],
  edges: [],
  metadata: {
    totalNodeCount: 0,
    totalEdgeCount: 0,
    returnedNodeCount: 0,
    returnedEdgeCount: 0,
    windowSize: 0,
    pageNumber: 0,
    maxRenderedNodes: 80,
    maxRenderedEdges: 140,
  },
};

// ─── mockConceptGraph ────────────────────────────────────────────────────────
// 3 concept nodes + 2 analogous-to edges. Used by loadConcepts() fallback and
// ConceptView.vitest.tsx tests.

/**
 * mockConceptGraph — small concept-only subgraph for testing ConceptView.
 * Concept nodes have kind "concept.Concept"; edges have label "analogous-to".
 */
export const mockConceptGraph: GraphDTO = {
  nodes: [
    { id: "c1", label: "Ingest Pipeline", kind: "concept.Concept", summary: "Coordinates artifact ingestion", x: 200, y: 150 },
    { id: "c2", label: "Graph Store",     kind: "concept.Concept", summary: "Persists the code graph",       x: 400, y: 150 },
    { id: "c3", label: "LLM Summarizer",  kind: "concept.Concept", summary: "Generates node summaries",      x: 600, y: 150 },
  ],
  edges: [
    { id: "ca1", source: "c1", target: "c2", label: "analogous-to" },
    { id: "ca2", source: "c2", target: "c3", label: "analogous-to" },
  ],
  metadata: {
    totalNodeCount: 3,
    totalEdgeCount: 2,
    returnedNodeCount: 3,
    returnedEdgeCount: 2,
  },
};
