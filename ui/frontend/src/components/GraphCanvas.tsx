/**
 * GraphCanvas — Interactive SVG graph canvas with node selection and expansion.
 *
 * Props:
 *   graphData: GraphDTO  — initial graph (nodes, edges, metadata).
 *   artifactID: string   — artifact scope for IPC calls.
 *   branch: string       — branch scope for IPC calls.
 *   onSelect: (nodeID: string | null) => void — called when a node is selected.
 *
 * Features:
 *   - Renders nodes and edges from a reactive signal store.
 *   - Colors nodes by kind prefix (code.* / doc.* / concept.* / dep.*).
 *   - Click a node to SELECT it (emits selection via onSelect prop).
 *   - Click a selected node again to EXPAND it (calls loadNeighbors, merges
 *     the returned subgraph into the signal store).
 *   - Keyboard focus + Enter to activate a node (a11y).
 *   - Deterministic grid layout for new nodes from expansion.
 *   - Distinct styling for analogous-to edges (concept killer feature).
 *   - Error state: IPC failure renders [role=alert][data-tone=error].
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createSignal, createMemo, createEffect, For, Show } from "solid-js";
import type { GraphDTO, GraphNode, GraphEdge } from "../lib/graph-data";
import { loadNeighbors } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

export interface GraphCanvasProps {
  /** Initial graph data to render. */
  graphData: GraphDTO;
  /** Artifact scope for IPC expansion calls. */
  artifactID: string;
  /** Branch scope for IPC expansion calls. */
  branch: string;
  /** Called when the selected node changes (null = deselected). */
  onSelect?: (nodeID: string | null) => void;
}

// ─── Kind color map ───────────────────────────────────────────────────────────

/**
 * KIND_COLORS maps a node kind prefix to a fill color token.
 * Prefix is derived from kind.split('.')[0] (e.g. "code", "doc", "concept", "dep").
 * Falls back to --bg-chrome for unknown prefixes.
 */
const KIND_COLORS: Record<string, { fill: string; stroke: string }> = {
  code:    { fill: "var(--bg-chrome, #f9fafd)",     stroke: "var(--accent, #dd9f57)" },
  doc:     { fill: "var(--bg-chrome, #f9fafd)",     stroke: "var(--text-secondary, #545862)" },
  concept: { fill: "var(--accent-soft, rgb(221 159 87 / 0.14))", stroke: "var(--accent-pressed, #d39243)" },
  dep:     { fill: "var(--bg-hover, rgb(221 159 87 / 0.07))", stroke: "var(--text-secondary, #545862)" },
};

/** Returns the fill/stroke tokens for a given node kind string. */
function kindColors(kind?: string): { fill: string; stroke: string } {
  if (!kind) return KIND_COLORS["code"];
  const prefix = kind.split(".")[0] ?? "code";
  return KIND_COLORS[prefix] ?? KIND_COLORS["code"];
}

/**
 * kindColorsDimmed returns a muted fill/stroke for nodes that are unenriched
 * or pending enrichment, so users can visually identify which nodes still
 * need enrichment. Preserves the relative tint of the kind prefix at reduced
 * opacity, analogous to the existing edge/node dimming approach.
 *
 * NOTE: This requires an `enrichmentStatus` field on the graph node DTO.
 * The current `GraphNode` interface does not carry this field — it must be
 * added to the Go backend GraphNodeDTO + the mapRawGraphDTO seam in
 * graph-data.ts before dimming becomes data-driven. This function is defined
 * and ready; callers guard with `isDimmed` which safely returns false until
 * the field is present.
 */
function kindColorsDimmed(kind?: string): { fill: string; stroke: string } {
  if (!kind) return { fill: "var(--bg-chrome, #f9fafd)", stroke: "var(--border-subtle, rgba(0,0,0,0.20))" };
  const prefix = kind.split(".")[0] ?? "code";
  const base = KIND_COLORS[prefix] ?? KIND_COLORS["code"];
  // Dim by blending the base fill with the muted surface at 50%, and fading stroke.
  return {
    fill: `color-mix(in srgb, ${base.fill} 50%, var(--bg-surface, #fcfcfc))`,
    stroke: `color-mix(in srgb, ${base.stroke} 35%, var(--border-subtle, rgba(0,0,0,0.08)))`,
  };
}

// ─── Geometry constants ───────────────────────────────────────────────────────

const NODE_RX = 60;
const NODE_RY = 22;

/** Spacing for expansion-placed new nodes. */
const EXPAND_COL_STEP = 140;
const EXPAND_ROW_STEP = 55;

// ─── Helpers ─────────────────────────────────────────────────────────────────

function buildNodeMap(nodes: ReadonlyArray<GraphNode>): Map<string | number, GraphNode> {
  const m = new Map<string | number, GraphNode>();
  for (const n of nodes) m.set(n.id, n);
  return m;
}

function edgeLine(
  from: GraphNode,
  to: GraphNode,
): { x1: number; y1: number; x2: number; y2: number; midX: number; midY: number } {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const len = Math.sqrt(dx * dx + dy * dy) || 1;
  const ux = dx / len;
  const uy = dy / len;
  return {
    x1: from.x + ux * NODE_RX,
    y1: from.y + uy * NODE_RY,
    x2: to.x - ux * NODE_RX,
    y2: to.y - uy * NODE_RY,
    midX: (from.x + to.x) / 2,
    midY: (from.y + to.y) / 2,
  };
}

/**
 * mergeSubgraph merges newNodes/newEdges into existing arrays, skipping
 * duplicates by id. New nodes are placed in a deterministic grid to the right
 * of the current rightmost node.
 */
function mergeSubgraph(
  existingNodes: GraphNode[],
  existingEdges: GraphEdge[],
  newNodes: GraphNode[],
  newEdges: GraphEdge[],
): { nodes: GraphNode[]; edges: GraphEdge[] } {
  const existingIds = new Set(existingNodes.map((n) => n.id));
  const existingEdgeIds = new Set(existingEdges.map((e) => e.id));

  // Determine rightmost X for placement of incoming nodes.
  const maxX = existingNodes.reduce((mx, n) => Math.max(mx, n.x), 200);
  const startX = maxX + EXPAND_COL_STEP;

  let col = 0;
  let row = 0;
  const placed: GraphNode[] = [];
  for (const n of newNodes) {
    if (existingIds.has(n.id)) continue;
    placed.push({
      ...n,
      x: n.x !== 0 ? n.x : startX + col * EXPAND_COL_STEP,
      y: n.y !== 0 ? n.y : 100 + row * EXPAND_ROW_STEP,
    });
    row++;
    if (row > 7) { row = 0; col++; }
  }

  const addedEdges = newEdges.filter((e) => !existingEdgeIds.has(e.id));

  return {
    nodes: [...existingNodes, ...placed],
    edges: [...existingEdges, ...addedEdges],
  };
}

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * GraphCanvas renders an interactive, expandable, selectable graph in SVG.
 * Mount via graphs.astro with `client:load`.
 */
const GraphCanvas: Component<GraphCanvasProps> = (props) => {
  // ── Signal store ────────────────────────────────────────────────────────────
  const [nodes, setNodes] = createSignal<GraphNode[]>(props.graphData.nodes);
  const [edges, setEdges] = createSignal<GraphEdge[]>(props.graphData.edges);
  const [selectedID, setSelectedID] = createSignal<string | null>(null);
  const [expandError, setExpandError] = createSignal<string | null>(null);
  const [expandingID, setExpandingID] = createSignal<string | null>(null);

  // ── Artifact-switch reset ───────────────────────────────────────────────────
  // When the parent switches artifacts, `props.graphData` changes (it is a
  // reactive prop accessor in SolidJS). Without this effect, the initial
  // createSignal captures only the first value, so expanded neighbors and the
  // old graph persist after an artifact switch.
  //
  // createEffect tracks `props.graphData` reactively (accessing both .nodes
  // and .edges forces tracking). On change, we reset all canvas state: nodes,
  // edges, selection, expansion error, and the currently-expanding node.
  createEffect(() => {
    // Access both branches to track both.
    const nextNodes = props.graphData.nodes;
    const nextEdges = props.graphData.edges;
    setNodes(nextNodes);
    setEdges(nextEdges);
    setSelectedID(null);
    props.onSelect?.(null);
    setExpandError(null);
    setExpandingID(null);
  });

  const nodeMap = createMemo(() => buildNodeMap(nodes()));

  const meta = props.graphData.metadata;
  const isNodeWindowed = meta.returnedNodeCount < meta.totalNodeCount;
  const isEdgeWindowed = meta.returnedEdgeCount < meta.totalEdgeCount;
  const isWindowed = isNodeWindowed || isEdgeWindowed;

  // ── Interaction handlers ────────────────────────────────────────────────────

  /**
   * handleNodeActivate handles click OR keyboard Enter on a node.
   * First activation selects the node; second activation on the same node
   * triggers neighbor expansion via IPC.
   */
  async function handleNodeActivate(nodeID: string): Promise<void> {
    setExpandError(null);
    if (selectedID() === nodeID) {
      // Second activation: expand neighbors.
      setExpandingID(nodeID);
      try {
        const sub = await loadNeighbors(props.artifactID, props.branch, nodeID, "both");
        const merged = mergeSubgraph(nodes(), edges(), sub.nodes, sub.edges);
        setNodes(merged.nodes);
        setEdges(merged.edges);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setExpandError(`Failed to expand neighbors: ${msg}`);
      } finally {
        setExpandingID(null);
      }
    } else {
      // First activation: select.
      setSelectedID(nodeID);
      props.onSelect?.(nodeID);
    }
  }

  function handleNodeDeselect(): void {
    setSelectedID(null);
    props.onSelect?.(null);
  }

  function handleKeyDown(e: KeyboardEvent, nodeID: string): void {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      void handleNodeActivate(nodeID);
    } else if (e.key === "Escape") {
      handleNodeDeselect();
    }
  }

  // ── Accessors ───────────────────────────────────────────────────────────────

  const nodeCount = () => nodes().length;
  const edgeCount = () => edges().length;

  const titleText = () =>
    `Hylla code graph — ${nodeCount()} node${nodeCount() !== 1 ? "s" : ""}, ${edgeCount()} edge${edgeCount() !== 1 ? "s" : ""}`;

  const descText = () =>
    nodeCount() === 0
      ? "The graph is empty — no nodes or edges to display."
      : `A directed graph showing ${nodeCount()} code symbols and ${edgeCount()} relationships. Click a node to select it; click again to expand its neighbors.`;

  // ── Render ──────────────────────────────────────────────────────────────────

  return (
    <>
      <style>{`
        .graph-canvas-container { width: 100%; }

        .graph-canvas-svg {
          width: 100%;
          height: auto;
          display: block;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
        }

        .graph-canvas-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 180px;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
          color: var(--text-secondary, #545862);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        .graph-canvas-window-bar {
          margin-top: var(--space-2, 0.5rem);
          padding: var(--space-1, 0.25rem) var(--space-3, 0.75rem);
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-secondary, #545862);
        }

        .graph-canvas-error {
          margin-top: var(--space-2, 0.5rem);
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        /* Edge lines */
        .graph-edge-line {
          stroke: var(--text-tertiary, #6e7280);
          stroke-width: 1.5;
          fill: none;
        }

        /* Analogous-to edges: dashed + accent color — the concept killer feature */
        .graph-edge-line--analogous {
          stroke: var(--accent-pressed, #d39243);
          stroke-width: 2;
          stroke-dasharray: 6 3;
          fill: none;
        }

        .graph-edge-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 10px;
          fill: var(--text-secondary, #545862);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }

        .graph-node-group {
          cursor: pointer;
          outline: none;
        }

        .graph-node-group:focus-visible rect {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .graph-node-rect {
          stroke-width: 1.5;
          transition: filter 80ms ease, opacity 80ms ease;
        }

        .graph-node-rect--selected {
          stroke-width: 2.5;
          filter: drop-shadow(0 0 4px var(--accent, #dd9f57));
        }

        .graph-node-rect--expanding {
          opacity: 0.6;
        }

        /* Dimmed variant for unenriched/pending-enrichment nodes.
           Applied when node.enrichmentStatus is present and not "enriched".
           Falls back gracefully when the field is absent (no dimming applied). */
        .graph-node-rect--dimmed {
          opacity: 0.45;
        }

        .graph-node-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          fill: var(--text-primary, #1c1e28);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }
      `}</style>

      <div class="graph-canvas-container" data-graph-canvas>
        <Show
          when={nodeCount() > 0}
          fallback={
            <div class="graph-canvas-empty" role="status" aria-live="polite">
              No graph data to display.
            </div>
          }
        >
          <svg
            class="graph-canvas-svg"
            viewBox="0 0 900 560"
            preserveAspectRatio="xMidYMid meet"
            role="application"
            aria-labelledby="graph-canvas-title graph-canvas-desc"
            xmlns="http://www.w3.org/2000/svg"
          >
            <title id="graph-canvas-title">{titleText()}</title>
            <desc id="graph-canvas-desc">{descText()}</desc>

            <defs>
              <marker
                id="graph-canvas-arrow"
                markerWidth="8"
                markerHeight="6"
                refX="7"
                refY="3"
                orient="auto"
              >
                <polygon points="0 0, 8 3, 0 6" fill="var(--text-tertiary, #6e7280)" />
              </marker>
              <marker
                id="graph-canvas-arrow-analogous"
                markerWidth="8"
                markerHeight="6"
                refX="7"
                refY="3"
                orient="auto"
              >
                <polygon points="0 0, 8 3, 0 6" fill="var(--accent-pressed, #d39243)" />
              </marker>
            </defs>

            {/* Edges rendered below nodes */}
            <For each={edges()}>
              {(edge) => {
                const from = nodeMap().get(edge.source);
                const to = nodeMap().get(edge.target);
                if (!from || !to) return null;
                const line = edgeLine(from, to);
                const isAnalogous = edge.label === "analogous-to";
                return (
                  <g data-edge-id={edge.id}>
                    <line
                      class={isAnalogous ? "graph-edge-line--analogous" : "graph-edge-line"}
                      x1={line.x1}
                      y1={line.y1}
                      x2={line.x2}
                      y2={line.y2}
                      marker-end={isAnalogous ? "url(#graph-canvas-arrow-analogous)" : "url(#graph-canvas-arrow)"}
                    />
                    <Show when={edge.label}>
                      <text class="graph-edge-label" x={line.midX} y={line.midY - 8}>
                        {edge.label}
                      </text>
                    </Show>
                  </g>
                );
              }}
            </For>

            {/* Nodes */}
            <For each={nodes()}>
              {(node) => {
                // Enrichment dimming: dim nodes that are not yet "enriched".
                // GraphNode does not currently carry enrichmentStatus — the field
                // must be added to the backend GraphNodeDTO + mapRawGraphDTO seam.
                // Until then, `isDimmed` is always false and we fall through to
                // the normal kindColors path (no visual change; no fabricated data).
                const nodeWithEnrichment = node as GraphNode & { enrichmentStatus?: string };
                const isDimmed = nodeWithEnrichment.enrichmentStatus !== undefined
                  && nodeWithEnrichment.enrichmentStatus !== "enriched";
                const { fill, stroke } = isDimmed ? kindColorsDimmed(node.kind) : kindColors(node.kind);
                const isSelected = () => selectedID() === String(node.id);
                const isExpanding = () => expandingID() === String(node.id);
                const rectClass = () => {
                  const base = isDimmed ? "graph-node-rect graph-node-rect--dimmed" : "graph-node-rect";
                  if (isExpanding()) return `${base} graph-node-rect--expanding`;
                  if (isSelected()) return `${base} graph-node-rect--selected`;
                  return base;
                };
                return (
                  <g
                    class="graph-node-group"
                    data-node-id={node.id}
                    data-node-kind={node.kind}
                    aria-label={`${node.label ?? String(node.id)}${node.kind ? ` (${node.kind})` : ""}`}
                    aria-pressed={isSelected() ? "true" : "false"}
                    tabIndex={0}
                    role="button"
                    onClick={() => void handleNodeActivate(String(node.id))}
                    onKeyDown={(e) => handleKeyDown(e, String(node.id))}
                  >
                    <rect
                      class={rectClass()}
                      style={{ fill, stroke }}
                      x={node.x - NODE_RX}
                      y={node.y - NODE_RY}
                      width={NODE_RX * 2}
                      height={NODE_RY * 2}
                      rx="6"
                    />
                    <text class="graph-node-label" x={node.x} y={node.y}>
                      {node.label ?? String(node.id)}
                    </text>
                  </g>
                );
              }}
            </For>
          </svg>
        </Show>

        <Show when={isWindowed}>
          <p class="graph-canvas-window-bar" role="status" aria-live="polite">
            Showing {meta.returnedNodeCount} of {meta.totalNodeCount} nodes
            {isEdgeWindowed ? ` / ${meta.returnedEdgeCount} of ${meta.totalEdgeCount} edges` : null}
          </p>
        </Show>

        <Show when={expandError()}>
          <div
            class="graph-canvas-error"
            role="alert"
            data-tone="error"
          >
            {expandError()}
          </div>
        </Show>
      </div>
    </>
  );
};

export default GraphCanvas;
