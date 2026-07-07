/**
 * GraphView — DTO-driven Solid SFC that renders a directed code graph.
 *
 * Props:
 *   graphData: GraphDTO  — the graph to render (nodes, edges, metadata).
 *
 * Rendering:
 *   - SVG viewBox="0 0 800 500", width:100%/height:auto — scales responsively
 *     at 375px, 768px, and 1280px via CSS alone (no JS layout).
 *   - Nodes: <rect> at node.x/node.y in the viewBox coordinate space,
 *     labelled with node.label via <text>.
 *   - Edges: <line> from source node centre to target node centre with an
 *     arrowhead marker. Source/target are looked up by node.id.
 *   - Windowing indicator: when metadata.returnedNodeCount <
 *     metadata.totalNodeCount (or edges), a status bar renders
 *     "Showing N of M nodes / K of L edges" below the SVG.
 *   - Missing edge endpoints: silently skipped (unknown source/target id).
 *
 * Accessibility:
 *   - <svg role="img" aria-labelledby="graph-view-title graph-view-desc">
 *   - <title> summarises node and edge counts.
 *   - <desc> describes the graph in prose for screen readers.
 *   - Node <g> elements carry aria-label="<label>".
 *   - No interactive nodes in this drop — keyboard handling deferred.
 *
 * CSS tokens from @hylla/stil/src/styles/tokens.css. Component-scoped
 * <style> block only — no inline styles, no CSS-in-JS.
 */

import type { Component } from "solid-js";
import { For, Show } from "solid-js";
import type { GraphDTO, GraphNode } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

interface GraphViewProps {
  /** The graph data to render. Provided by GraphViewLoader or tests. */
  graphData: GraphDTO;
}

// ─── Geometry constants ───────────────────────────────────────────────────────

/** Half-width of a node rectangle in viewBox units. */
const NODE_RX = 60;
/** Half-height of a node rectangle in viewBox units. */
const NODE_RY = 22;

// ─── Helpers ─────────────────────────────────────────────────────────────────

/**
 * nodeMap builds a Map from node id → GraphNode for O(1) edge lookups.
 * Called once per render; stable across reactive updates because graphData
 * is a prop (not a signal) in the current non-interactive drop.
 */
function nodeMap(nodes: ReadonlyArray<GraphNode>): Map<string | number, GraphNode> {
  const m = new Map<string | number, GraphNode>();
  for (const n of nodes) m.set(n.id, n);
  return m;
}

/**
 * edgeLine computes the trimmed start/end points for an edge line so the
 * arrowhead terminates at the node rect boundary rather than inside it.
 */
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

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * GraphView renders a directed code graph from a GraphDTO prop.
 * Mount via GraphViewLoader (which calls loadGraph()) or directly in tests.
 */
const GraphView: Component<GraphViewProps> = (props) => {
  const { graphData } = props;
  const meta = graphData.metadata;

  // Build lookup map once (non-reactive — graphData is a static prop in this drop).
  const lookup = nodeMap(graphData.nodes);

  // Windowing: true when returned counts differ from totals.
  const isNodeWindowed = meta.returnedNodeCount < meta.totalNodeCount;
  const isEdgeWindowed = meta.returnedEdgeCount < meta.totalEdgeCount;
  const isWindowed = isNodeWindowed || isEdgeWindowed;

  const nodeCount = graphData.nodes.length;
  const edgeCount = graphData.edges.length;

  // SVG title + desc text (stable strings for aria-labelledby).
  const titleText = `Hylla code graph — ${nodeCount} node${nodeCount !== 1 ? "s" : ""}, ${edgeCount} edge${edgeCount !== 1 ? "s" : ""}`;
  const descText =
    nodeCount === 0
      ? "The graph is empty — no nodes or edges to display."
      : `A directed graph showing ${nodeCount} code symbol${nodeCount !== 1 ? "s" : ""} and ${edgeCount} relationship${edgeCount !== 1 ? "s" : ""} from the Hylla codebase.`;

  return (
    <>
      {/* Component-scoped styles. All tokens from @hylla/stil. No inline styles. */}
      <style>{`
        .graph-view-container {
          width: 100%;
        }

        .graph-view-svg {
          width: 100%;
          height: auto;
          display: block;
          max-width: 100%;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-3, 8px);
        }

        /* Empty state within the SVG container */
        .graph-view-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 180px;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-3, 8px);
          color: var(--text-secondary, #545862);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        /* Windowing status bar */
        .graph-view-window-bar {
          margin-top: var(--space-2, 0.5rem);
          padding: var(--space-1, 0.25rem) var(--space-3, 0.75rem);
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-2, 6px);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-secondary, #545862);
          line-height: 1.4;
        }

        /* Edge lines */
        .graph-edge-line {
          stroke: var(--text-tertiary, #6e7280);
          stroke-width: 1.5;
          fill: none;
        }

        /* Edge labels */
        .graph-edge-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 10px;
          fill: var(--text-secondary, #545862);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }

        /* Node rect */
        .graph-node-rect {
          fill: var(--bg-chrome, #f9fafd);
          stroke: var(--accent, #dd9f57);
          stroke-width: 1.5;
        }

        /* Node labels */
        .graph-node-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          fill: var(--text-primary, #1c1e28);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }
      `}</style>

      <div class="graph-view-container" data-graph-view>
        <Show
          when={nodeCount > 0}
          fallback={
            <div class="graph-view-empty" role="status" aria-live="polite">
              No graph data to display.
            </div>
          }
        >
          <svg
            class="graph-view-svg"
            viewBox="0 0 800 500"
            preserveAspectRatio="xMidYMid meet"
            role="img"
            aria-labelledby="graph-view-title graph-view-desc"
            xmlns="http://www.w3.org/2000/svg"
          >
            {/* Accessible title + desc — required for role="img" */}
            <title id="graph-view-title">{titleText}</title>
            <desc id="graph-view-desc">{descText}</desc>

            {/* ── Arrowhead marker ────────────────────────────────────── */}
            <defs>
              <marker
                id="graph-arrowhead"
                markerWidth="8"
                markerHeight="6"
                refX="7"
                refY="3"
                orient="auto"
              >
                <polygon
                  points="0 0, 8 3, 0 6"
                  fill="var(--text-tertiary, #6e7280)"
                />
              </marker>
            </defs>

            {/* ── Edges (below nodes) ─────────────────────────────────── */}
            <For each={graphData.edges}>
              {(edge) => {
                const from = lookup.get(edge.source);
                const to = lookup.get(edge.target);
                if (!from || !to) return null;

                const line = edgeLine(from, to);

                return (
                  <g data-edge-id={edge.id}>
                    <line
                      class="graph-edge-line"
                      x1={line.x1}
                      y1={line.y1}
                      x2={line.x2}
                      y2={line.y2}
                      marker-end="url(#graph-arrowhead)"
                    />
                    <Show when={edge.label}>
                      <text
                        class="graph-edge-label"
                        x={line.midX}
                        y={line.midY - 8}
                      >
                        {edge.label}
                      </text>
                    </Show>
                  </g>
                );
              }}
            </For>

            {/* ── Nodes ───────────────────────────────────────────────── */}
            <For each={graphData.nodes}>
              {(node) => (
                <g
                  data-node-id={node.id}
                  aria-label={node.label ?? String(node.id)}
                >
                  <rect
                    class="graph-node-rect"
                    x={node.x - NODE_RX}
                    y={node.y - NODE_RY}
                    width={NODE_RX * 2}
                    height={NODE_RY * 2}
                    rx="6"
                  />
                  <text
                    class="graph-node-label"
                    x={node.x}
                    y={node.y}
                  >
                    {node.label ?? String(node.id)}
                  </text>
                </g>
              )}
            </For>
          </svg>
        </Show>

        {/* ── Windowing status bar ─────────────────────────────────────── */}
        <Show when={isWindowed}>
          <p class="graph-view-window-bar" role="status" aria-live="polite">
            Showing {meta.returnedNodeCount} of {meta.totalNodeCount} nodes
            {isEdgeWindowed
              ? ` / ${meta.returnedEdgeCount} of ${meta.totalEdgeCount} edges`
              : null}
          </p>
        </Show>
      </div>
    </>
  );
};

export default GraphView;
