/**
 * Artifact picker (FE3) — lists every ingested artifact (+ a whole-corpus
 * option) with live `graph_stats`/`enrichment_coverage`, and drives
 * {@link useGraphStore.scope} via {@link useArtifacts}'s scope-switch actions.
 * Always mounted, as {@link IngestLauncher} is, so it is reachable in every
 * {@link GraphPage} lifecycle state: the first box of the wide band's docked
 * column, and behind its bar button in the narrow and phone bands. In a frame
 * the box's place draws its title and Close; drawn alone it titles itself.
 *
 * Coverage renders `Math.round(ratio * 100)` — `0` is a HONEST reading (empty
 * scope or zero summarized nodes, `hylla_fe_api::EnrichmentCoverage` docs
 * `coverage_ratio` as `0` for an empty scope), never `NaN`/blank: `stats`/
 * `coverage` being `null` (never requested, in flight, or failed for that one
 * row) renders an explicit "—" placeholder instead of a stale/misleading
 * number, and a failed read names its reason on the row.
 *
 * Per-row stats/coverage load LAZILY via `IntersectionObserver` (against the
 * viewport, which the scrolling column or box around the pane clips) — {@link useArtifacts.requestStats} fires once a row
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
import { InHost, useGraphBar, useGraphHosts } from "./graphLayout";
import { useGraphStore } from "./store";
import { type ArtifactRow, useArtifacts } from "./useArtifacts";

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

/** The branches of one artifact, in the order the list gives them. */
interface ArtifactGroup {
  artifactId: string;
  displayName: string;
  rows: ArtifactRow[];
}

/** Groups the rows by `artifact_id`, each group where its first row stands. */
function groupByArtifact(rows: readonly ArtifactRow[]): ArtifactGroup[] {
  const groups = new Map<string, ArtifactGroup>();
  for (const row of rows) {
    const id = row.ref.artifact_id;
    const group = groups.get(id);
    if (group) group.rows.push(row);
    else
      groups.set(id, {
        artifactId: id,
        displayName: row.displayName,
        rows: [row],
      });
  }
  return [...groups.values()];
}

/**
 * Graph window artifact picker: `<section>` with a "Whole corpus" toggle plus
 * one list per artifact, one row per branch (branch name, node/edge counts,
 * coverage bar); the artifact's name stands once above several branches and
 * beside the branch of a lone one. Clicking a row
 * (or the corpus toggle) switches `useGraphStore.scope` and re-fetches the
 * view; the active scope is highlighted via `aria-pressed`.
 */
export default function ArtifactPane({
  client,
}: {
  /** Injected client (tests); defaults to auto-detect. */
  client?: HyllaClient;
} = {}): React.ReactNode {
  const {
    rows,
    status,
    error,
    requestStats,
    selectArtifact,
    selectCorpus,
    reload,
  } = useArtifacts(client);
  const scope = useGraphStore((s) => s.scope);
  const graphStatus = useGraphStore((s) => s.status);
  const head = useGraphStore((s) => s.head);
  // In a frame the box's place draws its title and its Close.
  const framed = useGraphHosts() !== null;
  const bar = useGraphBar();
  /** Closes the picker where it is the bar's box; its button takes focus. */
  const closePicker = (): void => bar.closeBox();
  const groupIdPrefix = React.useId();
  // The main graph view has left its initial bootstrap window (ready/empty/
  // error all count — only `idle`/`loading` gate the picker's own fetches).
  const graphSettled = graphStatus !== "idle" && graphStatus !== "loading";

  // The list has no poll of its own. It is read again on the signals the page
  // already has: the app stops waiting for its ingest, which is when the
  // ingest ended or when the wait ran out; the graph's head moves, in any
  // scope; and the picker is opened from the bar. An ingest that outlives the
  // wait, of an artifact the graph does not draw, moves no head the page
  // watches: its artifact shows up when the picker is opened, or with the
  // next head move. A moved head of one artifact makes only its stats stale;
  // of the whole corpus, every row's.
  const ingesting = bar.ingestRun;
  const wasIngestingRef = React.useRef(ingesting);
  React.useEffect(() => {
    const was = wasIngestingRef.current;
    wasIngestingRef.current = ingesting;
    if (was && !ingesting) reload("all");
  }, [ingesting, reload]);
  const lastHeadRef = React.useRef(head);
  React.useEffect(() => {
    if (lastHeadRef.current === head) return;
    lastHeadRef.current = head;
    if (head === null) return;
    const { scope } = useGraphStore.getState();
    reload(scope === null || scope === "Corpus" ? "all" : [scope.Artifact]);
  }, [head, reload]);
  const pickerOpen = bar.open === "artifacts";
  const wasOpenRef = React.useRef(pickerOpen);
  React.useEffect(() => {
    const was = wasOpenRef.current;
    wasOpenRef.current = pickerOpen;
    if (!was && pickerOpen) reload("all");
  }, [pickerOpen, reload]);

  // A drawn graph of an artifact the list does not hold means the list is
  // older than the graph: it is read once more, and never says "none".
  const drawnArtifact =
    graphStatus === "ready" && scope !== null && scope !== "Corpus"
      ? scope.Artifact
      : null;
  const listMissesDrawn =
    drawnArtifact !== null &&
    status === "ready" &&
    !rows.some((row) => isActiveArtifact(scope, row.ref));
  const askedForRef = React.useRef<string | null>(null);
  React.useEffect(() => {
    if (!listMissesDrawn || drawnArtifact === null) return;
    const key = `${drawnArtifact.artifact_id}@${drawnArtifact.branch}`;
    if (askedForRef.current === key) return;
    askedForRef.current = key;
    reload([]);
  }, [listMissesDrawn, drawnArtifact, reload]);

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
      { root: null, threshold: 0 },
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

  /**
   * One branch's row. In a group of several the artifact's name stands above
   * the rows, so a row shows only its branch; alone, a row shows both.
   */
  function renderRow(row: ArtifactRow, inGroup: boolean): React.ReactNode {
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
            selectArtifact(row.ref);
          }}
          data-testid={`artifact-row-${row.ref.artifact_id}`}
          className="flex w-full flex-col gap-1 rounded-md border px-2 py-1.5 text-left text-body transition-colors data-[active=true]:border-primary data-[active=true]:bg-accent hover:bg-accent"
          data-active={active}
          data-branch={row.ref.branch}
        >
          <span className="flex min-w-0 items-baseline gap-2">
            {!inGroup && (
              <span className="min-w-0 truncate">{row.displayName}</span>
            )}
            <span
              className={
                inGroup
                  ? "min-w-0 truncate"
                  : "max-w-1/2 shrink-0 truncate text-muted-foreground"
              }
              data-testid={`artifact-row-${row.ref.artifact_id}-branch`}
            >
              {row.ref.branch}
            </span>
          </span>
          {/* "raw" prefix (not "nodes:") is deliberate: this is
            `graph_stats.node_count`/`edge_count` — RAW storage counts
            for the scope, NOT the decl-level `graph_view.node_total`
            the canvas renders, which is a reduction and usually far
            smaller. Labeling both "nodes" would silently conflate two
            different metrics (the fail-loud rule) — "raw" flags the row
            as a storage-scope indicator, not a preview of render totals. */}
          <span
            className="text-muted-foreground"
            data-testid={`artifact-row-${row.ref.artifact_id}-counts`}
          >
            {row.stats === null
              ? "raw nodes: — · raw edges: —"
              : `raw nodes: ${row.stats.node_count} · raw edges: ${row.stats.edge_count}`}
          </span>
          {row.statsError !== null && (
            <span
              className="min-w-0 break-words line-clamp-2 text-destructive"
              data-testid={`artifact-row-${row.ref.artifact_id}-stats-error`}
            >
              Counts failed: {row.statsError}
            </span>
          )}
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
              <span className="shrink-0 text-muted-foreground">Summarised</span>
              <Progress
                value={coveragePct ?? 0}
                className="h-1.5"
                aria-label={`Enrichment coverage for ${row.displayName}, branch ${row.ref.branch}`}
              />
              <span
                className="w-9 shrink-0 text-right tabular-nums text-muted-foreground"
                data-testid={`artifact-row-${row.ref.artifact_id}-coverage`}
              >
                {coveragePct === null ? "—" : `${coveragePct}%`}
              </span>
            </span>
          )}
          {!row.structuralOnly && row.coverageError !== null && (
            <span
              className="min-w-0 break-words line-clamp-2 text-destructive"
              data-testid={`artifact-row-${row.ref.artifact_id}-coverage-error`}
            >
              Coverage failed: {row.coverageError}
            </span>
          )}
        </button>
      </li>
    );
  }

  return (
    <InHost part="artifacts">
      <section
        id="artifact-pane"
        className="flex min-h-0 flex-col gap-2"
        aria-label="Artifact picker"
        data-testid="artifact-pane"
      >
        {!framed && (
          <h2 className="text-section text-muted-foreground">Artifacts</h2>
        )}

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

        {status === "ready" && rows.length === 0 && drawnArtifact === null && (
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
            selectCorpus();
          }}
          data-testid="artifact-scope-corpus"
        >
          Whole corpus
        </Button>

        <div className="flex flex-col gap-2" data-testid="artifact-pane-list">
          {groupByArtifact(rows).map((group) => {
            const many = group.rows.length > 1;
            const labelId = `${groupIdPrefix}-${group.artifactId}`;
            return (
              <div key={group.artifactId} className="flex flex-col gap-1">
                {/* One branch carries the name on its own row; several share
                    it once, above their rows. */}
                {many && (
                  <p id={labelId} className="truncate text-body">
                    {group.displayName}
                  </p>
                )}
                <ul
                  aria-label={many ? undefined : group.displayName}
                  aria-labelledby={many ? labelId : undefined}
                  className={
                    many
                      ? "flex flex-col gap-1 border-l pl-2"
                      : "flex flex-col gap-1"
                  }
                  data-testid={`artifact-group-${group.artifactId}`}
                >
                  {group.rows.map((row) => renderRow(row, many))}
                </ul>
              </div>
            );
          })}
        </div>
      </section>
    </InHost>
  );
}
