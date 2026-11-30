import { describe, expect, it } from "vitest";
import type { LevelNode } from "./levelLayout";
import {
  createLevelLayoutClient,
  type LayoutWorker,
} from "./levelLayoutClient";
import {
  answer,
  type LayoutReply,
  type LayoutRequest,
} from "./levelLayoutWorker";

/** A stand-in worker: it answers only when the test says so. */
class FakeWorker implements LayoutWorker {
  onmessage: ((event: MessageEvent<LayoutReply>) => void) | null = null;
  onerror: ((event: ErrorEvent) => void) | null = null;
  readonly received: LayoutRequest[] = [];
  terminated = false;

  postMessage(message: LayoutRequest): void {
    this.received.push(message);
  }

  terminate(): void {
    this.terminated = true;
  }

  /** Delivers the answer to a received request, or any reply given. */
  reply(reply: LayoutReply | LayoutRequest): void {
    const data = "nodes" in reply ? answer(reply).reply : reply;
    this.onmessage?.({ data } as MessageEvent<LayoutReply>);
  }
}

const nodes: LevelNode[] = [
  { id: "a", width: 100, height: 40 },
  { id: "b", width: 100, height: 40 },
];
const edges = [{ id: "e", upper: "a", lower: "b", kind: "level" as const }];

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
    const done = client.layout(nodes, edges);
    workers[0].reply(workers[0].received[0]);
    const { result } = await done;
    expect([...result.level]).toEqual([0, 1]);
  });

  it("lets a newer request end the older one and its worker", async () => {
    const { client, workers } = setup();
    const first = client.layout(nodes, edges);
    const second = client.layout(nodes, edges, { direction: "DOWN" });
    await expect(first).rejects.toMatchObject({ name: "AbortError" });
    expect(workers[0].terminated).toBe(true);
    workers[1].reply(workers[1].received[0]);
    expect((await second).result.direction).toBe("DOWN");
  });

  it("drops a late reply to an older request", async () => {
    const { client, workers } = setup();
    const first = client.layout(nodes, edges);
    first.catch(() => undefined);
    const second = client.layout(nodes, edges, { direction: "DOWN" });
    const stale = { ...workers[0].received[0] };
    // The older id reaches the new worker's handler and is ignored.
    workers[1].reply(stale);
    workers[1].reply(workers[1].received[0]);
    expect((await second).result.direction).toBe("DOWN");
  });

  it("passes an error from the layout to the caller with its text", async () => {
    const { client, workers } = setup();
    const done = client.layout([nodes[0], nodes[0]], []);
    workers[0].reply(workers[0].received[0]);
    await expect(done).rejects.toThrow(
      "The flow layout got the node id a twice.",
    );
  });

  it("rejects when the worker itself fails, and starts a fresh one next", async () => {
    const { client, workers } = setup();
    const done = client.layout(nodes, edges);
    workers[0].onerror?.({ message: "boom" } as ErrorEvent);
    await expect(done).rejects.toThrow("The flow layout worker failed: boom");
    expect(workers[0].terminated).toBe(true);
    const again = client.layout(nodes, edges);
    workers[1].reply(workers[1].received[0]);
    await expect(again).resolves.toBeDefined();
  });

  it("stops on abort", async () => {
    const { client, workers } = setup();
    const controller = new AbortController();
    const done = client.layout(nodes, edges, {}, controller.signal);
    controller.abort();
    await expect(done).rejects.toMatchObject({ name: "AbortError" });
    expect(workers[0].terminated).toBe(true);
    await expect(
      client.layout(nodes, edges, {}, controller.signal),
    ).rejects.toMatchObject({ name: "AbortError" });
  });
});
