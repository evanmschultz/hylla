/**
 * SearchPane — the graph window's search-first surface (SPEC §1.1.23). A query
 * box + a kind facet select drive {@link useSearch}; a hit click selects
 * the node in {@link useGraphStore} AND animates the Sigma camera to it, so
 * search is the primary way to NAVIGATE the corpus (not just list it).
 *
 * MUST mount UNDER `<SigmaContainer>` (GraphPage) — it reads the live Sigma via
 * `useSigma()` to focus the camera, exactly like its sibling {@link GraphCanvas}.
 * CONSEQUENCE (documented trade-off): GraphPage keys the SigmaContainer by the
 * store `revision`, so a head-delta refetch REMOUNTS this pane and resets the
 * query — acceptable because that same refetch already discards the settled FA2
 * layout and re-lays the whole canvas, so search state resetting alongside it is
 * consistent, and a mid-search background ingest is rare.
 *
 * NO SILENT CAPS (SPEC §1.1.22): a truncated result page shows an explicit
 * load-more with honest counts; a drained page shows none. Empty results render
 * an explicit empty state (never a blank panel), and a backend failure surfaces
 * as a `[role="alert"]`/`[data-tone="error"]` node, never console-only (§9).
 */

import { useSigma } from "@react-sigma/core";
import { useEffect, useMemo, useState } from "react";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import type { NodeId } from "@/lib/hylla";

import { useGraphStore } from "./store";
import { useSearch } from "./useSearch";

/** Camera zoom level a focused hit settles at — tighter than the settled overview
 * so the node reads clearly, loose enough to keep its neighborhood in frame. */
const FOCUS_RATIO = 0.35;
/** Camera fly-to animation duration (ms). */
const FOCUS_DURATION_MS = 500;

/** Sentinel select value for a cleared facet — `<select>` options need a real
 * string, so "any" maps to `null` at the {@link useSearch} seam. */
const ANY = "__any__";

/**
 * The graph window's search + focus panel. The kind facet's options are derived
 * from what is actually present (kinds in the current view + returned hits) rather
 * than a speculative hardcoded set — it only ever offers a value that can match.
 *
 * NO language facet (SPEC names kind/language, but): the live storage adapter has
 * no language column and returns a typed "language filter not supported" error on
 * any non-null `language`, and every real {@link SearchHit.language} is `null` — a
 * language `<select>` could only ever offer "Any" or 500 the backend. Shipping it
 * would be a dead/hazardous control, so it is omitted until the adapter grows a
 * language column (the `SearchParams.language` seam stays wired, always `null`).
 */
export function SearchPane(): React.ReactElement {
  const sigma = useSigma();
  const scope = useGraphStore((s) => s.scope);
  const view = useGraphStore((s) => s.view);
  const select = useGraphStore((s) => s.select);

  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<string>(ANY);
  /** Set when the last clicked hit is absent from the current decl-level view
   * (search spans the whole scope; the canvas renders a filtered subset) — the
   * node is still selected, but there is nothing on-canvas to fly to. */
  const [offCanvas, setOffCanvas] = useState<NodeId | null>(null);

  const { status, loadingMore, hits, nextCursor, truncated, error, query: resultQuery, submit, loadMore } =
    useSearch();

  // Debounced re-search on ANY input/facet/scope change. `submit` is stable, so
  // this fires purely on the actual inputs (never a re-subscribe loop). `language`
  // is pinned null — the adapter can't filter on it (see file docstring).
  useEffect(() => {
    submit({
      query,
      kind: kind === ANY ? null : kind,
      language: null,
      scope,
    });
    setOffCanvas(null);
  }, [query, kind, scope, submit]);

  // Kind options: distinct kinds visible in the current view PLUS any kind seen
  // in results (a hit's kind may be filtered out of the decl-level view). Sorted
  // for stable, scannable ordering.
  const kindOptions = useMemo(() => {
    const set = new Set<string>();
    for (const n of view?.nodes ?? []) set.add(n.core.kind);
    for (const h of hits) set.add(h.kind);
    return [...set].sort();
  }, [view, hits]);

  /**
   * Select the hit in the store AND fly the camera to it. If the node is not in
   * the current view (kind-filtered out), selection still records (the inspector
   * can open it), but there is no on-canvas target — flag it {@link offCanvas} so
   * the UI says so instead of silently doing nothing.
   */
  function focusHit(id: NodeId): void {
    select(id);
    const graph = sigma.getGraph();
    if (!graph.hasNode(id)) {
      setOffCanvas(id);
      return;
    }
    setOffCanvas(null);
    const pos = sigma.getNodeDisplayData(id);
    if (!pos) return;
    void sigma.getCamera().animate({ x: pos.x, y: pos.y, ratio: FOCUS_RATIO }, { duration: FOCUS_DURATION_MS });
  }

  const showEmpty = status === "loaded" && hits.length === 0;

  return (
    <section
      className="pointer-events-auto absolute left-1/2 top-3 z-20 flex w-[calc(100%-1.5rem)] max-w-md -translate-x-1/2 flex-col gap-2 rounded-md border border-border bg-background/95 p-2 shadow-lg backdrop-blur"
      aria-label="Search the graph"
      data-testid="search-pane"
    >
      <Input
        type="search"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Search nodes…"
        aria-label="Search query"
        data-testid="search-input"
      />

      <label className="block">
        <span className="sr-only">Filter by kind</span>
        <select
          value={kind}
          onChange={(e) => setKind(e.target.value)}
          aria-label="Filter by kind"
          data-testid="search-kind"
          className="h-9 w-full rounded-md border border-input bg-transparent px-2 text-sm"
        >
          <option value={ANY}>Any kind</option>
          {kindOptions.map((k) => (
            <option key={k} value={k}>
              {k}
            </option>
          ))}
        </select>
      </label>

      {status === "error" && (
        <Alert variant="destructive" data-tone="error" data-testid="search-error">
          <AlertTitle>Search failed</AlertTitle>
          <AlertDescription>{error ?? "The search request failed."}</AlertDescription>
        </Alert>
      )}

      {status === "loading" && (
        <div className="flex items-center gap-2 px-1 py-2 text-sm text-muted-foreground" role="status">
          <Spinner className="size-4" /> Searching…
        </div>
      )}

      {showEmpty && (
        <p className="px-1 py-2 text-sm text-muted-foreground" role="status" data-testid="search-empty">
          No matches for “{resultQuery}”.
        </p>
      )}

      {hits.length > 0 && (
        <>
          <p className="px-1 text-xs text-muted-foreground" data-testid="search-count">
            {hits.length} result{hits.length === 1 ? "" : "s"}
            {nextCursor !== null ? " (more available)" : truncated ? " (truncated)" : " (all)"}
          </p>
          <ul className="max-h-72 overflow-y-auto" aria-label="Search results" data-testid="search-results">
            {hits.map((hit) => (
              <li key={hit.id}>
                <button
                  type="button"
                  onClick={() => focusHit(hit.id)}
                  className="flex w-full flex-col items-start gap-0.5 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent focus-visible:bg-accent focus-visible:outline-none"
                  data-testid="search-hit"
                  data-node-id={hit.id}
                >
                  <span className="font-medium">{hit.name}</span>
                  <span className="text-xs text-muted-foreground">{hit.kind}</span>
                </button>
              </li>
            ))}
          </ul>
          {offCanvas !== null && (
            <p className="px-1 text-xs text-muted-foreground" role="status" data-testid="search-offcanvas">
              Selected — not in the current view (filtered out); nothing to focus on canvas.
            </p>
          )}
          {nextCursor !== null && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={loadMore}
              disabled={loadingMore}
              data-testid="search-load-more"
            >
              {loadingMore ? "Loading…" : "Load more"}
            </Button>
          )}
        </>
      )}
    </section>
  );
}
