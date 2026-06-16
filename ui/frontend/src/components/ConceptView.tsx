/**
 * ConceptView — toggle section showing concept nodes and analogous-to edges.
 *
 * This is the killer feature: concept.* nodes are cross-cutting semantic
 * clusters linked to related code nodes via analogous-to edges, letting the
 * user see structural / semantic analogies in the codebase at a glance.
 *
 * Props:
 *   artifactID: string — artifact scope.
 *   branch: string     — branch scope.
 *
 * Behaviour:
 *   - Toggle button shows/hides the concept graph section.
 *   - When open, calls loadConcepts(artifactID, branch) once (SSR-safe).
 *   - Renders a mini SVG of concept.* nodes + analogous-to edges.
 *   - Error state: [role=alert][data-tone=error].
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createResource, createSignal, For, Show } from "solid-js";
import type { GraphNode } from "../lib/graph-data";
import { loadConcepts } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

export interface ConceptViewProps {
  artifactID: string;
  branch: string;
}

// ─── Geometry ────────────────────────────────────────────────────────────────

const NODE_RX = 70;
const NODE_RY = 22;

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

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * ConceptView renders the concept-node + analogous-to-edge cluster view.
 * Mount with `client:load` from graphs.astro.
 */
const ConceptView: Component<ConceptViewProps> = (props) => {
  const [open, setOpen] = createSignal(false);

  // Source signal: only fetch when the section is opened.
  const [concepts] = createResource(
    open,
    async (isOpen) => {
      if (!isOpen) return null;
      return loadConcepts(props.artifactID, props.branch);
    },
  );

  const state = (): "closed" | "loading" | "ready" | "error" => {
    if (!open()) return "closed";
    if (concepts.error) return "error";
    if (concepts.loading || !concepts()) return "loading";
    return "ready";
  };

  return (
    <>
      <style>{`
        .concept-view {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
        }

        .concept-view-toggle {
          display: flex;
          align-items: center;
          gap: var(--space-2, 0.5rem);
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--accent-soft, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-pressed, #d39243);
          border-radius: var(--radius-2, 6px);
          font-size: var(--text-sm, 0.875rem);
          /* --text-primary (not the amber accent) for WCAG-AA contrast on the
             soft accent background; the accent border keeps the accent identity. */
          color: var(--text-primary, #2a2118);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          cursor: pointer;
          width: 100%;
          text-align: left;
        }

        .concept-view-toggle:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .concept-view-toggle-icon {
          font-size: 12px;
          line-height: 1;
          transition: transform 120ms ease;
        }

        .concept-view-toggle-icon--open {
          transform: rotate(90deg);
        }

        .concept-view-body {
          margin-top: var(--space-3, 0.75rem);
          padding: var(--space-3, 0.75rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
        }

        .concept-view-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 80px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }

        .concept-view-error {
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-size: var(--text-sm, 0.875rem);
        }

        .concept-view-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 80px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }

        .concept-view-svg {
          width: 100%;
          height: auto;
          display: block;
        }

        /* Concept node rect */
        .concept-node-rect {
          fill: var(--accent-soft, rgb(221 159 87 / 0.14));
          stroke: var(--accent-pressed, #d39243);
          stroke-width: 1.5;
        }

        .concept-node-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          fill: var(--text-primary, #1c1e28);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }

        /* Analogous-to edges: dashed accent */
        .concept-edge-line {
          stroke: var(--accent-pressed, #d39243);
          stroke-width: 2;
          stroke-dasharray: 6 3;
          fill: none;
        }

        .concept-edge-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 10px;
          fill: var(--accent-pressed, #d39243);
          text-anchor: middle;
          dominant-baseline: middle;
          pointer-events: none;
        }

        .concept-view-meta {
          margin-top: var(--space-2, 0.5rem);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
        }
      `}</style>

      <section class="concept-view" data-concept-view aria-labelledby="concept-view-heading">
        <button
          class="concept-view-toggle"
          type="button"
          id="concept-view-heading"
          aria-expanded={open() ? "true" : "false"}
          aria-controls="concept-view-panel"
          onClick={() => setOpen((v) => !v)}
        >
          <span
            class={`concept-view-toggle-icon${open() ? " concept-view-toggle-icon--open" : ""}`}
            aria-hidden="true"
          >
            &#9658;
          </span>
          Concept View — analogous-to edges
        </button>

        <Show when={open()}>
          <div id="concept-view-panel" class="concept-view-body">
            <Show when={state() === "loading"}>
              <div class="concept-view-loading" role="status" aria-busy="true">
                Loading concept graph…
              </div>
            </Show>

            <Show when={state() === "error"}>
              <div class="concept-view-error" role="alert" data-tone="error">
                Failed to load concepts: {String(concepts.error)}
              </div>
            </Show>

            <Show when={state() === "ready" && concepts()}>
              {(_) => {
                const data = concepts()!;
                const nodeMap = buildNodeMap(data.nodes);
                const hasData = data.nodes.length > 0;
                return (
                  <>
                    <Show
                      when={hasData}
                      fallback={
                        <div class="concept-view-empty" role="status">
                          No concept nodes found for this artifact.
                        </div>
                      }
                    >
                      <svg
                        class="concept-view-svg"
                        viewBox="0 0 800 220"
                        preserveAspectRatio="xMidYMid meet"
                        role="img"
                        aria-label={`Concept graph: ${data.nodes.length} concept nodes, ${data.edges.length} analogous-to edges`}
                        xmlns="http://www.w3.org/2000/svg"
                        data-concept-svg
                      >
                        <defs>
                          <marker
                            id="concept-arrow"
                            markerWidth="8"
                            markerHeight="6"
                            refX="7"
                            refY="3"
                            orient="auto"
                          >
                            <polygon points="0 0, 8 3, 0 6" fill="var(--accent-pressed, #d39243)" />
                          </marker>
                        </defs>

                        {/* Analogous-to edges */}
                        <For each={data.edges}>
                          {(edge) => {
                            const from = nodeMap.get(edge.source);
                            const to = nodeMap.get(edge.target);
                            if (!from || !to) return null;
                            const line = edgeLine(from, to);
                            return (
                              <g data-concept-edge-id={edge.id}>
                                <line
                                  class="concept-edge-line"
                                  x1={line.x1}
                                  y1={line.y1}
                                  x2={line.x2}
                                  y2={line.y2}
                                  marker-end="url(#concept-arrow)"
                                />
                                <text class="concept-edge-label" x={line.midX} y={line.midY - 8}>
                                  {edge.label}
                                </text>
                              </g>
                            );
                          }}
                        </For>

                        {/* Concept nodes */}
                        <For each={data.nodes}>
                          {(node) => (
                            <g
                              data-concept-node-id={node.id}
                              aria-label={node.label ?? String(node.id)}
                            >
                              <rect
                                class="concept-node-rect"
                                x={node.x - NODE_RX}
                                y={node.y - NODE_RY}
                                width={NODE_RX * 2}
                                height={NODE_RY * 2}
                                rx="6"
                              />
                              <text class="concept-node-label" x={node.x} y={node.y}>
                                {node.label ?? String(node.id)}
                              </text>
                            </g>
                          )}
                        </For>
                      </svg>
                    </Show>

                    <p class="concept-view-meta" aria-live="polite">
                      {data.nodes.length} concept{data.nodes.length !== 1 ? "s" : ""},{" "}
                      {data.edges.length} analogous-to edge{data.edges.length !== 1 ? "s" : ""}
                    </p>
                  </>
                );
              }}
            </Show>
          </div>
        </Show>
      </section>
    </>
  );
};

export default ConceptView;
