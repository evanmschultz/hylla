/**
 * GraphShell — root SolidJS island that coordinates the graph explorer.
 *
 * All interactive graph sub-components are mounted inside this single island
 * so they can share reactive signals without cross-island communication.
 *
 * Layout:
 *   - Top bar: ArtifactPicker + GraphLegend.
 *   - Main area: GraphCanvas (left/center) + NodeDetailPanel (right sidebar).
 *   - Below canvas: ConceptView (collapsible).
 *   - GraphViewLoader remains on graphs.astro for the legacy mock view; this
 *     shell uses GraphCanvas directly.
 *
 * SSR safety: entire shell is gated on a mounted signal. No IPC fires during
 * the Astro SSR pass.
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createSignal, onMount, Show } from "solid-js";
import GraphCanvas from "./GraphCanvas";
import NodeDetailPanel from "./NodeDetailPanel";
import GraphLegend from "./GraphLegend";
import ArtifactPicker from "./ArtifactPicker";
import ConceptView from "./ConceptView";
import DriftPanel from "./DriftPanel";
import type { GraphDTO } from "../lib/graph-data";
import { loadGraph, DEFAULT_ARTIFACT_ID, DEFAULT_BRANCH } from "../lib/graph-data";

// ─── Corpus concept scope ─────────────────────────────────────────────────────
// Corpus-scope concept nodes live under a reserved artifact/branch pair (see
// internal/concept/corpus.go CorpusRef). Loading that scope through the normal
// GraphForArtifact seam renders the cross-domain analogous-to concept graph.
const CORPUS_ARTIFACT_ID = "__corpus__";
const CORPUS_BRANCH = "concepts";

/**
 * readGraphParams pulls the optional `artifact` + `branch` query parameters from
 * the current URL so an inbound link (e.g. an Artifacts-page card) can preselect
 * the graph scope. SSR-safe: only invoked from onMount (client-only). Returns
 * null when either parameter is absent so the caller falls back to defaults.
 */
function readGraphParams(): { artifactID: string; branch: string } | null {
  if (typeof window === "undefined") return null;
  const params = new URLSearchParams(window.location.search);
  const artifactID = params.get("artifact");
  const branch = params.get("branch");
  if (artifactID && branch) return { artifactID, branch };
  return null;
}

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * GraphShell is the root graph explorer island.
 * Mount with `client:load` from graphs.astro.
 */
const GraphShell: Component = () => {
  const [mounted, setMounted] = createSignal(false);
  const [graphData, setGraphData] = createSignal<GraphDTO | null>(null);
  const [graphError, setGraphError] = createSignal<string | null>(null);
  const [selectedNodeID, setSelectedNodeID] = createSignal<string | null>(null);
  const [artifactID, setArtifactID] = createSignal(DEFAULT_ARTIFACT_ID);
  const [branch, setBranch] = createSignal(DEFAULT_BRANCH);
  const [loadingGraph, setLoadingGraph] = createSignal(false);

  onMount(async () => {
    setMounted(true);
    // Preselect the scope from ?artifact=&branch= when present (inbound link
    // from the Artifacts page); otherwise keep the default seeded artifact.
    const params = readGraphParams();
    if (params) {
      setArtifactID(params.artifactID);
      setBranch(params.branch);
    }
    await loadCurrentGraph();
  });

  async function loadCurrentGraph(): Promise<void> {
    setLoadingGraph(true);
    setGraphError(null);
    try {
      const data = await loadGraph(artifactID(), branch());
      setGraphData(data);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setGraphError(`Failed to load graph: ${msg}`);
    } finally {
      setLoadingGraph(false);
    }
  }

  function handleArtifactSelect(newArtifactID: string, newBranch: string): void {
    setArtifactID(newArtifactID);
    setBranch(newBranch);
    setSelectedNodeID(null);
    void loadCurrentGraph();
  }

  function handleNodeSelect(nodeID: string | null): void {
    setSelectedNodeID(nodeID);
  }

  // Switch the canvas to the corpus-scope concept graph (cross-domain
  // analogous-to edges). Reuses the same GraphForArtifact seam + GraphCanvas.
  function handleCorpusConcepts(): void {
    setArtifactID(CORPUS_ARTIFACT_ID);
    setBranch(CORPUS_BRANCH);
    setSelectedNodeID(null);
    void loadCurrentGraph();
  }

  const isCorpusScope = () => artifactID() === CORPUS_ARTIFACT_ID;

  return (
    <>
      <style>{`
        .graph-shell { display: flex; flex-direction: column; gap: var(--space-4, 1rem); }

        .graph-shell-toolbar {
          display: flex;
          align-items: flex-end;
          gap: var(--space-4, 1rem);
          flex-wrap: wrap;
        }

        .graph-shell-corpus-btn {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-primary, #1c1e28);
          background: var(--accent-soft, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-pressed, #d39243);
          border-radius: var(--radius-2, 6px);
          padding: var(--space-1, 0.25rem) var(--space-3, 0.75rem);
          cursor: pointer;
        }

        .graph-shell-corpus-btn[aria-pressed="true"] {
          background: var(--bg-selected, rgb(221 159 87 / 0.24));
        }

        .graph-shell-corpus-btn:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .graph-shell-corpus-empty {
          padding: var(--space-4, 1rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
          color: var(--text-secondary, #545862);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        .graph-shell-main {
          display: grid;
          grid-template-columns: 1fr 280px;
          gap: var(--space-4, 1rem);
          align-items: start;
        }

        .graph-shell-canvas { min-width: 0; }

        .graph-shell-detail { min-width: 0; }

        .graph-shell-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 240px;
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
          color: var(--text-secondary, #545862);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        .graph-shell-error {
          padding: var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
        }

        /* Tablet: collapse detail panel below canvas */
        @media (max-width: 880px) {
          .graph-shell-main {
            grid-template-columns: 1fr;
          }
        }
      `}</style>

      <Show when={mounted()}>
        <div class="graph-shell" data-graph-shell>
          {/* Toolbar: artifact picker + corpus-concepts entry + legend */}
          <div class="graph-shell-toolbar">
            <ArtifactPicker
              onSelect={handleArtifactSelect}
              selected={`${artifactID()}@@@${branch()}`}
            />
            <button
              type="button"
              class="graph-shell-corpus-btn"
              data-corpus-concepts
              aria-pressed={isCorpusScope() ? "true" : "false"}
              onClick={handleCorpusConcepts}
            >
              Corpus concepts
            </button>
            <GraphLegend />
          </div>

          {/* Main area: canvas + detail panel */}
          <div class="graph-shell-main">
            <div class="graph-shell-canvas">
              <Show
                when={!loadingGraph() && graphData() && !graphError()}
                fallback={
                  <Show
                    when={graphError()}
                    fallback={
                      <div class="graph-shell-loading" role="status" aria-busy="true">
                        Loading graph…
                      </div>
                    }
                  >
                    <div class="graph-shell-error" role="alert" data-tone="error">
                      {graphError()}
                    </div>
                  </Show>
                }
              >
                {(_) => (
                  <Show
                    when={!(isCorpusScope() && graphData()!.nodes.length === 0)}
                    fallback={
                      <div
                        class="graph-shell-corpus-empty"
                        role="status"
                        data-corpus-empty
                      >
                        No corpus concepts yet. Concept nodes appear here once
                        cross-domain analogies are computed across the ingested
                        artifacts.
                      </div>
                    }
                  >
                    <GraphCanvas
                      graphData={graphData()!}
                      artifactID={artifactID()}
                      branch={branch()}
                      onSelect={handleNodeSelect}
                    />
                  </Show>
                )}
              </Show>
            </div>

            <div class="graph-shell-detail">
              <NodeDetailPanel
                artifactID={artifactID()}
                branch={branch()}
                nodeID={selectedNodeID()}
              />
            </div>
          </div>

          {/* Concept view: collapsible below the canvas */}
          <ConceptView
            artifactID={artifactID()}
            branch={branch()}
          />

          {/* Drift panel: manifest-vs-lock dependency drift (cross-surface vuln JOIN) */}
          <DriftPanel
            artifactID={artifactID}
            branch={branch}
          />
        </div>
      </Show>
    </>
  );
};

export default GraphShell;
