/**
 * The page's side of the flow layout worker. One layout runs at a time: a new
 * request ends the worker that runs an older one, whose promise rejects with
 * an AbortError, so a stale layout never reaches the view. An error from the
 * worker reaches the caller with its text.
 */
import type {
  LevelEdge,
  LevelLayoutOptions,
  LevelLayoutResult,
  LevelNode,
} from "./levelLayout";
import type { LayoutReply, LayoutRequest } from "./levelLayoutWorker";

/** The part of a Worker the client uses, so a test can stand in for it. */
export interface LayoutWorker {
  onmessage: ((event: MessageEvent<LayoutReply>) => void) | null;
  onerror: ((event: ErrorEvent) => void) | null;
  postMessage(message: LayoutRequest): void;
  terminate(): void;
}

export interface LevelLayoutClient {
  /** Lays the graph out on the worker; a newer call supersedes this one. */
  layout(
    nodes: readonly LevelNode[],
    edges: readonly LevelEdge[],
    options?: LevelLayoutOptions,
    signal?: AbortSignal,
  ): Promise<{ result: LevelLayoutResult; ms: number }>;
  /** Ends the worker and rejects a layout still running. */
  dispose(): void;
}

const startWorker = (): LayoutWorker =>
  new Worker(new URL("./levelLayoutWorker.ts", import.meta.url), {
    type: "module",
  });

const aborted = (why: string) => new DOMException(why, "AbortError");

export function createLevelLayoutClient(
  makeWorker: () => LayoutWorker = startWorker,
): LevelLayoutClient {
  let worker: LayoutWorker | null = null;
  let nextId = 0;
  let pending: {
    id: number;
    resolve: (value: { result: LevelLayoutResult; ms: number }) => void;
    reject: (reason: unknown) => void;
    signal?: AbortSignal;
    onAbort?: () => void;
  } | null = null;

  const settle = () => {
    const p = pending;
    pending = null;
    if (p?.signal && p.onAbort)
      p.signal.removeEventListener("abort", p.onAbort);
    return p;
  };
  /** Ends the worker that runs the pending layout and rejects that layout. */
  const cancel = (reason: unknown) => {
    const p = settle();
    if (p === null) return;
    worker?.terminate();
    worker = null;
    p.reject(reason);
  };
  const ready = (): LayoutWorker => {
    if (worker !== null) return worker;
    const w = makeWorker();
    w.onmessage = (event) => {
      const reply = event.data;
      if (pending === null || reply.id !== pending.id) return;
      const p = settle();
      if (reply.ok) p?.resolve({ result: reply.result, ms: reply.ms });
      else p?.reject(new Error(reply.message));
    };
    w.onerror = (event) => {
      event.preventDefault?.();
      cancel(new Error(`The flow layout worker failed: ${event.message}`));
    };
    worker = w;
    return w;
  };

  return {
    layout(nodes, edges, options = {}, signal) {
      cancel(aborted("A newer flow layout replaced this one."));
      if (signal?.aborted) {
        return Promise.reject(aborted("The flow layout was aborted."));
      }
      nextId += 1;
      const id = nextId;
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          if (pending?.id === id)
            cancel(aborted("The flow layout was aborted."));
        };
        pending = { id, resolve, reject, signal, onAbort };
        signal?.addEventListener("abort", onAbort);
        ready().postMessage({ id, nodes, edges, options });
      });
    },
    dispose() {
      cancel(aborted("The flow layout client was closed."));
      worker?.terminate();
      worker = null;
    },
  };
}
