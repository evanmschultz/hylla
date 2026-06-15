/**
 * GraphViewLoader — Solid island that calls loadGraph() and passes the
 * resolved GraphDTO to GraphView for rendering.
 *
 * SSR safety: `createResource` is gated on a `mounted` signal that is set to
 * `true` only inside `onMount`. During the Astro SSR pass, `mounted()` is
 * `false`, so the async fetcher never runs and `renderToString` completes
 * immediately. Client hydration sets `mounted=true`, which triggers loadGraph().
 *
 * Error guard: if `loadGraph()` rejects, the `data.error` path renders a
 * `[role="alert"][data-tone="error"]` element (mirrors the ArtifactLiveRow
 * error-guard pattern). In the mock drop loadGraph() never rejects — this
 * guard fires when the Wails binding swap is introduced.
 *
 * Island justification: loadGraph() currently returns a static promise, but
 * the future swap to `window.go.main.App.Graph*()` is browser-only. Mount
 * with `client:load` from consuming pages.
 */

import { createResource, createSignal, onMount, Show } from "solid-js";
import type { Component } from "solid-js";
import { loadGraph } from "../lib/graph-data";
import GraphView from "./GraphView";

/**
 * GraphViewLoader loads graph data via loadGraph() and renders GraphView.
 * Mount with `<GraphViewLoader client:load />` from Astro pages.
 */
const GraphViewLoader: Component = () => {
  // Source-gate: prevent the async fetcher from running during SSR.
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  const [data] = createResource(mounted, loadGraph);

  const state = () => {
    if (data.error) return "error";
    if (data.loading || !data()) return "loading";
    return "ready";
  };

  return (
    <div data-testid="graph-view-loader" data-state={state()}>
      <Show when={data.error}>
        <div role="alert" data-tone="error">
          Failed to load graph: {String(data.error)}
        </div>
      </Show>

      <Show when={data() && !data.error}>
        {(dto) => <GraphView graphData={dto()} />}
      </Show>

      <Show when={state() === "loading"}>
        <div
          class="graph-loader-placeholder"
          aria-busy="true"
          aria-label="Loading graph…"
          role="status"
        >
          <style>{`
            .graph-loader-placeholder {
              min-height: 180px;
              background: var(--bg-surface, #fcfcfc);
              border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
              border-radius: var(--radius-3, 8px);
              display: flex;
              align-items: center;
              justify-content: center;
              color: var(--text-secondary, #545862);
              font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
              font-size: var(--text-sm, 0.875rem);
            }
          `}</style>
          Loading graph…
        </div>
      </Show>
    </div>
  );
};

export default GraphViewLoader;
