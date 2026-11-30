/**
 * The page's side of the flow layout worker. One layout runs at a time: a new
 * request, once it is posted to a fresh worker, ends the worker that runs an
 * older one, whose promise rejects with an AbortError, so a stale layout never
 * reaches the view; a request that cannot be posted ends nothing. A reply whose
 * request number is not the pending one is dropped. A caller catches that
 * rejection. An error from the worker reaches the caller with its text, and a
 * failed worker is replaced on the next call.
 *
 * The graph goes as a PackedLevelGraph whose arrays are transferred, so
 * posting it costs the page no copy, however large the graph.
 */

import type { FlowIndexParts } from "../flowIndex";
import type {
  LevelLayoutOptions,
  PackedLevelGraph,
  PackedLevelLayoutResult,
} from "./levelLayout";
import type { LayoutReply, LayoutRequest } from "./levelLayoutWorker";

/** The part of a Worker the client uses, so a test can stand in for it. */
export interface LayoutWorker {
  onmessage: ((event: MessageEvent<LayoutReply>) => void) | null;
  onerror: ((event: ErrorEvent) => void) | null;
  onmessageerror: ((event: MessageEvent) => void) | null;
  postMessage(message: LayoutRequest, transfer: Transferable[]): void;
  terminate(): void;
}

interface LayoutCall {
  /** Aborting it ends the layout and rejects with an AbortError. */
  readonly signal?: AbortSignal;
  /**
   * Copy the graph to the worker instead of moving it, so the caller keeps
   * its arrays; the copy costs the page time on a large graph.
   */
  readonly keep?: boolean;
  /** Build the flow surface's spatial index on the worker too. */
  readonly index?: boolean;
}

/** A finished layout, with the index when the call asked for it. */
interface LaidOut {
  readonly result: PackedLevelLayoutResult;
  readonly ms: number;
  readonly index?: FlowIndexParts;
  readonly indexMs?: number;
}

interface LevelLayoutClient {
  /**
   * Lays the graph out on the worker; a newer call supersedes this one. The
   * graph's arrays move to the worker: they are empty (detached) for the
   * caller once this returns, unless call.keep is set.
   */
  layout(
    graph: PackedLevelGraph,
    options?: LevelLayoutOptions,
    call?: LayoutCall,
  ): Promise<LaidOut>;
  /** Ends the worker and rejects a layout still running. */
  dispose(): void;
}

const startWorker = (): LayoutWorker =>
  new Worker(new URL("./levelLayoutWorker.ts", import.meta.url), {
    type: "module",
  });

const aborted = (why: string) => new DOMException(why, "AbortError");

/** The distinct buffers under a graph's arrays: a transfer lists each once. */
export function graphBuffers(graph: PackedLevelGraph): ArrayBuffer[] {
  const buffers = new Set<ArrayBuffer>();
  for (const array of [
    graph.width,
    graph.height,
    graph.level,
    graph.group,
    graph.order,
    graph.blockKey,
    graph.tieRank,
    graph.upper,
    graph.lower,
    graph.kind,
  ]) {
    if (array !== undefined) buffers.add(array.buffer as ArrayBuffer);
  }
  return [...buffers];
}

export function createLevelLayoutClient(
  makeWorker: () => LayoutWorker = startWorker,
): LevelLayoutClient {
  let worker: LayoutWorker | null = null;
  let nextId = 0;
  let pending: {
    id: number;
    resolve: (value: LaidOut) => void;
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
  /** A new worker, wired to this client but not yet its current one. */
  const spawn = (): LayoutWorker => {
    const w = makeWorker();
    w.onmessage = (event) => {
      const reply = event.data;
      if (pending === null || reply.id !== pending.id) return;
      const p = settle();
      if (reply.ok) {
        const { result, ms, index, indexMs } = reply;
        p?.resolve(
          index === undefined ? { result, ms } : { result, ms, index, indexMs },
        );
      } else p?.reject(new Error(reply.message));
    };
    w.onerror = (event) => {
      event.preventDefault?.();
      cancel(new Error(`The flow layout worker failed: ${event.message}`));
      // With nothing pending, cancel leaves the worker; a failed one goes too.
      if (worker === w) {
        w.terminate();
        worker = null;
      }
    };
    w.onmessageerror = () => {
      cancel(new Error("The flow layout reply could not be read."));
    };
    return w;
  };
  const ready = (): LayoutWorker => {
    if (worker === null) worker = spawn();
    return worker;
  };

  return {
    layout(graph, options = {}, call = {}) {
      const { signal, keep = false, index = false } = call;
      // An already aborted call supersedes nothing: the running layout goes on.
      if (signal?.aborted) {
        return Promise.reject(aborted("The flow layout was aborted."));
      }
      nextId += 1;
      const id = nextId;
      return new Promise((resolve, reject) => {
        // A running layout keeps its worker until this request is posted to
        // a fresh one, so a request that cannot be sent ends nothing.
        const busy = pending !== null;
        const target = busy ? spawn() : ready();
        try {
          target.postMessage(
            index ? { id, graph, options, index } : { id, graph, options },
            keep ? [] : graphBuffers(graph),
          );
        } catch (error) {
          // The input could not be sent; nothing reached a worker.
          if (busy) target.terminate();
          reject(error);
          return;
        }
        if (busy) {
          cancel(aborted("A newer flow layout replaced this one."));
          worker = target;
        }
        const onAbort = () => {
          if (pending?.id === id)
            cancel(aborted("The flow layout was aborted."));
        };
        pending = { id, resolve, reject, signal, onAbort };
        signal?.addEventListener("abort", onAbort);
      });
    },
    dispose() {
      cancel(aborted("The flow layout client was closed."));
      worker?.terminate();
      worker = null;
    },
  };
}
