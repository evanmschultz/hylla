/**
 * Artifact picker data hook — drains `listArtifacts`, LAZILY resolves
 * per-artifact `graph_stats` + `enrichment_coverage` (only for rows the
 * caller actually requests — see {@link requestStats}), and switches scope by
 * one write to {@link useGraphStore}: a pick. The active scope is read straight
 * off `useGraphStore` (single source of truth, never duplicated here).
 *
 * WHY LAZY (live-proven regression, not speculative): the shared dogfood
 * corpus accumulates ephemeral e2e-fixture artifacts over time (trust/growth
 * specs mint uniquely-named throwaway artifacts every run) — eagerly fanning
 * out `2*N` requests on every `/graph.html` load saturated the write-
 * serialized devserver enough to blow OTHER specs' 30s bootstrap timeouts,
 * even bounded/deferred. `ArtifactPane` calls {@link requestStats} only for
 * rows an `IntersectionObserver` reports visible, so cost tracks what a user
 * actually SEES (viewport-bounded, ~5-8 rows) rather than total corpus size.
 *
 * The list is read again on {@link reload}, with no poll of its own: the
 * picker calls it when the app stops waiting for its ingest, when the graph's
 * head moves and when the picker is opened from the bar.
 *
 * ONE OWNER: {@link useGraphData}'s poller is the only one that reads a graph
 * view. It sees the pick, reads the pressed artifact's view after the read
 * that runs now has ended, and shows its failure with Retry.
 */

import {
  type ArtifactRef,
  createHyllaClient,
  type EnrichmentCoverage,
  type GraphStats,
  type HyllaClient,
  type Scope,
} from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";
import { useGraphStore } from "./store";
import { POLL_INTERVAL_MS } from "./useGraphData";

/** One artifact-picker row: identity + best-effort stats/coverage. */
export interface ArtifactRow {
  ref: ArtifactRef;
  displayName: string;
  /** Its latest ingest was structure-only: it has no summaries and no embeddings. */
  structuralOnly: boolean;
  /** `null` until {@link requestStats} resolves for this row (never fetched, in flight, or failed). */
  stats: GraphStats | null;
  /** `null` until {@link requestStats} resolves for this row (never fetched, in flight, or failed). */
  coverage: EnrichmentCoverage | null;
  /** Why the newest counts read failed; `null` when it worked, or once the
   * row is queued for a new read. */
  statsError: string | null;
  /** Why the newest coverage read failed; `null` when it worked, or once the
   * row is queued for a new read. */
  coverageError: string | null;
}

/** Picker lifecycle — mirrors {@link GraphStatus} shape (idle/loading/ready/error). */
export type ArtifactsStatus = "idle" | "loading" | "ready" | "error";

/** Artifact-row identity key (matches `ArtifactRef` equality: `(artifact_id, branch)`). */
function rowKey(ref: ArtifactRef): string {
  return `${ref.artifact_id}@${ref.branch}`;
}

/** Best-effort human message from an unknown throw (no console-only errors). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** Max concurrent stats+coverage fetch-pairs — even viewport-bounded
 * (~5-8 rows), firing them all at once still bursts against the
 * write-serialized devserver (live-proven: blew sibling specs' 30s bootstrap
 * timeouts). A small queue smooths the burst without changing eventual cost. */
const MAX_INFLIGHT_STATS = 1;

/**
 * Fetches the artifact list, again on each {@link reload}, exposes an on-demand
 * `requestStats` for per-row polish data, and scope-switch actions that write
 * a pick to the graph store. Own client + `AbortController` (StrictMode
 * double-mount safe, same discipline as {@link useGraphData}).
 */
export function useArtifacts(client?: HyllaClient): {
  rows: ArtifactRow[];
  status: ArtifactsStatus;
  error: string | null;
  /** Idempotent, fire-and-forget: fetches stats+coverage for one row iff not
   * already requested. Safe to call repeatedly (e.g. every intersection tick). */
  requestStats: (ref: ArtifactRef) => void;
  /** Switches the graph view to one artifact's scope. */
  selectArtifact: (ref: ArtifactRef) => void;
  /** Switches the graph view to the whole-corpus scope. */
  selectCorpus: () => void;
  /** Reads the list again. The stats of the `stale` rows ("all", or the
   * named ones) are fetched again once they are in sight; the others keep
   * theirs. */
  reload: (stale: "all" | readonly ArtifactRef[]) => void;
} {
  const [rows, setRows] = useState<ArtifactRow[]>([]);
  const [status, setStatus] = useState<ArtifactsStatus>("idle");
  const [error, setError] = useState<string | null>(null);

  const clientRef = useRef<HyllaClient | null>(null);
  clientRef.current ??= client ?? createHyllaClient();
  const api = clientRef.current;

  // Keys already requested (in flight or settled) — de-dupes repeated
  // `requestStats` calls (an IntersectionObserver fires on every scroll tick
  // a row crosses the threshold, not just once).
  const requestedRef = useRef<Set<string>>(new Set());
  // Mirrors `ac` from the list-load effect for requestStats' own abort gate.
  const abortedRef = useRef(false);
  // Bounded worker queue (see MAX_INFLIGHT_STATS doc) — `queueRef` holds refs
  // awaiting a fetch slot; `inFlightRef` tracks the current slot count.
  const queueRef = useRef<ArtifactRef[]>([]);
  const inFlightRef = useRef(0);
  /** Counts the reads of the list asked for; each runs the load again. */
  const [reads, setReads] = useState(0);

  const reload = useCallback((stale: "all" | readonly ArtifactRef[]): void => {
    if (stale === "all") requestedRef.current.clear();
    else for (const ref of stale) requestedRef.current.delete(rowKey(ref));
    setReads((n) => n + 1);
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `reads` is the signal to read the list again
  useEffect(() => {
    const ac = new AbortController();
    let retry: ReturnType<typeof setTimeout> | null = null;
    // StrictMode double-invokes THIS effect (mount, cleanup, mount again) on
    // the SAME component instance — the cleanup below flips this true, so it
    // MUST be reset here on every (re-)run, else the surviving second mount's
    // `requestStats` calls would silently no-op forever (live-proven: this
    // exact bug froze every row at "—" despite 200-OK responses landing).
    abortedRef.current = false;
    async function load(): Promise<void> {
      setStatus("loading");
      setError(null);
      try {
        const artifacts = await api.listArtifacts();
        if (ac.signal.aborted) return;
        const fresh: ArtifactRow[] = artifacts.map((a) => ({
          ref: a.artifact,
          displayName: a.meta.display_name,
          structuralOnly: a.meta.structural_only === true,
          stats: null,
          coverage: null,
          statsError: null,
          coverageError: null,
        }));
        // A row read before keeps its stats until fresh ones arrive.
        setRows((prev) => {
          const before = new Map(prev.map((r) => [rowKey(r.ref), r]));
          return fresh.map((row) => {
            const was = before.get(rowKey(row.ref));
            return was === undefined
              ? row
              : {
                  ...row,
                  stats: was.stats,
                  coverage: was.coverage,
                  statsError: was.statsError,
                  coverageError: was.coverageError,
                };
          });
        });
        setStatus("ready");
      } catch (err) {
        if (ac.signal.aborted) return;
        setError(describeError(err));
        setStatus("error");
        // Re-arm: a one-shot load latches its alert forever, so a transient
        // devserver blip would leave a stale error the user can never clear.
        retry = setTimeout(() => void load(), POLL_INTERVAL_MS);
      }
    }
    void load();
    return () => {
      ac.abort();
      abortedRef.current = true;
      if (retry) clearTimeout(retry);
    };
  }, [api, reads]);

  /** Drains `queueRef` up to `MAX_INFLIGHT_STATS` concurrent fetch-pairs. */
  function pumpQueue(): void {
    while (
      inFlightRef.current < MAX_INFLIGHT_STATS &&
      queueRef.current.length > 0
    ) {
      const ref = queueRef.current.shift();
      if (!ref) break;
      inFlightRef.current += 1;
      void (async () => {
        try {
          const [statsResult, coverageResult] = await Promise.allSettled([
            api.graphStats({ Artifact: ref }),
            api.enrichmentCoverage(ref),
          ]);
          if (abortedRef.current) return;
          setRows((prev) =>
            prev.map((r) =>
              r.ref.artifact_id === ref.artifact_id &&
              r.ref.branch === ref.branch
                ? {
                    ...r,
                    stats:
                      statsResult.status === "fulfilled"
                        ? statsResult.value
                        : r.stats,
                    coverage:
                      coverageResult.status === "fulfilled"
                        ? coverageResult.value
                        : r.coverage,
                    // A failed read says why on its row; a dash alone reads
                    // as "not loaded yet".
                    statsError:
                      statsResult.status === "rejected"
                        ? describeError(statsResult.reason)
                        : null,
                    coverageError:
                      coverageResult.status === "rejected"
                        ? describeError(coverageResult.reason)
                        : null,
                  }
                : r,
            ),
          );
        } finally {
          inFlightRef.current -= 1;
          pumpQueue();
        }
      })();
    }
  }

  function requestStats(ref: ArtifactRef): void {
    const key = rowKey(ref);
    if (requestedRef.current.has(key)) return;
    requestedRef.current.add(key);
    // A reload forgets what was asked for, not the queue: a row still waiting
    // its turn is fetched fresh once, when that turn comes.
    if (queueRef.current.some((queued) => rowKey(queued) === key)) return;
    queueRef.current.push(ref);
    // An old reason must not stand beside a read that may now work.
    setRows((prev) =>
      prev.map((r) =>
        rowKey(r.ref) === key &&
        (r.statsError !== null || r.coverageError !== null)
          ? { ...r, statsError: null, coverageError: null }
          : r,
      ),
    );
    pumpQueue();
  }

  // The newest pick wins: the poller reads the scope the store holds.
  function switchTo(scope: Scope): void {
    useGraphStore.getState().pick(scope);
  }

  return {
    rows,
    status,
    error,
    requestStats,
    selectArtifact: (ref) => switchTo({ Artifact: ref }),
    selectCorpus: () => switchTo("Corpus"),
    reload,
  };
}
