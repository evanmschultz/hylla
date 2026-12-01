/**
 * The flow layout's module worker: it runs levelLayout off the page on a
 * packed graph the page transferred, and transfers the typed arrays of its
 * result back, so neither side copies a large graph. Asked to, it also builds
 * the flow surface's spatial index, so that build never holds the page.
 * Started by levelLayoutClient.
 */
import {
  buildFlowIndex,
  type FlowIndexParts,
  flowIndexBuffers,
  flowIndexParts,
} from "../flowIndex";
import {
  type LevelLayoutOptions,
  levelLayout,
  type PackedLevelGraph,
  type PackedLevelLayoutResult,
} from "./levelLayout";

export interface LayoutRequest {
  /** The client's request number; a reply carries it back. */
  readonly id: number;
  readonly graph: PackedLevelGraph;
  readonly options: LevelLayoutOptions;
  /** Build the surface's spatial index too, over the graph's box sizes. */
  readonly index?: boolean;
}

export type LayoutReply =
  | {
      readonly id: number;
      readonly ok: true;
      readonly result: PackedLevelLayoutResult;
      readonly ms: number;
      /** The spatial index, when the request asked for it, and its build time. */
      readonly index?: FlowIndexParts;
      readonly indexMs?: number;
    }
  | { readonly id: number; readonly ok: false; readonly message: string };

/** Every typed array of a result, each on a buffer of its own. */
export function resultArrays(
  result: PackedLevelLayoutResult,
): ArrayBufferView[] {
  return [
    result.x,
    result.y,
    result.level,
    result.pointStart,
    result.points,
    result.route,
    result.trunkOf,
    result.shared,
    result.trunkStart,
    result.trunkPoints,
    result.trunkSource,
    result.blockStart,
    result.blockMembers,
    result.blockBox,
    result.blockHeader,
    result.brokenEdges,
    result.droppedEdges,
  ];
}

/** Lays one request out; the buffers listed in transfer move with the reply. */
export function answer(request: LayoutRequest): {
  reply: LayoutReply;
  transfer: ArrayBuffer[];
} {
  const start = performance.now();
  try {
    const result = levelLayout(request.graph, request.options);
    const ms = performance.now() - start;
    const buffers = new Set(
      resultArrays(result).map((a) => a.buffer as ArrayBuffer),
    );
    if (request.index !== true) {
      return {
        reply: { id: request.id, ok: true, result, ms },
        transfer: [...buffers],
      };
    }
    const indexStart = performance.now();
    const index = flowIndexParts(
      buildFlowIndex(result, request.graph.width, request.graph.height),
    );
    const indexMs = performance.now() - indexStart;
    for (const buffer of flowIndexBuffers(index)) buffers.add(buffer);
    return {
      reply: { id: request.id, ok: true, result, ms, index, indexMs },
      transfer: [...buffers],
    };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return { reply: { id: request.id, ok: false, message }, transfer: [] };
  }
}

interface WorkerScope {
  onmessage: ((event: MessageEvent<LayoutRequest>) => void) | null;
  postMessage(message: LayoutReply, transfer: Transferable[]): void;
}

const scope = globalThis as unknown as { WorkerGlobalScope?: unknown };
// Only inside a worker: a test imports this file for answer() alone.
if (scope.WorkerGlobalScope !== undefined) {
  const worker = globalThis as unknown as WorkerScope;
  worker.onmessage = (event) => {
    const { reply, transfer } = answer(event.data);
    worker.postMessage(reply, transfer);
  };
}
