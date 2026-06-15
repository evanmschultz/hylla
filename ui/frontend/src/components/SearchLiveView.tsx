/**
 * SearchLiveView — Solid island that wires SearchInput to the SearchNodes
 * Wails IPC binding and renders results via SearchResultRow.
 *
 * State machine:
 *   idle    — no query submitted yet; renders the search input only.
 *   loading — IPC call in flight; renders a loading indicator.
 *   ready   — results resolved; renders SearchResultRow list.
 *   error   — IPC call rejected; renders [role="alert"][data-tone="error"].
 *
 * SSR safety: the resource source signal is gated on `mounted()` (set in
 * onMount), so the Astro SSR pass never invokes the fetcher. Hydration on
 * the client flips mounted=true which triggers the resource fetch on the
 * first submitted query.
 *
 * IPC calling convention: Wails v2 exposes context.Context as arg1. Pass
 * undefined for arg1 (the runtime ignores it on the JS side). The generated
 * binding's arg slots are: arg1=ctx, arg2=query, arg3=artifactID, arg4=branch.
 *
 * Seeded artifact: for MVP the component always searches within the Hylla
 * polyglot-foundation artifact. The artifactID + branch constants below mirror
 * the seeded ref in ArtifactLiveRow and newStorage (HYLLA_UI_STORAGE=fake).
 *
 * Island justification: Wails IPC is browser-only; SearchInput requires client
 * signal state; must be hydrated via `client:load` from the consuming Astro page.
 *
 * Error surface: SolidJS v1.9 createResource PROPAGATES rejected fetcher
 * errors through the reactive update cycle to the nearest ErrorBoundary,
 * bypassing the component's own `<Show when={data.error}>` guard. The
 * component surfaces errors via `data.error` in its state machine, and
 * the consuming page or test harness wraps this island in an ErrorBoundary
 * that renders a `[role="alert"][data-tone="error"]` fallback. This mirrors
 * the ArtifactLiveRow pattern exactly.
 */

import {
  createResource,
  createSignal,
  For,
  onMount,
  Show,
} from "solid-js";
import type { Component } from "solid-js";
import { SearchNodes } from "../../wailsjs/go/main/App";
import SearchInput from "./SearchInput";
import SearchResultRow from "./SearchResultRow";
import type { SearchResultDTO } from "../types/wails";

// ─── Seeded artifact ref ────────────────────────────────────────────────────

/** The seeded artifactID searched by this component for MVP. */
const SEEDED_ARTIFACT_ID = "github.com/evanmschultz/hylla";

/** The seeded branch searched by this component for MVP. */
const SEEDED_BRANCH = "polyglot-foundation";

// ─── Component ─────────────────────────────────────────────────────────────

/**
 * SearchLiveView mounts SearchInput, calls SearchNodes via Wails IPC when the
 * user submits a query, and renders the results in a SearchResultRow list.
 * Mount with `<SearchLiveView client:load />` from search.astro.
 */
const SearchLiveView: Component = () => {
  // Source-gate: createResource only fires the fetcher when query() is non-empty
  // AND mounted() is true. During SSR, onMount never runs, so mounted() stays
  // false and the resource stays idle without blocking renderToString.
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  // Submitted query — undefined means no query has been submitted yet (idle).
  const [query, setQuery] = createSignal<string | undefined>(undefined);

  // Resource source: a tuple [query, mounted] so the resource re-fires when
  // the query changes. Returns undefined when not mounted or no query.
  const source = (): [string, boolean] | undefined => {
    const q = query();
    if (!mounted() || !q) return undefined;
    return [q, true];
  };

  const [data] = createResource(source, async ([q]) => {
    // arg1 = context.Context (Wails v2 generator exposes it; pass undefined —
    // the runtime ignores it on the JS side). arg2 = query, arg3 = artifactID,
    // arg4 = branch — positional IPC forwarding per Wails v2 codegen convention.
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return SearchNodes(undefined as any, q, SEEDED_ARTIFACT_ID, SEEDED_BRANCH);
  });

  const state = (): "idle" | "loading" | "ready" | "error" => {
    if (!query()) return "idle";
    if (data.error) return "error";
    if (data.loading) return "loading";
    return "ready";
  };

  const handleSubmit = (q: string): void => {
    setQuery(q);
  };

  const results = (): SearchResultDTO[] => {
    const d = data();
    if (!d) return [];
    return d;
  };

  return (
    <div
      class="search-live-view"
      data-testid="search-live-view"
      data-state={state()}
    >
      <SearchInput
        placeholder="Search nodes by name or summary…"
        label="Search artifact nodes"
        onSubmit={handleSubmit}
      />

      <Show when={state() === "error"}>
        <div
          role="alert"
          data-tone="error"
          class="search-live-error"
          data-testid="search-live-error"
        >
          Search failed: {String(data.error)}
        </div>
      </Show>

      <Show when={state() === "loading"}>
        <div
          class="search-live-loading"
          aria-live="polite"
          aria-busy="true"
          data-testid="search-live-loading"
        >
          <span class="sr-only">Searching…</span>
          <span aria-hidden="true" class="search-live-spinner">⋯</span>
        </div>
      </Show>

      <Show when={state() === "ready" && results().length === 0}>
        <p class="search-live-empty" data-testid="search-live-empty">
          No results found for "{query()}".
        </p>
      </Show>

      <Show when={state() === "ready" && results().length > 0}>
        {/* role="list" on the container; SearchResultRow renders role="listitem"
            internally via <div role="listitem">. No <li> wrapper here — that
            would produce a duplicate listitem semantic and an invalid ul>div
            DOM ancestry. This mirrors the ArtifactLiveRow list container
            pattern. */}
        <div class="search-live-results" role="list" aria-label="Search results">
          <For each={results()}>
            {(result) => (
              <SearchResultRow
                id={result.id}
                title={result.title}
                source={result.source}
                kind={result.kind}
                score={result.score}
                summary={result.summary}
              />
            )}
          </For>
        </div>
      </Show>

      <style>{`
        .search-live-view {
          display: flex;
          flex-direction: column;
          gap: var(--space-4, 1rem);
          width: 100%;
        }

        /* ─── Error state ────────────────────────────────────────────── */
        .search-live-error {
          padding: var(--space-4, 1rem);
          background: var(--bg-error-soft, rgba(200, 50, 50, 0.07));
          border: 1px solid var(--border-error, rgba(200, 50, 50, 0.25));
          border-radius: var(--radius-2, 5px);
          color: var(--text-error, #b91c1c);
          font-size: var(--text-sm, 0.875rem);
          line-height: var(--leading-normal, 1.55);
        }

        /* ─── Loading state ──────────────────────────────────────────── */
        .search-live-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          padding: var(--space-6, 1.5rem) 0;
          color: var(--text-tertiary, #6e7280);
        }

        .search-live-spinner {
          font-size: var(--text-2xl, 1.5rem);
          letter-spacing: 0.25em;
          animation: search-pulse 1.2s ease-in-out infinite;
        }

        @keyframes search-pulse {
          0%, 100% { opacity: 0.3; }
          50%       { opacity: 1; }
        }

        /* ─── Empty state ────────────────────────────────────────────── */
        .search-live-empty {
          padding: var(--space-4, 1rem);
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
          line-height: var(--leading-normal, 1.55);
          text-align: center;
          margin: 0;
        }

        /* ─── Results list ───────────────────────────────────────────── */
        .search-live-results {
          list-style: none;
          margin: 0;
          padding: 0;
          display: flex;
          flex-direction: column;
          gap: var(--space-1, 0.25rem);
        }

        /* ─── Screen-reader only utility ─────────────────────────────── */
        .sr-only {
          position: absolute;
          width: 1px;
          height: 1px;
          padding: 0;
          margin: -1px;
          overflow: hidden;
          clip: rect(0, 0, 0, 0);
          white-space: nowrap;
          border-width: 0;
        }
      `}</style>
    </div>
  );
};

export default SearchLiveView;
