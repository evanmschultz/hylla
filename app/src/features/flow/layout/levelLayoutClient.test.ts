import { describe, expect, it } from "vitest";
import { type LevelNode, packLevelGraph } from "./levelLayout";
import {
  createLevelLayoutClient,
  graphBuffers,
  type LayoutWorker,
} from "./levelLayoutClient";
import {
  answer,
  type LayoutReply,
  type LayoutRequest,
} from "./levelLayoutWorker";

/**
 * A stand-in worker: it answers only when the test says so. It clones each
 * message with its transfer list, as a real worker's postMessage does, so a
 * transferred array is detached for the sender.
 */
class FakeWorker implements LayoutWorker {
  onmessage: ((event: MessageEvent<LayoutReply>) => void) | null = null;
  onerror: ((event: ErrorEvent) => void) | null = null;
  onmessageerror: ((event: MessageEvent) => void) | null = null;
  readonly received: LayoutRequest[] = [];
  readonly transfers: Transferable[][] = [];
  terminated = false;
  /** When set, the next postMessage throws it, as a failed clone does. */
  throwOnPost: Error | null = null;

  postMessage(message: LayoutRequest, transfer: Transferable[]): void {
    const error = this.throwOnPost;
    this.throwOnPost = null;
    if (error !== null) throw error;
    this.received.push(structuredClone(message, { transfer }));
    this.transfers.push(transfer);
  }

  terminate(): void {
    this.terminated = true;
  }

  /** Delivers the answer to a received request, or any reply given. */
  reply(reply: LayoutReply | LayoutRequest): void {
    const data = "graph" in reply ? answer(reply).reply : reply;
    this.onmessage?.({ data } as MessageEvent<LayoutReply>);
  }
}

const nodes: LevelNode[] = [
  { id: "a", width: 100, height: 40 },
  { id: "b", width: 100, height: 40 },
];
const edges = [{ id: "e", upper: "a", lower: "b", kind: "level" as const }];
/** A fresh packed graph: a sent one is detached. */
const graph = () => packLevelGraph(nodes, edges);

function setup() {
  const workers: FakeWorker[] = [];
  const client = createLevelLayoutClient(() => {
    const w = new FakeWorker();
    workers.push(w);
    return w;
  });
  return { client, workers };
}

describe("levelLayoutClient", () => {
  it("resolves with the worker's layout", async () => {
    const { client, workers } = setup();
    const done = client.layout(graph());
    workers[0].reply(workers[0].received[0]);
    const { result } = await done;
    expect([...result.level]).toEqual([0, 1]);
  });

  it("lets a newer request end the older one and its worker", async () => {
    const { client, workers } = setup();
    const first = client.layout(graph());
    const second = client.layout(graph(), { direction: "DOWN" });
    await expect(first).rejects.toMatchObject({ name: "AbortError" });
    expect(workers[0].terminated).toBe(true);
    workers[1].reply(workers[1].received[0]);
    expect((await second).result.direction).toBe("DOWN");
  });

  it("drops a late reply to an older request", async () => {
    const { client, workers } = setup();
    const first = client.layout(graph());
    first.catch(() => undefined);
    const second = client.layout(graph(), { direction: "DOWN" });
    const stale = { ...workers[0].received[0] };
    // The older id reaches the new worker's handler and is ignored.
    workers[1].reply(stale);
    workers[1].reply(workers[1].received[0]);
    expect((await second).result.direction).toBe("DOWN");
  });

  it("passes an error from the layout to the caller with its text", async () => {
    const { client, workers } = setup();
    const bad = graph();
    bad.width[1] = Number.NaN;
    const done = client.layout(bad);
    workers[0].reply(workers[0].received[0]);
    await expect(done).rejects.toThrow(
      "The flow layout got size NaN for node 1; a size is a finite number from 0.",
    );
  });

  it("moves the graph's buffers to the worker, each once, and the caller loses them", async () => {
    const { client, workers } = setup();
    const sent = graph();
    const buffers = graphBuffers(sent);
    // Two arrays on one buffer: the buffer is listed once.
    const shared = Int32Array.of(0, 1);
    const onOne = {
      ...graph(),
      upper: shared.subarray(0, 1),
      lower: shared.subarray(1, 2),
    };
    expect(graphBuffers(onOne)).toHaveLength(buffers.length - 1);
    const done = client.layout(sent);
    expect(workers[0].transfers[0]).toEqual(buffers);
    expect(sent.width.length).toBe(0);
    expect(sent.upper.length).toBe(0);
    workers[0].reply(workers[0].received[0]);
    expect([...(await done).result.level]).toEqual([0, 1]);
    const second = client.layout(onOne);
    expect(onOne.upper.length).toBe(0);
    workers[0].reply(workers[0].received[1]);
    expect([...(await second).result.level]).toEqual([0, 1]);
  });

  it("copies the graph and leaves the caller its arrays with keep", async () => {
    const { client, workers } = setup();
    const kept = graph();
    const done = client.layout(kept, {}, { keep: true });
    expect(workers[0].transfers[0]).toEqual([]);
    expect(kept.width.length).toBe(2);
    workers[0].reply(workers[0].received[0]);
    await expect(done).resolves.toBeDefined();
  });

  it("rejects when the worker itself fails, and starts a fresh one next", async () => {
    const { client, workers } = setup();
    const done = client.layout(graph());
    workers[0].onerror?.({ message: "boom" } as ErrorEvent);
    await expect(done).rejects.toThrow("The flow layout worker failed: boom");
    expect(workers[0].terminated).toBe(true);
    const again = client.layout(graph());
    workers[1].reply(workers[1].received[0]);
    await expect(again).resolves.toBeDefined();
  });

  it("lets an already aborted call leave the running layout alone", async () => {
    const { client, workers } = setup();
    const running = client.layout(graph());
    const controller = new AbortController();
    controller.abort();
    await expect(
      client.layout(graph(), {}, { signal: controller.signal }),
    ).rejects.toMatchObject({ name: "AbortError" });
    expect(workers[0].terminated).toBe(false);
    workers[0].reply(workers[0].received[0]);
    await expect(running).resolves.toBeDefined();
  });

  it("rejects a request the worker could not take, and keeps the worker", async () => {
    const { client, workers } = setup();
    const ok = client.layout(graph());
    workers[0].reply(workers[0].received[0]);
    await ok;
    const clone = new DOMException("could not be cloned", "DataCloneError");
    workers[0].throwOnPost = clone;
    await expect(client.layout(graph())).rejects.toBe(clone);
    const again = client.layout(graph());
    expect(workers).toHaveLength(1);
    expect(workers[0].terminated).toBe(false);
    workers[0].reply(workers[0].received[1]);
    await expect(again).resolves.toBeDefined();
  });

  it("leaves the running layout alone when a newer request cannot be posted", async () => {
    const { client, workers } = setup();
    const sent = graph();
    const running = client.layout(sent);
    // The same graph again: its buffers moved with the first post.
    await expect(client.layout(sent)).rejects.toMatchObject({
      name: "DataCloneError",
    });
    expect(workers[0].terminated).toBe(false);
    expect(workers[1].terminated).toBe(true);
    workers[0].reply(workers[0].received[0]);
    expect([...(await running).result.level]).toEqual([0, 1]);
    const next = client.layout(graph());
    expect(workers).toHaveLength(2);
    workers[0].reply(workers[0].received[1]);
    await expect(next).resolves.toBeDefined();
  });

  it("replaces a worker that fails while idle", async () => {
    const { client, workers } = setup();
    const ok = client.layout(graph());
    workers[0].reply(workers[0].received[0]);
    await ok;
    workers[0].onerror?.({ message: "idle boom" } as ErrorEvent);
    expect(workers[0].terminated).toBe(true);
    const again = client.layout(graph());
    expect(workers).toHaveLength(2);
    workers[1].reply(workers[1].received[0]);
    await expect(again).resolves.toBeDefined();
  });

  it("rejects when a reply cannot be read", async () => {
    const { client, workers } = setup();
    const done = client.layout(graph());
    workers[0].onmessageerror?.({} as MessageEvent);
    await expect(done).rejects.toThrow(
      "The flow layout reply could not be read.",
    );
  });

  it("stops on abort", async () => {
    const { client, workers } = setup();
    const controller = new AbortController();
    const done = client.layout(graph(), {}, { signal: controller.signal });
    controller.abort();
    await expect(done).rejects.toMatchObject({ name: "AbortError" });
    expect(workers[0].terminated).toBe(true);
    await expect(
      client.layout(graph(), {}, { signal: controller.signal }),
    ).rejects.toMatchObject({ name: "AbortError" });
  });

  it("asks the worker for the index only when the call does, and resolves with it", async () => {
    const { client, workers } = setup();
    const plain = client.layout(graph());
    expect(workers[0].received[0].index).toBe(undefined);
    workers[0].reply(workers[0].received[0]);
    expect((await plain).index).toBe(undefined);
    const indexed = client.layout(graph(), {}, { index: true });
    expect(workers[0].received[1].index).toBe(true);
    workers[0].reply(workers[0].received[1]);
    const { index, indexMs } = await indexed;
    expect(index?.levelNodes.length).toBe(2);
    expect(indexMs).toBeGreaterThanOrEqual(0);
  });
});
