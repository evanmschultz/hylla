/**
 * ArtifactList — live list of all ingested artifacts from loadArtifacts().
 *
 * No props required. Calls loadArtifacts() on mount (SSR-safe).
 * Renders each artifact as a list item with artifactID, branch, and description.
 *
 * Used by artifacts.astro to replace/augment the static ArtifactLiveRow mount.
 * ArtifactLiveRow still owns the single-artifact detail view; ArtifactList
 * owns the full listing view.
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createResource, createSignal, onMount, For, Show } from "solid-js";
import type { ArtifactSummary } from "../lib/graph-data";
import { loadArtifacts } from "../lib/graph-data";

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * ArtifactList loads and renders all ingested artifacts.
 * Mount with `client:load` from artifacts.astro.
 */
const ArtifactList: Component = () => {
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  const [artifacts] = createResource(mounted, loadArtifacts);

  /**
   * artifactHref builds the deep link to the graph explorer preselected to this
   * artifact's scope. Uses the trailing-slash route form (Astro
   * trailingSlash:'always') and URL-encodes both params so slashes/@ in the
   * artifact id and branch survive the round trip through GraphShell's
   * readGraphParams().
   */
  function artifactHref(a: ArtifactSummary): string {
    const q = new URLSearchParams({ artifact: a.artifactID, branch: a.branch });
    return `/graphs/?${q.toString()}`;
  }

  const state = (): "loading" | "ready" | "error" => {
    if (artifacts.error) return "error";
    if (artifacts.loading || !artifacts()) return "loading";
    return "ready";
  };

  return (
    <>
      <style>{`
        .artifact-list-wrap {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
        }

        .artifact-list {
          list-style: none;
          padding: 0;
          margin: 0;
          display: flex;
          flex-direction: column;
          gap: var(--space-3, 0.75rem);
        }

        .artifact-list-item {
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
        }

        /* The whole card is a link into the graph explorer for this scope. */
        .artifact-list-link {
          display: flex;
          flex-direction: column;
          gap: var(--space-1, 0.25rem);
          padding: var(--space-4, 1rem);
          text-decoration: none;
          color: inherit;
          border-radius: var(--radius-3, 8px);
        }

        .artifact-list-link:hover {
          background: var(--bg-hover, rgb(221 159 87 / 0.07));
        }

        .artifact-list-link:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .artifact-list-id {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-primary, #1c1e28);
          font-weight: 500;
        }

        .artifact-list-branch {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-secondary, #545862);
        }

        .artifact-list-desc {
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-secondary, #545862);
          line-height: var(--leading-relaxed, 1.6);
          margin: 0;
        }

        .artifact-list-source {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
          text-overflow: ellipsis;
          overflow: hidden;
          white-space: nowrap;
        }

        .artifact-list-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 120px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }

        .artifact-list-error {
          padding: var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-size: var(--text-sm, 0.875rem);
        }

        .artifact-list-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 120px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }
      `}</style>

      <div
        class="artifact-list-wrap"
        data-testid="artifact-list"
        data-state={state()}
        aria-label="Artifact list"
      >
        <Show when={state() === "loading"}>
          <div class="artifact-list-loading" role="status" aria-busy="true">
            Loading artifacts…
          </div>
        </Show>

        <Show when={state() === "error"}>
          <div class="artifact-list-error" role="alert" data-tone="error">
            Failed to load artifacts: {String(artifacts.error)}
          </div>
        </Show>

        <Show when={state() === "ready"}>
          {(_) => {
            const list = artifacts() as ArtifactSummary[];
            return (
              <Show
                when={list.length > 0}
                fallback={
                  <div class="artifact-list-empty" role="status">
                    No artifacts ingested yet.
                  </div>
                }
              >
                <ul class="artifact-list" role="list">
                  <For each={list}>
                    {(a) => (
                      <li class="artifact-list-item" data-artifact-id={a.artifactID}>
                        <a
                          class="artifact-list-link"
                          href={artifactHref(a)}
                          data-artifact-link
                          aria-label={`Explore ${a.artifactID} (branch ${a.branch}) in the graph`}
                        >
                          <span class="artifact-list-id">{a.artifactID}</span>
                          <span class="artifact-list-branch">branch: {a.branch}</span>
                          <Show when={a.description}>
                            <p class="artifact-list-desc">{a.description}</p>
                          </Show>
                          <span class="artifact-list-source">{a.sourceURL}</span>
                        </a>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            );
          }}
        </Show>
      </div>
    </>
  );
};

export default ArtifactList;
