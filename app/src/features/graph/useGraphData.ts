/**
 * Bootstraps + keeps live the graph window's data against the Hylla backend.
 * The ONLY reader of the backend for {@link useGraphStore}. One effect owns the
 * full lifecycle: scope resolution → `graph_view` fetch → cheap `graph_head`
 * poll that refetches the (expensive) view ONLY when the marker moves (F1 seam,
 * in `crates/hylla-fe-api/src/api.rs`). The packages field goes out only when on:
 * an older Mac app refuses a field it does not know. A pick in the artifact picker, the
 * page's Retry button and the bar's packages switch only write the store; this
 * hook sees each and reads.
 *
 * Default scope = the LARGEST artifact by `graph_head.node_count` (deterministic;
 * ties → first in listing order), NOT `list_artifacts()[0]` storage-order luck —
 * the "corpus scale" view must open on the real corpus, never a tiny fixture that
 * happens to sort first. A `?artifact_id=&branch=` URL pair overrides the default
 * (deep-link + lets isolated e2e pin a throwaway scope, never polluting the
 * shared corpus). A scope the person picks overrides both, even mid-bootstrap.
 *
 * RESILIENCE: the poller is ALWAYS armed (never gated on a clean bootstrap), and
 * ONE tick drives BOTH concerns — so a backend blip is never a permanent dead
 * page: a null scope re-attempts bootstrap, and a healthy `graph_head` while the
 * store shows a failed poll force-refetches to clear the alert even if the
 * marker did not move. A view read the core could not be reached for
 * recovers the same way, but only once for each head: a read at the same
 * head that is dropped again waits for Retry or a head move, since a core
 * whose head answers is not away. A graph READ the core failed is different: it is heavy, so it is
 * shown with a Retry button, and the poller starts it again by itself only
 * once for each head it has not failed at.
 *
 * ONE READ AT A TIME: a read holds the client's slot until the call itself
 * ends, even after the page stopped waiting for its answer. A slow read is
 * said as still loading, and after {@link GRAPH_VIEW_LIMIT_MS} as an error
 * that names it still running; its late view is used. A Retry or a pick
 * meanwhile is served when it ends.
 *
 * StrictMode (React 19 double-mount): the effect is idempotent
 * and its cleanup is exact — `AbortController` gates every post-await store
 * write so an aborted (first) mount can never write, and only the surviving
 * mount keeps its interval, so exactly ONE poll chain runs at steady state.
 * (The abort gates STORE WRITES, not the fetch bytes: the client surface takes
 * no signal, so an in-flight view download from an aborted mount still lands;
 * the next mount joins it when it reads the same scope, else waits for its
 * end, so two never run at once.)
 */

import {
  type ArtifactRef,
  createHyllaClient,
  GRAPH_VIEW_LIMIT_MS,
  type GraphHead,
  type GraphViewQuery,
  type HyllaClient,
  HyllaClientError,
  type Scope,
} from "@/lib/hylla";
import type { GraphReadTiming } from "@/lib/hylla/compactGraph";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { useEffect } from "react";
import { useGraphStore } from "./store";

/** Poll cadence for the cheap growth marker (F1). ~2s per the acceptance. */
export const POLL_INTERVAL_MS = 2000;

/** How a graph read ended: its view, or its error. */
type ReadOutcome = Awaited<
  ReturnType<HyllaClient["graphViewWatched"]>["settled"]
> & { timing?: GraphReadTiming };

/** A `graph_view` call the core runs now. */
interface RunningRead {
  /** The query it reads, as text: a read of the same query joins it. */
  key: string;
  /** When it began, in ms since the epoch. */
  since: number;
  /** Resolves when the wait for its answer ran out while it still runs. */
  stall: Promise<void>;
  /** Its end: the client's `settled`, which always ends and never rejects. */
  end: Promise<ReadOutcome>;
}

/**
 * The graph read each client has running on the core. One client is one
 * reader of one database, so a second read beside the first only queues
 * behind it there. An entry stays until the call itself ends, or the client
 * gives it up, so every wait on one is bounded.
 */
const runningReads = new WeakMap<HyllaClient, RunningRead>();

/** The graph page's client when none is given: one, so every mount of the page
 * shares one running read. */
let pageClient: HyllaClient | null = null;

function defaultClient(): HyllaClient {
  pageClient ??= createHyllaClient();
  return pageClient;
}

/** True for the error a deadline raises: the wait ended, maybe not the read. */
function isDeadline(err: unknown): boolean {
  return err instanceof HyllaClientError && err.timeoutMs !== undefined;
}

/** What the page says of a read that has run for {@link GRAPH_VIEW_LIMIT_MS}. */
const OVERDUE =
  `The graph is taking longer than ${GRAPH_VIEW_LIMIT_MS / 1000} s. ` +
  "It is still loading in the background.";

/** What the page says when it has waited {@link GRAPH_VIEW_LIMIT_MS} for an
 * earlier read to end before its own can start. */
const OVERDUE_WAITING =
  `The graph is taking longer than ${GRAPH_VIEW_LIMIT_MS / 1000} s. ` +
  "It waits for an earlier read to end.";

/** The seconds after which the transport gave the read up, when it gave up a
 * read that ran past {@link GRAPH_VIEW_LIMIT_MS}, else `null`. A deadline of
 * the HTTP leg is shorter, and ends a read that may simply have failed. */
function givenUpAfter(err: unknown): number | null {
  if (!(err instanceof HyllaClientError) || err.timeoutMs === undefined)
    return null;
  return err.timeoutMs > GRAPH_VIEW_LIMIT_MS ? err.timeoutMs / 1000 : null;
}

/** True when the read failed because the core could not be reached at all:
 * the request got no answer (the connection was refused or the fetch threw),
 * or the phone's link was down before the call left the phone. A deadline is
 * not this, nor an answer that began and then stalled or broke, nor a link
 * that dropped under a call already sent: the core may still run the read.
 * The desktop's own leg has no such kind; its failures carry the core's
 * words. */
function coreAway(err: unknown): boolean {
  if (!(err instanceof HyllaClientError)) return unsentOnLink(err);
  if (err.timeoutMs !== undefined || err.responded) return false;
  return err.kind === "network" || unsentOnLink(err.cause);
}

/** True for a link failure of a call that never left the phone. */
function unsentOnLink(err: unknown): boolean {
  return isLinkFailure(err) && neverSent(err);
}

/** Starts `query`'s read on the core and holds the client's read slot for it
 * until the call ends. */
function startRead(
  api: HyllaClient,
  query: GraphViewQuery,
  key: string,
): RunningRead | ReadOutcome {
  let call: ReturnType<HyllaClient["graphViewWatched"]>;
  try {
    call = api.graphViewWatched(query);
  } catch (error) {
    return { ok: false, error };
  }
  let ended = false;
  void call.settled.then(
    () => {
      ended = true;
    },
    () => {
      ended = true;
    },
  );
  let markStall!: () => void;
  const stall = new Promise<void>((resolve) => {
    markStall = resolve;
  });
  // HTTP builds its answer from the read's end, so its deadline arrives with
  // `ended` set: that read is over, not stalled.
  call.answer.then(undefined, (error: unknown) => {
    if (isDeadline(error) && !ended) markStall();
  });
  const end = call.settled.then(
    (outcome) => ({ ...outcome, timing: call.timing }),
    (error: unknown): ReadOutcome => ({ ok: false, error }),
  );
  const read: RunningRead = { key, since: Date.now(), stall, end };
  runningReads.set(api, read);
  void end.finally(() => {
    if (runningReads.get(api) === read) runningReads.delete(api);
  });
  return read;
}

/** What a graph read tells its caller as it goes. */
interface ReadSteps {
  /** An earlier read of another query holds the slot; the wait began at
   * `since` (ms since the epoch). */
  waiting(since: number): void;
  /** The page waits on the read from `since`; `stalled` when it waited for
   * an earlier read first. */
  started(since: number, stalled: boolean): void;
  /** The wait for the answer ran out while the read still runs. */
  stalled(since: number): void;
  /** The page has waited {@link GRAPH_VIEW_LIMIT_MS} and the read still
   * runs; `waiting` while it still waits for an earlier read to end. */
  overdue(waiting: boolean): void;
}

/** Marks the caller gone: its read is no longer the page's. */
const LEFT = Symbol("left");

/**
 * Reads one `graph_view`, never beside another read of the same client. A read
 * of the same query that runs now is joined, and its view used. A read of
 * another query is waited for to its end, then this one starts. Every wait
 * ends when the read ends or the client gives it up, or at once when `left`
 * resolves. The notice clock runs from the start of the page's wait, the wait
 * for an earlier read included; the client's own give-up runs from the start
 * of this read's call.
 *
 * @returns how the read ended, or {@link LEFT}; it never rejects.
 */
async function readGraphView(
  api: HyllaClient,
  query: GraphViewQuery,
  steps: ReadSteps,
  left: Promise<typeof LEFT>,
): Promise<ReadOutcome | typeof LEFT> {
  const key = JSON.stringify(query);
  let waitedSince: number | null = null;
  let waiting = false;
  let done = false;
  let overdue: ReturnType<typeof setTimeout> | undefined;
  const noticeFrom = (since: number) => {
    overdue ??= setTimeout(
      () => {
        if (!done) steps.overdue(waiting);
      },
      Math.max(0, since + GRAPH_VIEW_LIMIT_MS - Date.now()),
    );
  };
  try {
    let read: RunningRead;
    for (;;) {
      const running = runningReads.get(api);
      if (running === undefined) {
        const started = startRead(api, query, key);
        if ("ok" in started) return started;
        read = started;
        break;
      }
      if (running.key === key) {
        read = running;
        break;
      }
      if (waitedSince === null) {
        waitedSince = Date.now();
        waiting = true;
        steps.waiting(waitedSince);
        noticeFrom(waitedSince);
      }
      if ((await Promise.race([running.end, left])) === LEFT) return LEFT;
    }
    waiting = false;
    const since = waitedSince ?? read.since;
    steps.started(since, waitedSince !== null);
    noticeFrom(since);
    void read.stall.then(() => {
      if (!done) steps.stalled(since);
    });
    return await Promise.race([read.end, left]);
  } finally {
    done = true;
    clearTimeout(overdue);
  }
}

/** Best-effort human message from an unknown throw (no console-only errors). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** True iff both name the same scope. */
function sameScope(a: Scope | null, b: Scope | null): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** True iff any of the three growth fields moved vs the last marker. */
function headMoved(next: GraphHead, prev: GraphHead | null): boolean {
  return (
    prev === null ||
    next.node_count !== prev.node_count ||
    next.edge_count !== prev.edge_count ||
    next.max_snapshot !== prev.max_snapshot
  );
}

/**
 * Parsed `?artifact_id=&branch=` deep-link. THREE outcomes, all fail-loud —
 * NEVER silently coerce a malformed/unknown deep-link into a default pick or a
 * lying "ingest first" empty state (no silent coercion, never a false empty):
 *  - `none`: neither param present → use the default largest-artifact pick.
 *  - `partial`: exactly one present → malformed deep-link (`branch` is a
 *    mandatory non-empty part of `ArtifactRef`) → surface an error, don't guess.
 *  - `override`: both present → a candidate scope, still validated for EXISTENCE
 *    against `list_artifacts` before use (a missing artifact's `graph_head`
 *    returns a zero-marker that would masquerade as an empty corpus).
 * WHY the override: deep-link to a specific artifact AND let isolated e2e growth
 * tests pin a throwaway scope instead of mutating the shared corpus/fixture.
 */
type UrlScope =
  | { kind: "none" }
  | { kind: "partial"; missing: "artifact_id" | "branch" }
  | { kind: "override"; ref: ArtifactRef };

function scopeFromUrl(): UrlScope {
  if (typeof window === "undefined") return { kind: "none" };
  const params = new URLSearchParams(window.location.search);
  const artifactId = params.get("artifact_id");
  const branch = params.get("branch");
  if (artifactId === null && branch === null) return { kind: "none" };
  if (!artifactId) return { kind: "partial", missing: "artifact_id" };
  if (!branch) return { kind: "partial", missing: "branch" };
  return { kind: "override", ref: { artifact_id: artifactId, branch } };
}

/**
 * Runs the graph data lifecycle. Reads/writes the store via `getState()` (not
 * selectors) so it never re-subscribes and its single effect stays `[]`-stable.
 *
 * @param client optional injected client (tests pin an HTTP transport); defaults
 *   to the auto-detected transport (Tauri in the shell, HTTP to the devserver).
 */
export function useGraphData(client?: HyllaClient): void {
  // Effect owns its own client + full lifecycle; re-running on `client` identity
  // would spawn duplicate poll chains, so the dep array is intentionally `[]`.
  // biome-ignore lint/correctness/useExhaustiveDependencies: intentional `[]` — see above.
  useEffect(() => {
    const api = client ?? defaultClient();
    const store = useGraphStore.getState;
    const ac = new AbortController();
    let timer: ReturnType<typeof setInterval> | null = null;
    let inFlight = false;
    // A pick or a Retry came while a tick ran: run one more right after it.
    let again = false;
    // The next step reads the view whatever the head says: on mount (a
    // remount finds the old head in the store) and after Retry.
    let readWanted = true;
    // True while this mount waits on a graph read: a Retry then is served by
    // that read's end, never by a second read.
    let reading = false;
    // True while the shown error is a view read the core could not be
    // reached for: only then is the next read at an unmoved head the one
    // automatic re-read of that head. A failed head poll clears it.
    let awayRead = false;
    // Picks made before this mount belong to an earlier page: they neither
    // stop this mount's bootstrap nor override its URL link.
    const picksAtMount = store().picks;
    // True once bootstrap resolved a scope (URL override, else largest
    // artifact) into the store, or the person picked one. The store holds the
    // one scope and the one head marker, so the poller always follows the
    // pressed artifact. The whole-`Corpus` scope holds ONLY corpus-scoped
    // concept nodes on the storage side (code/decl nodes are artifact-scoped) so
    // a `Corpus` view is empty — the graph window shows one artifact's
    // decl-level graph. `graph_head` is polled at the store's scope so a refetch
    // fires exactly when THAT view's data moved (its counts OR max_snapshot — the
    // latter advances on any forward ingest). A bootstrap that has not finished
    // is retried on the next tick (transient-failure recovery).
    let booted = false;

    /** Resolves once `current` turns false: the read's scope is no longer
     * the page's, or the mount is gone. */
    function whenLeft(current: () => boolean): {
      left: Promise<typeof LEFT>;
      stop: () => void;
    } {
      let stop = () => {};
      const left = new Promise<typeof LEFT>((resolve) => {
        const check = () => {
          if (!current()) resolve(LEFT);
        };
        const unsubscribe = useGraphStore.subscribe(check);
        ac.signal.addEventListener("abort", check);
        stop = () => {
          unsubscribe();
          ac.signal.removeEventListener("abort", check);
        };
        check();
      });
      return { left, stop };
    }

    /** Reads `scope`'s view at `head`, and writes what it read while
     * `scope` is still the store's scope. `recovery` marks the one read
     * again by itself at an unmoved head after the core seemed away. */
    async function refetchView(
      scope: Scope,
      head: GraphHead,
      recovery = false,
    ): Promise<void> {
      // A view read with packages, or without, is no longer the page's once
      // the switch moves: the move reads again.
      const includePackages = store().includePackages;
      const current = () =>
        !ac.signal.aborted &&
        sameScope(store().scope, scope) &&
        store().includePackages === includePackages;
      const { left, stop } = whenLeft(current);
      // The overdue words, once said: each later step of this read keeps them.
      let late: string | undefined;
      reading = true;
      try {
        // Concepts ride THIS call rather than a surface of their own: `graph_view`
        // is already in the remote RPC relay table, so ConceptPane works on the
        // phone by construction. A bespoke command would have to be relayed too,
        // and one that is not relayed leaves the phone with no concepts, silently.
        const outcome = await readGraphView(
          api,
          {
            scope,
            kinds: [],
            ...(includePackages ? { include_packages: true } : {}),
            include_concept_groups: true,
          },
          {
            waiting: (since) => {
              if (current())
                store().setRead({
                  since,
                  stalled: true,
                  waiting: true,
                  overdue: late,
                });
            },
            started: (since, stalled) => {
              if (!current()) return;
              store().setRead({ since, stalled, overdue: late });
              // Its own read runs now: the words say so, heard once more.
              if (late !== undefined) {
                late = OVERDUE;
                store().setOverdue(late);
              }
            },
            stalled: (since) => {
              if (current())
                store().setRead({ since, stalled: true, overdue: late });
            },
            overdue: (waiting) => {
              if (!current()) return;
              late = waiting ? OVERDUE_WAITING : OVERDUE;
              store().setOverdue(late);
            },
          },
          left,
        );
        // A pick of another scope while this read ran made it the view of a
        // scope no longer shown; the pick's own read follows.
        if (outcome === LEFT || !current()) return;
        // A pick of this same scope dropped the head; this read serves it,
        // whatever its end, so the next poll sees no move.
        if (store().head === null) store().setHead(head);
        if (!outcome.ok) {
          // A refresh given up keeps the shown view; a first load has none.
          const after = givenUpAfter(outcome.error);
          const shown = store().status === "ready" && store().view !== null;
          // A core that could not be reached failed no read: the next
          // healthy head reads again, as after a failed poll. Once per head:
          // a core whose head answers but whose read is dropped again is
          // not away, and a panicking view handler would loop.
          if (after === null || !shown) {
            const away = coreAway(outcome.error);
            awayRead = away;
            store().setError(describeError(outcome.error), recovery || !away);
          } else
            store().setGivenUp(
              `the graph read was given up after ${after} s; this view may be old`,
            );
          return;
        }
        store().setView(outcome.view, outcome.timing);
      } finally {
        reading = false;
        stop();
      }
    }

    // Resolves the scope + seeds head/view. Idempotent: safe to retry after a
    // transient failure (a partial run leaves `booted` false → next tick
    // retries). A pick made while it runs wins: it stops without a write.
    async function bootstrap(): Promise<void> {
      const picked = () => ac.signal.aborted || store().picks !== picksAtMount;
      const urlScope = scopeFromUrl();
      let scope: Scope;
      let head: GraphHead;
      if (urlScope.kind === "partial") {
        // Malformed deep-link — surface it, never silently fall back to the
        // default pick (that would hide a broken bookmark/link).
        store().setLinkError(
          `Incomplete graph scope link: "${urlScope.missing}" is missing. ` +
            "Both artifact_id and branch are required.",
        );
        return;
      }
      // list_artifacts serves BOTH the default largest-artifact pick AND the
      // existence check for an override, so fetch it on both paths.
      const artifacts = await api.listArtifacts();
      if (picked()) return;
      if (urlScope.kind === "override") {
        const target = urlScope.ref;
        const known = artifacts.some(
          (a) =>
            a.artifact.artifact_id === target.artifact_id &&
            a.artifact.branch === target.branch,
        );
        if (!known) {
          // Unknown override → fail loud. A missing artifact's graph_head is a
          // zero-marker that would otherwise render a false "ingest first"
          // surface on a fully-populated corpus (never-false-empty).
          store().setLinkError(
            `Unknown graph scope "${target.artifact_id}@${target.branch}" — ` +
              "not in the ingested corpus.",
          );
          return;
        }
        scope = { Artifact: target };
        store().setScope(scope);
        head = await api.graphHead(scope);
        if (picked()) return;
      } else {
        if (artifacts.length === 0) {
          // No corpus yet → explicit "ingest first", never a blank canvas.
          store().setEmpty();
          return;
        }
        // Pick the largest artifact by node_count. `graph_head` is O(1) so
        // probing each is cheap (bounded by artifact count); reuse the winning
        // head as the initial marker (no redundant refetch).
        let bestScope: Scope = { Artifact: artifacts[0].artifact };
        let bestHead = await api.graphHead(bestScope);
        if (picked()) return;
        for (let i = 1; i < artifacts.length; i += 1) {
          const candidate: Scope = { Artifact: artifacts[i].artifact };
          const candidateHead = await api.graphHead(candidate);
          if (picked()) return;
          if (candidateHead.node_count > bestHead.node_count) {
            bestScope = candidate;
            bestHead = candidateHead;
          }
        }
        scope = bestScope;
        head = bestHead;
        store().setScope(scope);
      }
      store().setHead(head);
      booted = true;
      await refetchView(scope, head);
    }

    // One step: bootstrap-retry OR the steady-state poll.
    async function step(): Promise<void> {
      const { picks, retries } = store();
      const forced = readWanted;
      readWanted = false;
      try {
        // The person's pick stands in for the default scope.
        if (picks !== picksAtMount) booted = true;
        const scope = store().scope;
        if (!booted || scope === null) {
          // Bootstrap never completed (backend blip at load / empty corpus).
          // Retry so a recovered backend re-arms the page — never a dead page.
          await bootstrap();
          return;
        }
        // The head is light, so it is read even after a failed view read.
        const head = await api.graphHead(scope);
        // A pick while the head was read moved the scope on: this head belongs
        // to the artifact no longer pressed.
        if (ac.signal.aborted || !sameScope(store().scope, scope)) return;
        // A failed view read is read again by itself only when the head moved
        // past the head it failed at: one read per head value, never a loop.
        const moved = headMoved(head, store().head);
        // Recover from a transient poll failure, or a read the core could not
        // be reached for: a healthy head after such an error MUST clear the
        // alert even when the marker did not move (the only other path back to
        // ready is a data delta, which may never come). Only the re-read after
        // an away view read is the head's one automatic re-read.
        const recovering = store().status === "error" && !store().failedRead;
        if (forced || moved || recovering) {
          store().setHead(head);
          await refetchView(
            scope,
            head,
            recovering && awayRead && !forced && !moved,
          );
        }
      } catch (err) {
        // A pick or a Retry while this step ran owns the page; its own step
        // follows. A failed graph read stays shown as it is: a failed head
        // read must not clear its mark, or the next healthy head would start
        // the heavy read again with no Retry.
        const state = store();
        if (
          !ac.signal.aborted &&
          state.picks === picks &&
          state.retries === retries &&
          !(state.status === "error" && state.failedRead)
        ) {
          awayRead = false;
          state.setError(describeError(err));
        }
      }
    }

    // `inFlight` collapses overlapping interval ticks so the chain never fans
    // out; a pick or a Retry runs one more step at once instead.
    async function tick(): Promise<void> {
      if (inFlight || ac.signal.aborted) return;
      inFlight = true;
      try {
        do {
          again = false;
          await step();
        } while (again && !ac.signal.aborted);
      } finally {
        inFlight = false;
      }
    }

    function kick(): void {
      if (inFlight) again = true;
      else void tick();
    }

    const unsubscribe = useGraphStore.subscribe((now, before) => {
      // A Retry while this mount waits on a read is served by that read.
      if (now.retries !== before.retries && !reading) readWanted = true;
      if (now.includePackages !== before.includePackages) readWanted = true;
      if (
        now.retries !== before.retries ||
        now.picks !== before.picks ||
        now.includePackages !== before.includePackages
      )
        kick();
    });

    store().setLoading();
    // Kick the first attempt immediately, then poll. Arming ALWAYS (even before
    // bootstrap resolves) is what makes a load-time backend blip recoverable.
    void tick();
    timer = setInterval(() => void tick(), POLL_INTERVAL_MS);

    return () => {
      ac.abort();
      unsubscribe();
      if (timer) clearInterval(timer);
    };
    // Intentionally `[]`: the effect owns its own client + lifecycle and must
    // NOT restart on re-render (that would spawn duplicate poll chains).
  }, []);
}
