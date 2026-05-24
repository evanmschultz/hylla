/**
 * GraphView — pure Solid SFC that renders a deterministic mock code graph.
 *
 * This is a stub component for milestone drop_015. It renders static SVG
 * with mock node/edge data only — no Wails IPC, no service layer, no data
 * fetching, no canvas measurement, no WebGL.
 *
 * Responsiveness is CSS/SVG only:
 *   - `viewBox="0 0 800 500"` establishes the internal coordinate space.
 *   - `width: 100%; height: auto` on the <svg> makes it scale with its
 *     container without any JS layout calculation.
 *   - `preserveAspectRatio="xMidYMid meet"` keeps the graph centred and
 *     proportional at all viewport widths (375px, 768px, 1280px).
 *
 * Accessibility:
 *   - `role="img"` marks the SVG as an atomic image for assistive tech.
 *   - `aria-labelledby` points at an embedded <title> + <desc> pair that
 *     describe the graph content in plain language.
 *   - Node labels are SVG <text> elements — they are in the accessibility
 *     tree and visible at all sizes.
 *   - No interactive nodes in this stub, so no keyboard handling is needed.
 *     If selection is added in a future drop, nodes must use
 *     `<g role="button" tabindex="0">` or a sibling button list outside the SVG.
 *
 * CSS tokens from @hylla/stil/src/styles/tokens.css are used for colour and
 * spacing. The component carries its own <style> block for scoped CSS-custom-
 * property usage.
 */

import type { Component } from "solid-js";
import { For } from "solid-js";

// ─── Mock data ───────────────────────────────────────────────────────────────
// Coordinates are in the 800×500 viewBox space. Fixed positions guarantee
// deterministic snapshot output — no force-layout, no randomness.

interface MockNode {
  readonly id: string;
  readonly label: string;
  readonly kind: "package" | "function" | "type";
  /** Centre X in viewBox units. */
  readonly cx: number;
  /** Centre Y in viewBox units. */
  readonly cy: number;
}

interface MockEdge {
  readonly id: string;
  readonly from: string;
  readonly to: string;
  readonly label: string;
}

const MOCK_NODES: ReadonlyArray<MockNode> = [
  { id: "n1", label: "cmd/hylla", kind: "package", cx: 200, cy: 120 },
  { id: "n2", label: "internal/core", kind: "package", cx: 500, cy: 120 },
  { id: "n3", label: "Ingest()", kind: "function", cx: 500, cy: 340 },
] as const;

const MOCK_EDGES: ReadonlyArray<MockEdge> = [
  { id: "e1", from: "n1", to: "n2", label: "imports" },
  { id: "e2", from: "n2", to: "n3", label: "calls" },
] as const;

// ─── Lookup helpers ───────────────────────────────────────────────────────────

function nodeById(id: string): MockNode | undefined {
  return MOCK_NODES.find((n) => n.id === id);
}

/**
 * Returns the midpoint of the edge line for label placement.
 * Returned in viewBox coordinate space.
 */
function edgeMidpoint(
  from: MockNode,
  to: MockNode,
): { readonly x: number; readonly y: number } {
  return {
    x: (from.cx + to.cx) / 2,
    y: (from.cy + to.cy) / 2,
  };
}

// ─── Node radius / geometry ───────────────────────────────────────────────────

const NODE_RX = 60; // half-width of node rect
const NODE_RY = 22; // half-height of node rect

// ─── Component ───────────────────────────────────────────────────────────────

const GraphView: Component = () => {
  return (
    <>
      {/* Component-scoped styles. CSS custom properties come from @hylla/stil tokens.
          No inline styles; no JS layout. The SVG scales via viewBox + CSS. */}
      <style>{`
        .graph-view-container {
          width: 100%;
          /* Give the container an explicit block dimension so container queries
             can be added later without a JS observer. No explicit height needed —
             the SVG's natural aspect ratio (800:500 = 8:5) determines height. */
        }

        .graph-view-svg {
          width: 100%;
          height: auto;
          display: block;
          /* Ensure the SVG never overflows its column at 375px. */
          max-width: 100%;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-3, 8px);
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
          font-size: 11px;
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
          rx: 6px;
        }

        .graph-node-rect--package {
          fill: var(--accent-soft, rgba(221, 159, 87, 0.14));
        }

        .graph-node-rect--function {
          fill: var(--bg-surface, #fcfcfc);
        }

        .graph-node-rect--type {
          fill: var(--bg-chrome, #f9fafd);
        }

        /* Node labels */
        .graph-node-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 13px;
          fill: var(--text-primary, #1c1e28);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }

        /* Kind badge (small text below the main label) */
        .graph-node-kind {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: 9px;
          fill: var(--text-tertiary, #6e7280);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
          letter-spacing: var(--tracking-wide, 0.02em);
          text-transform: uppercase;
        }
      `}</style>

      <div class="graph-view-container" data-graph-view>
        <svg
          class="graph-view-svg"
          viewBox="0 0 800 500"
          preserveAspectRatio="xMidYMid meet"
          role="img"
          aria-labelledby="graph-view-title graph-view-desc"
          xmlns="http://www.w3.org/2000/svg"
        >
          {/* Accessible title + description — required for role="img" */}
          <title id="graph-view-title">Hylla code graph — mock preview</title>
          <desc id="graph-view-desc">
            A directed graph showing three example nodes: cmd/hylla (package),
            internal/core (package), and Ingest() (function), connected by two
            edges: cmd/hylla imports internal/core, and internal/core calls
            Ingest().
          </desc>

          {/* ── Arrowhead marker ────────────────────────────────────────── */}
          <defs>
            <marker
              id="arrowhead"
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

          {/* ── Edges (render below nodes so lines are behind rects) ────── */}
          <For each={MOCK_EDGES}>
            {(edge) => {
              const from = nodeById(edge.from);
              const to = nodeById(edge.to);
              if (!from || !to) return null;

              // Terminate the line at the node rect boundary rather than
              // at the centre, so the arrowhead doesn't disappear behind
              // the rect. Simple vertical offset by NODE_RY for edges that
              // are mostly vertical, otherwise horizontal by NODE_RX.
              const dx = to.cx - from.cx;
              const dy = to.cy - from.cy;
              const len = Math.sqrt(dx * dx + dy * dy) || 1;
              const ux = dx / len;
              const uy = dy / len;

              const x1 = from.cx + ux * NODE_RX;
              const y1 = from.cy + uy * NODE_RY;
              const x2 = to.cx - ux * NODE_RX;
              const y2 = to.cy - uy * NODE_RY;

              const mid = edgeMidpoint(from, to);

              return (
                <g data-edge-id={edge.id}>
                  <line
                    class="graph-edge-line"
                    x1={x1}
                    y1={y1}
                    x2={x2}
                    y2={y2}
                    marker-end="url(#arrowhead)"
                  />
                  <text
                    class="graph-edge-label"
                    x={mid.x}
                    y={mid.y - 10}
                  >
                    {edge.label}
                  </text>
                </g>
              );
            }}
          </For>

          {/* ── Nodes ────────────────────────────────────────────────────── */}
          <For each={MOCK_NODES}>
            {(node) => (
              <g data-node-id={node.id} aria-label={`${node.kind}: ${node.label}`}>
                <rect
                  class={`graph-node-rect graph-node-rect--${node.kind}`}
                  x={node.cx - NODE_RX}
                  y={node.cy - NODE_RY}
                  width={NODE_RX * 2}
                  height={NODE_RY * 2}
                  rx="6"
                />
                <text
                  class="graph-node-label"
                  x={node.cx}
                  y={node.cy - 4}
                >
                  {node.label}
                </text>
                <text
                  class="graph-node-kind"
                  x={node.cx}
                  y={node.cy + 11}
                >
                  {node.kind}
                </text>
              </g>
            )}
          </For>
        </svg>
      </div>
    </>
  );
};

export default GraphView;
