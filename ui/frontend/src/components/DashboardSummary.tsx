/**
 * DashboardSummary — artifact count + quick-nav for the dashboard.
 *
 * Calls loadArtifacts() on mount, renders the count, and provides quick
 * links to the /artifacts and /graphs pages.
 *
 * SSR-safe: gated on mounted signal. No IPC fires during Astro SSR pass.
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createResource, createSignal, onMount, Show } from "solid-js";
import { loadArtifacts } from "../lib/graph-data";

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * DashboardSummary renders an artifact count summary + quick-nav links.
 * Mount with `client:load` from index.astro.
 */
const DashboardSummary: Component = () => {
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  const [artifacts] = createResource(mounted, loadArtifacts);

  const state = (): "loading" | "ready" | "error" => {
    if (artifacts.error) return "error";
    if (artifacts.loading || !artifacts()) return "loading";
    return "ready";
  };

  const count = () => artifacts()?.length ?? 0;

  return (
    <>
      <style>{`
        .dashboard-summary {
          display: flex;
          flex-direction: column;
          gap: var(--space-4, 1rem);
          max-width: 640px;
        }

        .dashboard-stat-card {
          display: flex;
          flex-direction: column;
          gap: var(--space-1, 0.25rem);
          padding: var(--space-5, 1.25rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-3, 8px);
        }

        .dashboard-stat-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
          text-transform: uppercase;
          letter-spacing: 0.06em;
          margin: 0;
        }

        .dashboard-stat-value {
          font-family: var(--font-serif, ui-serif, Georgia, serif);
          font-size: var(--text-3xl, 1.875rem);
          font-weight: var(--weight-regular, 400);
          color: var(--text-primary, #1c1e28);
          line-height: 1;
          margin: 0;
        }

        .dashboard-stat-loading {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-secondary, #545862);
          margin: 0;
        }

        .dashboard-stat-error {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--accent-pressed, #d39243);
          margin: 0;
        }

        .dashboard-nav {
          display: flex;
          gap: var(--space-3, 0.75rem);
          flex-wrap: wrap;
        }

        .dashboard-nav-link {
          display: inline-flex;
          align-items: center;
          padding: var(--space-2, 0.5rem) var(--space-4, 1rem);
          background: var(--bg-chrome, #f9fafd);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-primary, #1c1e28);
          text-decoration: none;
          transition: background 80ms ease;
        }

        .dashboard-nav-link:hover {
          background: var(--bg-surface, #fcfcfc);
          border-color: var(--accent, #dd9f57);
        }

        .dashboard-nav-link:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        @media (max-width: 640px) {
          .dashboard-stat-card {
            padding: var(--space-4, 1rem);
          }

          .dashboard-stat-value {
            font-size: var(--text-xl, 1.25rem);
          }
        }
      `}</style>

      <div
        class="dashboard-summary"
        data-testid="dashboard-summary"
        data-state={state()}
      >
        {/* Artifact count stat card */}
        <div class="dashboard-stat-card">
          <p class="dashboard-stat-label">Artifacts ingested</p>
          <Show
            when={state() === "ready"}
            fallback={
              <Show
                when={state() === "error"}
                fallback={
                  <p class="dashboard-stat-loading" role="status" aria-busy="true">
                    Loading…
                  </p>
                }
              >
                <p class="dashboard-stat-error" role="alert" data-tone="error">
                  Failed to load artifact count
                </p>
              </Show>
            }
          >
            <p class="dashboard-stat-value" data-testid="artifact-count">
              {count()}
            </p>
          </Show>
        </div>

        {/* Quick navigation */}
        <nav class="dashboard-nav" aria-label="Quick navigation">
          <a class="dashboard-nav-link" href="/artifacts/">
            Browse Artifacts
          </a>
          <a class="dashboard-nav-link" href="/graphs/">
            Explore Graph
          </a>
        </nav>
      </div>
    </>
  );
};

export default DashboardSummary;
