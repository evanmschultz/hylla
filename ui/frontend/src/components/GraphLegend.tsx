/**
 * GraphLegend — kind color key for the graph canvas.
 *
 * Static component; no IPC. Renders a labeled color swatch for each
 * node-kind prefix (code / doc / concept / dep) and edge type (standard /
 * analogous-to). Matches the KIND_COLORS map in GraphCanvas.tsx.
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * GraphLegend renders a static color key for graph node kinds and edge types.
 * Mount as a static island (no `client:*` directive needed — no reactive state).
 */
const GraphLegend: Component = () => {
  const nodeKinds: Array<{ label: string; fill: string; stroke: string; description: string }> = [
    {
      label: "code.*",
      fill: "var(--bg-chrome, #f9fafd)",
      stroke: "var(--accent, #dd9f57)",
      description: "Code symbols: packages, functions, interfaces, structs",
    },
    {
      label: "doc.*",
      fill: "var(--bg-chrome, #f9fafd)",
      stroke: "var(--text-secondary, #545862)",
      description: "Documentation nodes: pages, sections",
    },
    {
      label: "concept.*",
      fill: "var(--accent-soft, rgb(221 159 87 / 0.14))",
      stroke: "var(--accent-pressed, #d39243)",
      description: "Concept nodes: cross-cutting semantic clusters",
    },
    {
      label: "dep.*",
      fill: "var(--bg-hover, rgb(221 159 87 / 0.07))",
      stroke: "var(--text-secondary, #545862)",
      description: "Dependency nodes: external packages",
    },
  ];

  return (
    <>
      <style>{`
        .graph-legend {
          display: flex;
          flex-wrap: wrap;
          gap: var(--space-3, 0.75rem) var(--space-4, 1rem);
          padding: var(--space-3, 0.75rem) var(--space-4, 1rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
        }

        .graph-legend-section-label {
          width: 100%;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 10px;
          color: var(--text-tertiary, #6e7280);
          text-transform: uppercase;
          letter-spacing: 0.06em;
          margin: 0 0 var(--space-1, 0.25rem);
        }

        .graph-legend-item {
          display: flex;
          align-items: center;
          gap: var(--space-2, 0.5rem);
          font-size: var(--text-xs, 0.75rem);
          color: var(--text-secondary, #545862);
        }

        .graph-legend-swatch {
          width: 20px;
          height: 14px;
          border-radius: 3px;
          flex-shrink: 0;
        }

        /* Edge legend entries */
        .graph-legend-edge-line {
          width: 28px;
          height: 2px;
          flex-shrink: 0;
        }

        .graph-legend-edge-line--standard {
          background: var(--text-tertiary, #6e7280);
        }

        .graph-legend-edge-line--analogous {
          background: var(--accent-pressed, #d39243);
          background-image: repeating-linear-gradient(
            90deg,
            var(--accent-pressed, #d39243) 0,
            var(--accent-pressed, #d39243) 6px,
            transparent 6px,
            transparent 9px
          );
          height: 2px;
        }
      `}</style>

      <nav
        class="graph-legend"
        aria-label="Graph legend"
        data-graph-legend
      >
        <p class="graph-legend-section-label">Node kinds</p>

        {nodeKinds.map((k) => (
          <span class="graph-legend-item" title={k.description}>
            <span
              class="graph-legend-swatch"
              aria-hidden="true"
              style={{
                background: k.fill,
                border: `1.5px solid ${k.stroke}`,
              }}
            />
            <span>{k.label}</span>
          </span>
        ))}

        <p class="graph-legend-section-label" style={{ "margin-top": "var(--space-2, 0.5rem)" }}>
          Edge types
        </p>

        <span class="graph-legend-item" title="Standard directed edge">
          <span class="graph-legend-edge-line graph-legend-edge-line--standard" aria-hidden="true" />
          <span>directed</span>
        </span>

        <span class="graph-legend-item" title="Analogous-to concept edge">
          <span class="graph-legend-edge-line graph-legend-edge-line--analogous" aria-hidden="true" />
          <span>analogous-to</span>
        </span>
      </nav>
    </>
  );
};

export default GraphLegend;
