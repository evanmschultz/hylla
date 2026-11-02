import type { GraphWindowPosition, HyllaClient, Scope } from "@/lib/hylla";
import { useGraphStore } from "./store";

let viewers = 0;
const pendingViews = new Map<Promise<unknown>, () => Promise<void>>();
let pendingDisplay: { owner: GraphRequestOwner; sequence: number } | null =
  null;

/** Recovery must not replace a live publisher's intended destination. */
export function graphViewDisplayPending(): boolean {
  return (
    pendingDisplay !== null &&
    pendingDisplay.owner.current() &&
    pendingDisplay.sequence ===
      useGraphStore.getState().navigationRequestSequence
  );
}

function releaseViews(): void {
  const generation = useGraphStore.getState().requestGeneration;
  const pending = [...pendingViews.values()];
  pendingViews.clear();
  for (const cancel of pending) {
    void cancel().catch((error: unknown) => {
      const message = `Graph cancellation failed: ${error instanceof Error ? error.message : String(error)}`;
      // A released scope cannot replace a newer intent's ready state.
      if (
        viewers > 0 &&
        useGraphStore.getState().requestGeneration === generation
      )
        useGraphStore.getState().setError(message);
      else console.error(message);
    });
  }
}

/** Poller and picker share native work even when one publisher leaves. */
export function retainGraphViewer(): () => void {
  viewers += 1;
  return () => {
    viewers -= 1;
    if (viewers === 0) releaseViews();
  };
}

/** A scope intent owns publication, not the lifetime of native work. */
export function graphRequestOwner(alive: () => boolean = () => true) {
  releaseViews();
  const generation = useGraphStore.getState().requestGeneration + 1;
  useGraphStore.setState({ requestGeneration: generation });
  const current = () =>
    alive() && useGraphStore.getState().requestGeneration === generation;
  return { generation, current, observed: new WeakSet<Promise<unknown>>() };
}

export type GraphRequestOwner = ReturnType<typeof graphRequestOwner>;

/** Head freshness follows request order, not the numeric value of a marker. */
export function graphHeadRequestCurrent(
  owner: GraphRequestOwner,
): () => boolean {
  const sequence = useGraphStore.getState().headRequestSequence + 1;
  // A joined native completion needs an observer for this head's publication guard.
  owner.observed = new WeakSet<Promise<unknown>>();
  useGraphStore.setState({ headRequestSequence: sequence });
  return () =>
    owner.current() &&
    useGraphStore.getState().headRequestSequence === sequence;
}

export async function publishGraphView(
  api: HyllaClient,
  scope: Scope,
  owner: GraphRequestOwner,
  headReady: Promise<boolean> = Promise.resolve(true),
  position: GraphWindowPosition = "first",
  edgeAfter: string | null = null,
  edgeClass: "drawn" | "crossing" = "drawn",
): Promise<void> {
  const headSequence = useGraphStore.getState().headRequestSequence;
  const navigationSequence =
    useGraphStore.getState().navigationRequestSequence + 1;
  useGraphStore.setState({ navigationRequestSequence: navigationSequence });
  const publish = async (
    view: Awaited<ReturnType<HyllaClient["graphView"]>>,
  ) => {
    const current = () =>
      owner.current() &&
      !useGraphStore.getState().revisionInvalid &&
      useGraphStore.getState().navigationRequestSequence === navigationSequence;
    if (!current()) return;
    const state = useGraphStore.getState();
    const ready =
      state.headSucceededSequence >= headSequence &&
      state.headSucceededSequence === state.headRequestSequence;
    // View bytes may arrive first; only a healthy matching head clears an alert.
    if (state.view !== view) state.setView(view, ready);
    if (!(await headReady) || !current()) return;
    const settled = useGraphStore.getState();
    if (
      settled.headSucceededSequence >= headSequence &&
      settled.headSucceededSequence === settled.headRequestSequence &&
      (settled.view !== view ||
        settled.status === "loading" ||
        settled.status === "error")
    )
      settled.setView(view);
  };
  const query = { scope, kinds: [], include_concept_groups: true };
  const request =
    api.graphWindowRequest?.({
      scope,
      kinds: [],
      position,
      edge_after: edgeAfter,
      edge_class: edgeClass,
    }) ??
    api.graphViewCompactRequest?.(query) ??
    api.graphViewRequest?.(query);
  const display = request?.display ?? api.graphView(query);
  const pending = { owner, sequence: navigationSequence };
  pendingDisplay = pending;
  const releaseDisplay = () => {
    if (pendingDisplay === pending) pendingDisplay = null;
  };
  // Recovery must wait for the intended destination, not its display deadline.
  void (request?.completion ?? display).then(releaseDisplay, releaseDisplay);
  if (request?.cancel && !pendingViews.has(request.completion)) {
    const cancel = request.cancel;
    pendingViews.set(request.completion, cancel);
    const release = () => {
      if (pendingViews.get(request.completion) === cancel)
        pendingViews.delete(request.completion);
    };
    void request.completion.then(release, release);
  }
  if (
    request &&
    request.completion !== display &&
    !owner.observed.has(request.completion)
  ) {
    owner.observed.add(request.completion);
    // A display timeout must not discard a later successful native reply.
    void request.completion.then(
      (view) => publish(view),
      () => {
        // The display promise reports the failure; completion owns only recovery.
      },
    );
  }
  const view = await display;
  await publish(view);
}
