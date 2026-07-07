/**
 * NodeDetailPanel — side panel showing detail for the selected graph node.
 *
 * Props:
 *   artifactID: string  — artifact scope.
 *   branch: string      — branch scope.
 *   nodeID: string | null — selected node id, or null (empty state).
 *
 * Behaviour:
 *   - Shows empty state when nodeID is null.
 *   - Calls loadNodeDetail(artifactID, branch, nodeID) via createResource
 *     gated on `nodeID !== null` (SSR-safe; re-fetches when nodeID changes).
 *   - Renders kind, summary, content, docstring, provenance.
 *   - For concept.* nodes, renders conceptSlug and conceptDomain.
 *   - For doc.Page nodes, renders an empty-state page-image placeholder
 *     (the page-image binding lands in a later milestone).
 *   - IPC failure: [role=alert][data-tone=error].
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createResource, Show } from "solid-js";
import type { NodeDetailResult } from "../lib/graph-data";
import { loadNodeDetail, loadNodePageImage } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

export interface NodeDetailPanelProps {
  artifactID: string;
  branch: string;
  /** null = no node selected (empty state). */
  nodeID: string | null;
}

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * NodeDetailPanel fetches and displays the detail for a selected graph node.
 * Mount via graphs.astro with `client:load`.
 */
const NodeDetailPanel: Component<NodeDetailPanelProps> = (props) => {
  // Source signal: only truthy when a node is selected.
  const source = () => (props.nodeID ? props.nodeID : false as const);

  const [detail] = createResource(source, async (nodeID) => {
    return loadNodeDetail(props.artifactID, props.branch, nodeID);
  });

  const state = (): "empty" | "loading" | "ready" | "error" => {
    if (!props.nodeID) return "empty";
    if (detail.error) return "error";
    if (detail.loading || !detail()) return "loading";
    return "ready";
  };

  return (
    <>
      <style>{`
        .node-detail-panel {
          padding: var(--space-4, 1rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          min-height: 200px;
        }

        .node-detail-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 140px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
          text-align: center;
        }

        .node-detail-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 140px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }

        .node-detail-error {
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-size: var(--text-sm, 0.875rem);
        }

        .node-detail-kind {
          display: inline-block;
          padding: 2px var(--space-2, 0.5rem);
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-1, 4px);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-secondary, #545862);
          margin-bottom: var(--space-2, 0.5rem);
        }

        .node-detail-summary {
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-primary, #1c1e28);
          line-height: var(--leading-relaxed, 1.6);
          margin: 0 0 var(--space-3, 0.75rem);
        }

        .node-detail-section-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
          text-transform: uppercase;
          letter-spacing: 0.05em;
          margin: var(--space-3, 0.75rem) 0 var(--space-1, 0.25rem);
        }

        .node-detail-content {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-primary, #1c1e28);
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          white-space: pre-wrap;
          word-break: break-all;
          margin: 0;
          max-height: 140px;
          overflow-y: auto;
        }

        .node-detail-provenance {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-secondary, #545862);
          margin: 0;
        }

        .node-detail-concept-row {
          display: flex;
          gap: var(--space-2, 0.5rem);
          flex-wrap: wrap;
          margin-top: var(--space-2, 0.5rem);
        }

        .node-detail-concept-tag {
          padding: 2px var(--space-2, 0.5rem);
          background: var(--accent-soft, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-pressed, #d39243);
          border-radius: var(--radius-1, 4px);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--accent-pressed, #d39243);
        }

        /* Enrichment status pill */
        .node-detail-enrichment-pill {
          display: inline-block;
          padding: 2px var(--space-2, 0.5rem);
          border-radius: var(--radius-1, 4px);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          margin-left: var(--space-2, 0.5rem);
          vertical-align: middle;
        }

        /* enriched → positive/green */
        .node-detail-enrichment-pill--enriched {
          background: color-mix(in srgb, #22c55e 14%, transparent);
          border: 1px solid #16a34a;
          color: #15803d;
        }

        /* pending / empty → amber/neutral */
        .node-detail-enrichment-pill--pending {
          background: var(--accent-soft, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-pressed, #d39243);
          color: var(--accent-pressed, #d39243);
        }

        /* enrichment_ineligible → dim/muted */
        .node-detail-enrichment-pill--ineligible {
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          color: var(--text-tertiary, #6e7280);
        }

        /* Page image placeholder for doc.Page nodes (no image available) */
        .node-detail-page-image-placeholder {
          display: flex;
          align-items: center;
          justify-content: center;
          height: 80px;
          background: var(--bg-chrome, #f9fafd);
          border: 1px dashed var(--border-subtle, rgba(0,0,0,0.12));
          border-radius: var(--radius-2, 6px);
          color: var(--text-tertiary, #6e7280);
          font-size: var(--text-sm, 0.875rem);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          margin-top: var(--space-2, 0.5rem);
        }

        /* Page image (when data-URI is available) */
        .node-detail-page-image {
          display: block;
          max-width: 100%;
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          margin-top: var(--space-2, 0.5rem);
        }

        /* Page image loading state */
        .node-detail-page-image-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          height: 80px;
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
          margin-top: var(--space-2, 0.5rem);
        }
      `}</style>

      <div
        class="node-detail-panel"
        data-testid="node-detail-panel"
        data-state={state()}
        aria-label="Node detail"
      >
        {/* Empty state */}
        <Show when={state() === "empty"}>
          <div class="node-detail-empty" role="status">
            Select a node to view its detail.
          </div>
        </Show>

        {/* Loading state */}
        <Show when={state() === "loading"}>
          <div class="node-detail-loading" role="status" aria-busy="true">
            Loading node detail…
          </div>
        </Show>

        {/* Error state */}
        <Show when={state() === "error"}>
          <div class="node-detail-error" role="alert" data-tone="error">
            Failed to load node detail: {String(detail.error)}
          </div>
        </Show>

        {/* Ready state */}
        <Show when={state() === "ready"}>
          {(_) => {
            const d = detail() as NodeDetailResult;
            const isConcept = d.kind.startsWith("concept.");
            const isDocNode = d.kind.startsWith("doc.");

            // Enrichment pill variant
            const enrichmentPillClass = (): string => {
              if (d.enrichmentStatus === "enriched") return "node-detail-enrichment-pill node-detail-enrichment-pill--enriched";
              if (d.enrichmentStatus === "enrichment_ineligible") return "node-detail-enrichment-pill node-detail-enrichment-pill--ineligible";
              return "node-detail-enrichment-pill node-detail-enrichment-pill--pending";
            };
            const enrichmentLabel = (): string => {
              if (d.enrichmentStatus === "enriched") return "enriched";
              if (d.enrichmentStatus === "enrichment_ineligible") return "ineligible";
              return "pending";
            };

            // Page image resource: only active when the selected node is a doc.* node.
            // SSR-safe: source returns false during SSR (window unavailable) so the
            // resource does not fire server-side.
            const pageImageSource = () =>
              isDocNode ? props.nodeID : (false as const);

            const [pageImage] = createResource(pageImageSource, async (nid) =>
              loadNodePageImage(props.artifactID, props.branch, nid as string),
            );

            return (
              <>
                <span class="node-detail-kind" data-node-kind={d.kind}>
                  {d.kind}
                </span>

                {/* Enrichment status pill — always shown when detail is loaded */}
                <span
                  class={enrichmentPillClass()}
                  data-testid="node-detail-enrichment-pill"
                  data-enrichment-status={d.enrichmentStatus ?? "pending"}
                  aria-label={`Enrichment status: ${enrichmentLabel()}`}
                >
                  {enrichmentLabel()}
                </span>

                <Show when={d.summary}>
                  <p class="node-detail-summary">{d.summary}</p>
                </Show>

                {/* Page image for doc.* nodes: real image when available */}
                <Show when={isDocNode}>
                  <Show when={pageImage.error}>
                    <div role="alert" data-tone="error" class="node-detail-error" data-testid="node-detail-page-image-error">
                      Failed to load page image: {String(pageImage.error)}
                    </div>
                  </Show>
                  <Show when={pageImage.loading}>
                    <div class="node-detail-page-image-loading" role="status" aria-busy="true">
                      Loading page image…
                    </div>
                  </Show>
                  <Show when={!pageImage.loading && !pageImage.error}>
                    <Show
                      when={pageImage() && pageImage() !== ""}
                      fallback={
                        <div
                          class="node-detail-page-image-placeholder"
                          data-testid="node-detail-page-image-placeholder"
                          aria-label="No page image available"
                        >
                          No page image available
                        </div>
                      }
                    >
                      <img
                        class="node-detail-page-image"
                        src={pageImage()}
                        alt={`Page render for ${d.kind} node`}
                        data-testid="node-detail-page-image"
                      />
                    </Show>
                  </Show>
                </Show>

                {/* Concept metadata */}
                <Show when={isConcept && (d.conceptSlug || d.conceptDomain)}>
                  <div class="node-detail-concept-row">
                    <Show when={d.conceptSlug}>
                      <span class="node-detail-concept-tag" data-testid="concept-slug">
                        slug: {d.conceptSlug}
                      </span>
                    </Show>
                    <Show when={d.conceptDomain}>
                      <span class="node-detail-concept-tag" data-testid="concept-domain">
                        domain: {d.conceptDomain}
                      </span>
                    </Show>
                  </div>
                </Show>

                <Show when={d.docstring}>
                  <p class="node-detail-section-label">Docstring</p>
                  <pre class="node-detail-content" data-testid="node-detail-docstring">
                    {d.docstring}
                  </pre>
                </Show>

                <Show when={d.content}>
                  <p class="node-detail-section-label">Content</p>
                  <pre class="node-detail-content" data-testid="node-detail-content">
                    {d.content}
                  </pre>
                </Show>

                <Show when={d.provenance}>
                  <p class="node-detail-section-label">Provenance</p>
                  <p class="node-detail-provenance" data-testid="node-detail-provenance">
                    {d.provenance}
                  </p>
                </Show>
              </>
            );
          }}
        </Show>
      </div>
    </>
  );
};

export default NodeDetailPanel;
