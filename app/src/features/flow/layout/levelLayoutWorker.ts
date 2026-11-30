/**
 * The flow layout's module worker: it runs levelLayout off the page and
 * transfers the typed arrays of its result back, so a large result costs no
 * copy. Started by levelLayoutClient.
 */
import {
  type LevelEdge,
  type LevelLayoutOptions,
  type LevelLayoutResult,
  type LevelNode,
  levelLayout,
} from "./levelLayout";

export interface LayoutRequest {
  readonly id: number;
  readonly nodes: readonly LevelNode[];
  readonly edges: readonly LevelEdge[];
  readonly options: LevelLayoutOptions;
}

export type LayoutReply =
  | {
      readonly id: number;
      readonly ok: true;
      readonly result: LevelLayoutResult;
      readonly ms: number;
    }
  | { readonly id: number; readonly ok: false; readonly message: string };

/** Every typed array of a result, each on a buffer of its own. */
export function resultArrays(result: LevelLayoutResult): ArrayBufferView[] {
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
  ];
}

/** Lays one request out; the buffers listed in transfer move with the reply. */
export function answer(request: LayoutRequest): {
  reply: LayoutReply;
  transfer: ArrayBuffer[];
} {
  const start = performance.now();
  try {
    const result = levelLayout(request.nodes, request.edges, request.options);
    const ms = performance.now() - start;
    const transfer = resultArrays(result).map((a) => a.buffer as ArrayBuffer);
    return { reply: { id: request.id, ok: true, result, ms }, transfer };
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
