/**
 * Bootstraps + keeps live the graph window's data against the Hylla backend.
 * The ONLY writer of {@link useGraphStore}. One effect owns the full lifecycle:
 * scope resolution → `graph_view` fetch → cheap `graph_head` poll that refetches
 * the (expensive) view ONLY when the marker moves (F1 seam,
 * `crates/hylla-fe-api/src/api.rs:64-70`).
 *
 * Default scope = the LARGEST artifact by `graph_head.node_count` (deterministic;
 * ties → first in listing order), NOT `list_artifacts()[0]` storage-order luck —
 * the "corpus scale" view must open on the real corpus, never a tiny fixture that
 * happens to sort first. A `?artifact_id=&branch=` URL pair overrides the default
 * (deep-link + lets isolated e2e pin a throwaway scope, never polluting the
 * shared corpus). A scope picker UI is a later unit.
 *
 * RESILIENCE: the poller is ALWAYS armed (never gated on a clean bootstrap), and
 * ONE tick drives BOTH concerns — so a backend blip is never a permanent dead
 * page: a null scope re-attempts bootstrap, and a healthy `graph_head` while the
 * store is in `error` force-refetches to clear the alert even if the marker did
 * not move.
 *
 * StrictMode (React 19 double-mount): the effect is idempotent
 * and its cleanup is exact — `AbortController` gates every post-await store
 * write so an aborted (first) mount can never write, and only the surviving
 * mount keeps its interval, so exactly ONE poll chain runs at steady state.
 * (The abort gates STORE WRITES, not the fetch bytes: the client surface takes
 * no signal, so an in-flight view download from an aborted mount still lands but
 * is discarded — dev-only double-fetch, never a duplicate steady-state chain.)
 */

import {
  type ArtifactRef,
  createHyllaClient,
  type GraphHead,
  type HyllaClient,
  type Scope,
} from "@/lib/hylla";
import { useEffect } from "react";
import {
  type GraphRequestOwner,
  graphHeadRequestCurrent,
  graphRequestOwner,
  graphViewDisplayPending,
  publishGraphView,
  retainGraphViewer,
} from "./graphRequestOwner";
import { useGraphStore } from "./store";

/** Poll cadence for the cheap growth marker (F1). ~2s per the acceptance. */
export const POLL_INTERVAL_MS = 2000;

/** Best-effort human message from an unknown throw (no console-only errors). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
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
 * lying "ingest first" empty state (SPEC §1.1.22 no-silent, never-false-empty):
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
    const api = client ?? createHyllaClient();
    const releaseViewer = retainGraphViewer();
    const ac = new AbortController();
    let timer: ReturnType<typeof setInterval> | null = null;
    let inFlight: GraphRequestOwner | null = null;
    let lastHead: GraphHead | null = null;
    // Resolved during bootstrap (URL override, else largest artifact). The
    // whole-`Corpus` scope holds ONLY corpus-scoped concept nodes on the storage
    // side (code/decl nodes are artifact-scoped) so a `Corpus` view is empty —
    // the graph window shows one artifact's decl-level graph. `graph_head` is
    // polled at THIS scope so a refetch fires exactly when THIS view's data
    // moved (its counts OR max_snapshot — the latter advances on any forward
    // ingest). Stays `null` until bootstrap completes; a `null` scope means the
    // next tick retries bootstrap (transient-failure recovery).
    let scope: Scope | null = null;

    let owner = graphRequestOwner(() => !ac.signal.aborted);

    async function refetchView(intent: GraphRequestOwner): Promise<void> {
      if (scope === null || !intent.current()) return;
      await publishGraphView(api, scope, intent);
    }

    // Resolves `scope` + seeds head/view. Idempotent: safe to retry after a
    // transient failure (a partial run leaves `scope` null → next tick retries).
    async function bootstrap(intent: GraphRequestOwner): Promise<void> {
      const headCurrent = graphHeadRequestCurrent(intent);
      const urlScope = scopeFromUrl();
      if (urlScope.kind === "partial") {
        // Malformed deep-link — surface it, never silently fall back to the
        // default pick (that would hide a broken bookmark/link).
        useGraphStore
          .getState()
          .setError(
            `Incomplete graph scope link: "${urlScope.missing}" is missing. ` +
              "Both artifact_id and branch are required.",
          );
        return;
      }
      // list_artifacts serves BOTH the default largest-artifact pick AND the
      // existence check for an override, so fetch it on both paths.
      const artifacts = await api.listArtifacts();
      if (!intent.current()) return;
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
          useGraphStore
            .getState()
            .setError(
              `Unknown graph scope "${target.artifact_id}@${target.branch}" — ` +
                "not in the ingested corpus.",
            );
          return;
        }
        scope = { Artifact: target };
        useGraphStore.getState().setScope(scope);
        const head = await api.graphHead(scope);
        if (!intent.current()) return;
        lastHead = head;
      } else {
        if (artifacts.length === 0) {
          // No corpus yet → explicit "ingest first", never a blank canvas.
          useGraphStore.getState().setEmpty();
          return;
        }
        // Pick the largest artifact by node_count. `graph_head` is O(1) so
        // probing each is cheap (bounded by artifact count); reuse the winning
        // head as the initial marker (no redundant refetch).
        let bestScope: Scope = { Artifact: artifacts[0].artifact };
        let bestHead = await api.graphHead(bestScope);
        if (!intent.current()) return;
        for (let i = 1; i < artifacts.length; i += 1) {
          const candidate: Scope = { Artifact: artifacts[i].artifact };
          const head = await api.graphHead(candidate);
          if (!intent.current()) return;
          if (head.node_count > bestHead.node_count) {
            bestScope = candidate;
            bestHead = head;
          }
        }
        scope = bestScope;
        lastHead = bestHead;
        useGraphStore.getState().setScope(scope);
      }
      if (!headCurrent()) return;
      useGraphStore.setState({
        headSucceededSequence: useGraphStore.getState().headRequestSequence,
      });
      useGraphStore.getState().setHead(lastHead);
      await refetchView(intent);
    }

    // One tick drives BOTH bootstrap-retry AND the steady-state poll. `inFlight`
    // collapses any overlap so the chain never fans out.
    async function tick(): Promise<void> {
      if (ac.signal.aborted) return;
      if (!owner.current()) {
        // A picker intent replaces bootstrap's scope and marker together.
        const state = useGraphStore.getState();
        const generation = state.requestGeneration;
        owner = {
          generation,
          observed: new WeakSet<Promise<unknown>>(),
          current: () =>
            !ac.signal.aborted &&
            useGraphStore.getState().requestGeneration === generation,
        };
        scope = state.scope;
        // A pending picker head leaves the previous scope's marker in the store.
        lastHead =
          state.headSucceededSequence === state.headRequestSequence
            ? state.head
            : null;
      }
      if (inFlight?.current()) return;
      const intent = owner;
      inFlight = intent;
      let headCurrent = intent.current;
      try {
        if (scope === null) {
          // Bootstrap never completed (backend blip at load / empty corpus).
          // Retry so a recovered backend re-arms the page — never a dead page.
          await bootstrap(intent);
          return;
        }
        headCurrent = graphHeadRequestCurrent(intent);
        const head = await api.graphHead(scope);
        if (!headCurrent()) return;
        useGraphStore.setState({
          headSucceededSequence: useGraphStore.getState().headRequestSequence,
        });
        // Recover from a transient poll failure: a healthy head after an error
        // MUST clear the alert even when the marker did not move (the only other
        // path back to ready is a data delta, which may never come).
        const status = useGraphStore.getState().status;
        // A loading scope needs its own view even when its marker matches another scope.
        const recovering = status === "error" || status === "loading";
        if (useGraphStore.getState().view?.navigation) {
          // The first healthy head establishes this scope's baseline, not a revision change.
          if (lastHead === null) {
            lastHead = head;
            useGraphStore.getState().setHead(head);
          }
          if (headMoved(head, lastHead)) {
            useGraphStore.setState({ revisionInvalid: true });
            lastHead = head;
            useGraphStore.getState().setHead(head);
            useGraphStore
              .getState()
              .setError(
                "The graph changed. Restart the graph window to read the new revision.",
              );
          } else if (
            recovering &&
            !useGraphStore.getState().revisionInvalid &&
            !graphViewDisplayPending()
          ) {
            const navigation = useGraphStore.getState().view?.navigation;
            if (navigation)
              await publishGraphView(
                api,
                scope,
                intent,
                Promise.resolve(true),
                { window: navigation.window },
                null,
                navigation.edge_class,
              );
          }
          return;
        }
        if (recovering || headMoved(head, lastHead)) {
          lastHead = head;
          useGraphStore.getState().setHead(head);
          await refetchView(intent);
        }
      } catch (err) {
        if (headCurrent())
          useGraphStore.getState().setError(describeError(err));
      } finally {
        if (inFlight === intent) inFlight = null;
      }
    }

    useGraphStore.getState().setLoading();
    // Kick the first attempt immediately, then poll. Arming ALWAYS (even before
    // bootstrap resolves) is what makes a load-time backend blip recoverable.
    void tick();
    timer = setInterval(() => void tick(), POLL_INTERVAL_MS);

    return () => {
      ac.abort();
      releaseViewer();
      if (timer) clearInterval(timer);
    };
    // Intentionally `[]`: the effect owns its own client + lifecycle and must
    // NOT restart on re-render (that would spawn duplicate poll chains).
  }, []);
}
