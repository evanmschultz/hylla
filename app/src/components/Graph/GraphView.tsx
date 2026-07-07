import type { JSX } from "solid-js";
import { Show, createResource, createSignal } from "solid-js";
import { api } from "../../api/client";
import type { ArtifactRef, GraphView as GraphViewData } from "../../api/types";
import { Alert } from "../../ui/Alert";
import { GraphCanvas } from "./GraphCanvas";
import { GraphSidePanel } from "./GraphSidePanel";
import { NodeTree } from "./NodeTree";
import "./GraphView.css";

interface Loaded {
  artifact: ArtifactRef;
  view: GraphViewData;
}

/** Loads the decl-level graph for the first artifact storage tracks
 * (`/artifacts` -> `/graph_view`). A future artifact picker would let a
 * caller choose a different scope; this unit's acceptance only requires
 * the seeded corpus's single artifact to render. */
async function fetchDefaultGraph(): Promise<Loaded | null> {
  const artifacts = await api.listArtifacts();
  if (artifacts.length === 0) return null;
  const artifact = artifacts[0].artifact;
  const view = await api.graphView({
    scope: { Artifact: artifact },
    kinds: [],
    include_communities: true,
  });
  return { artifact, view };
}

/** The graph view: decl-level force/cluster layout (`GraphCanvas`) plus a
 * DOM-native containment outline (`NodeTree`, the fold/unfold surface) and
 * a selected-node + concept-community side panel (`GraphSidePanel`). */
export function GraphView(): JSX.Element {
  const [data] = createResource(fetchDefaultGraph);
  const [folded, setFolded] = createSignal<ReadonlySet<string>>(new Set());
  const [selectedId, setSelectedId] = createSignal<string | null>(null);

  function toggleFold(id: string): void {
    setFolded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  }

  return (
    <section data-testid="graph-view" aria-label="Graph">
      <h1>Graph</h1>
      <Show when={data.state === "ready" || data.state === "errored"}>
        <Show when={data.error}>
          <Alert>Failed to load graph: {(data.error as Error).message}</Alert>
        </Show>
        <Show when={!data.error}>
          <Show
            when={data()}
            fallback={<p>No artifacts ingested yet.</p>}
          >
            {(loaded) => (
              <div
                class="hy-graph-view__body"
                data-node-total={loaded().view.node_total}
                data-edge-total={loaded().view.edge_total}
              >
                <NodeTree
                  view={loaded().view}
                  folded={folded()}
                  onToggleFold={toggleFold}
                  selectedId={selectedId()}
                  onSelect={setSelectedId}
                />
                <GraphCanvas
                  view={loaded().view}
                  folded={folded()}
                  selectedId={selectedId()}
                  onSelect={setSelectedId}
                />
                <GraphSidePanel view={loaded().view} selectedId={selectedId()} />
              </div>
            )}
          </Show>
        </Show>
      </Show>
    </section>
  );
}
