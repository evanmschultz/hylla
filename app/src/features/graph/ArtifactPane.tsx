/**
 * Artifact picker (FE3) — lists every ingested artifact (+ a whole-corpus
 * option) with live `graph_stats`/`enrichment_coverage`, and drives
 * {@link useGraphStore.scope} via {@link useArtifacts}'s scope-switch actions.
 * Top-left so it is reachable over every {@link GraphPage} lifecycle state,
 * mirroring {@link IngestLauncher}'s always-mounted placement: a box in the
 * wide band, behind a toggle on the phone, and behind its bar button in the
 * narrow band.
 *
 * Coverage renders `Math.round(ratio * 100)` — `0` is a HONEST reading (empty
 * scope or zero summarized nodes, `hylla_fe_api::EnrichmentCoverage` docs
 * `coverage_ratio` as `0` for an empty scope), never `NaN`/blank: `stats`/
 * `coverage` being `null` (never requested, in flight, or failed for that one
 * row) renders an explicit "—" placeholder instead of a stale/misleading
 * number.
 *
 * Per-row stats/coverage load LAZILY via `IntersectionObserver` (rooted at the
 * scrollable pane) — {@link useArtifacts.requestStats} fires once a row
 * scrolls into view, so cost tracks the viewport (~5-8 rows) not the full
 * corpus (see that hook's doc for the live-proven devserver-saturation this
 * replaces). The observer stays DORMANT until the MAIN graph view leaves
 * `loading` — deferring the picker's own polish fetches past the graph's
 * critical bootstrap window (live-proven: firing both concurrently, even
 * viewport-bounded, delayed `graph_view` enough to blow sibling specs' 30s
 * timeouts under full test-suite concurrency).
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Spinner } from "@/components/ui/spinner";
import type { ArtifactRef, HyllaClient } from "@/lib/hylla";
import * as React from "react";
import { barBoxClass, useGraphBar, useGraphLayout } from "./graphLayout";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";

/** True iff `ref` is the currently active graph scope's artifact. */
function isActiveArtifact(
  scope: ReturnType<typeof useGraphStore.getState>["scope"],
  ref: ArtifactRef,
): boolean {
  return (
    scope !== null &&
    scope !== "Corpus" &&
    scope.Artifact.artifact_id === ref.artifact_id &&
    scope.Artifact.branch === ref.branch
  );
}

/**
 * Graph window artifact picker: `<section>` with a "Whole corpus" toggle plus
 * one row per artifact (name, node/edge counts, coverage bar). Clicking a row
 * (or the corpus toggle) switches `useGraphStore.scope` and re-fetches the
 * view; the active scope is highlighted via `aria-pressed`.
 */
export default function ArtifactPane({
  client,
}: {
  /** Injected client (tests); defaults to auto-detect. */
  client?: HyllaClient;
} = {}): React.ReactElement {
  const { rows, status, error, requestStats, selectArtifact, selectCorpus } =
    useArtifacts(client);
  const scope = useGraphStore((s) => s.scope);
  const graphStatus = useGraphStore((s) => s.status);
  const [mobileOpen, setMobileOpen] = React.useState(false);
  const { band } = useGraphLayout();
  const bar = useGraphBar();
  /** Closes the picker where it is a toggle's or the bar's box. */
  const closePicker = (): void => {
    setMobileOpen(false);
    bar.setOpen(null);
  };
  const phone = band === "phone";
  // Half the graph's height at most, not full: in the wide band this box
  // floats over the canvas, so a full-height one grows down across the
  // graph's own status column.
  const paneClass =
    band === "narrow"
      ? barBoxClass("artifacts", bar.open)
      : `${phone && !mobileOpen ? "hidden" : "flex"} fixed left-4 top-4 z-40 max-h-[50%] w-64 flex-col gap-2 overflow-y-auto rounded-md border bg-background/95 p-3 shadow-sm backdrop-blur`;
  // The main graph view has left its initial bootstrap window (ready/empty/
  // error all count — only `idle`/`loading` gate the picker's own fetches).
  const graphSettled = graphStatus !== "idle" && graphStatus !== "loading";

  const paneRef = React.useRef<HTMLElement | null>(null);
  const observerRef = React.useRef<IntersectionObserver | null>(null);
  const targetRefsRef = React.useRef<Map<Element, ArtifactRef>>(new Map());
  const requestStatsRef = React.useRef(requestStats);
  requestStatsRef.current = requestStats;

  // Create one observer per settled interval (see file doc). Rows come/go via
  // `observeRow`'s ref callback, which still registers targets in
  // `targetRefsRef` while gated.
  React.useEffect(() => {
    if (!graphSettled) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const ref = targetRefsRef.current.get(entry.target);
          if (ref) requestStatsRef.current(ref);
          observer.unobserve(entry.target); // one-shot: never re-fetch a seen row
        }
      },
      { root: paneRef.current, threshold: 0 },
    );
    observerRef.current = observer;
    // Rows that mounted (and registered themselves in `targetRefsRef`) WHILE
    // gated need a retroactive observe() now that the observer exists.
    for (const el of targetRefsRef.current.keys()) observer.observe(el);
    return () => {
      observer.disconnect();
      if (observerRef.current === observer) observerRef.current = null;
    };
  }, [graphSettled]);

  /**
   * Ref callback wiring one `<li>` into the target map (ALWAYS — even while
   * the observer is still gated by `graphSettled`, so the gate-open effect's
   * retroactive `observe()` pass has something to iterate) and the live
   * observer when one already exists.
   */
  function observeRow(ref: ArtifactRef): (el: HTMLLIElement | null) => void {
    return (el) => {
      if (!el) return;
      targetRefsRef.current.set(el, ref);
      observerRef.current?.observe(el);
    };
  }

  return (
    <>
      {phone && (
        <button
          type="button"
          className="fixed left-4 top-4 z-40 rounded-md border bg-background/95 px-3 py-2 text-label uppercase shadow-sm backdrop-blur"
          aria-controls="artifact-pane"
          aria-expanded={mobileOpen}
          onClick={() => setMobileOpen(true)}
          data-testid="artifact-pane-mobile-toggle"
        >
          Artifacts
        </button>
      )}
      <section
        ref={paneRef}
        id="artifact-pane"
        className={paneClass}
        aria-label="Artifact picker"
        data-testid="artifact-pane"
      >
        <div className="flex items-center justify-between">
          <h2 className="text-section text-muted-foreground">Artifacts</h2>
          {band !== "wide" && (
            <button
              type="button"
              className="rounded-sm px-2 py-1 text-label hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
              onClick={closePicker}
              data-testid="artifact-pane-mobile-close"
            >
              Close
            </button>
          )}
        </div>

        {status === "loading" && rows.length === 0 && (
          <div
            className="flex items-center gap-2 py-2 text-body text-muted-foreground"
            role="status"
          >
            <Spinner className="size-4" />
            Loading artifacts…
          </div>
        )}

        {status === "error" && (
          <Alert
            variant="destructive"
            data-tone="error"
            data-testid="artifact-pane-error"
          >
            <AlertTitle>Artifact list failed</AlertTitle>
            <AlertDescription>
              {error ?? "Failed to load artifacts."}
            </AlertDescription>
          </Alert>
        )}

        {status === "ready" && rows.length === 0 && (
          <p
            className="py-2 text-body text-muted-foreground"
            data-testid="artifact-pane-empty"
          >
            No artifacts ingested yet.
          </p>
        )}

        <Button
          type="button"
          variant={scope === "Corpus" ? "default" : "outline"}
          size="sm"
          aria-pressed={scope === "Corpus"}
          onClick={() => {
            closePicker();
            void selectCorpus();
          }}
          data-testid="artifact-scope-corpus"
        >
          Whole corpus
        </Button>

        <ul className="flex flex-col gap-2" data-testid="artifact-pane-list">
          {rows.map((row) => {
            const active = isActiveArtifact(scope, row.ref);
            const coveragePct =
              row.coverage === null
                ? null
                : Math.round(row.coverage.coverage_ratio * 100);
            return (
              <li
                key={`${row.ref.artifact_id}@${row.ref.branch}`}
                ref={observeRow(row.ref)}
              >
                <button
                  type="button"
                  aria-pressed={active}
                  onClick={() => {
                    closePicker();
                    void selectArtifact(row.ref);
                  }}
                  data-testid={`artifact-row-${row.ref.artifact_id}`}
                  className="flex w-full flex-col gap-1 rounded-md border px-2 py-1.5 text-left text-body transition-colors data-[active=true]:border-primary data-[active=true]:bg-accent hover:bg-accent"
                  data-active={active}
                >
                  <span className="truncate">{row.displayName}</span>
                  {/* "raw" prefix (not "nodes:") is deliberate: this is
                    `graph_stats.node_count`/`edge_count` — RAW storage counts
                    for the scope, NOT the decl-level `graph_view.node_total`
                    the canvas renders (a reduction; live-confirmed the two
                    diverge, e.g. corpus raw 60664 vs rendered 20248). Labeling
                    both "nodes" would silently conflate two different metrics
                    (the fail-loud rule) — "raw" flags the row as a
                    storage-scope indicator, not a preview of render totals. */}
                  <span
                    className="text-muted-foreground"
                    data-testid={`artifact-row-${row.ref.artifact_id}-counts`}
                  >
                    {row.stats === null
                      ? "raw nodes: — · raw edges: —"
                      : `raw nodes: ${row.stats.node_count} · raw edges: ${row.stats.edge_count}`}
                  </span>
                  {/* A structure-only artifact has no summaries by design, so a
                      0% bar would read as "not done yet". Say what it is. */}
                  {row.structuralOnly ? (
                    <span
                      className="text-muted-foreground"
                      data-testid={`artifact-row-${row.ref.artifact_id}-structural-only`}
                    >
                      Structure only: no summaries, no embeddings
                    </span>
                  ) : (
                    /* A bare percentage names no metric; the word is what makes
                      the number readable without the tooltip. */
                    <span className="flex items-center gap-2">
                      <span className="shrink-0 text-muted-foreground">
                        Summarised
                      </span>
                      <Progress
                        value={coveragePct ?? 0}
                        className="h-1.5"
                        aria-label={`Enrichment coverage for ${row.displayName}`}
                      />
                      <span
                        className="w-9 shrink-0 text-right tabular-nums text-muted-foreground"
                        data-testid={`artifact-row-${row.ref.artifact_id}-coverage`}
                      >
                        {coveragePct === null ? "—" : `${coveragePct}%`}
                      </span>
                    </span>
                  )}
                </button>
              </li>
            );
          })}
        </ul>
      </section>
    </>
  );
}
