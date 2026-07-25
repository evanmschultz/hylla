import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  HyllaClient,
  WorkflowEvent,
  WorkflowEventPage,
} from "@/lib/hylla";

import type { WorkflowEventName } from "@/lib/hylla/types";

import {
  INITIAL_WORKFLOW_EVENTS_STATE,
  WorkflowEventPoller,
  type WorkflowEventsState,
} from "./useWorkflowEvents";

/**
 * Locks the framework-free {@link WorkflowEventPoller} core (node env; no DOM) —
 * the cursor poll loop, single-in-flight guard, error retention, and run-scoped
 * fold the kanban board rests on. A stub {@link HyllaClient.workflowEvents} at
 * the FE seam (legit FE mock policy — swappable API seam) lets fake timers +
 * deferred promises drive every ordering deterministically.
 *
 * Falsifier targets: duplicate-event double-count, cursor reset on error, leaked
 * interval, cross-run step_key bleed, concurrent double-fetch on strict mount.
 */

const INTERVAL = 1000;

/** One workflow-event row (defaults = a step-placing event on run `r`). */
function ev(id: string, over: Partial<WorkflowEvent> = {}): WorkflowEvent {
  return {
    id,
    ts_ms: Number(id),
    scope: "step",
    run_id: "r",
    workflow: "wf",
    step_key: "s",
    name: "step_started" as WorkflowEventName,
    payload: null,
    ...over,
  };
}

function pageOf(items: WorkflowEvent[], truncated = false): WorkflowEventPage {
  return { items, truncated };
}

/** Drain the microtask queue so a deferred `workflowEvents` stub's resolution +
 * the poller's post-await setState settle (fake timers don't fake microtasks). */
async function flush(): Promise<void> {
  for (let i = 0; i < 5; i += 1) await Promise.resolve();
}

/** A `workflowEvents` stub: each call records its opts + resolves with the next
 * queued page (or a caller-controlled deferred resolve/reject). */
function stubClient(): {
  client: HyllaClient;
  calls: Array<{ after?: string; runId?: string; limit?: number }>;
  resolveNext: (p: WorkflowEventPage) => void;
  rejectNext: (e: unknown) => void;
} {
  const calls: Array<{ after?: string; runId?: string; limit?: number }> = [];
  // ONE queue of resolve/reject pairs shifted together — parallel queues would
  // desync once a call settles (leaving a stale rejecter for a resolved call).
  const queue: Array<{
    resolve: (p: WorkflowEventPage) => void;
    reject: (e: unknown) => void;
  }> = [];
  const workflowEvents = vi.fn(
    async (opts?: {
      after?: string;
      runId?: string;
      limit?: number;
    }): Promise<WorkflowEventPage> => {
      calls.push(opts ?? {});
      return new Promise<WorkflowEventPage>((resolve, reject) =>
        queue.push({ resolve, reject }),
      );
    },
  );
  return {
    client: { workflowEvents } as unknown as HyllaClient,
    calls,
    resolveNext: (p) => queue.shift()?.resolve(p),
    rejectNext: (e) => queue.shift()?.reject(e),
  };
}

describe("WorkflowEventPoller cursor drain (no silent caps)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("advances the cursor to the last seen id and never refetches seen events", async () => {
    const { client, calls, resolveNext } = stubClient();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    expect(last.loading).toBe(true);
    expect(calls[0].after).toBe("0"); // first poll = full replay
    expect(calls[0].limit).toBeUndefined(); // NO limit passed (full drain)

    resolveNext(pageOf([ev("1"), ev("2")]));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1", "2"]);
    expect(last.loading).toBe(false);

    vi.advanceTimersByTime(INTERVAL);
    expect(calls[1].after).toBe("2"); // resumes AFTER the last seen id (no dupes)
    resolveNext(pageOf([ev("3")]));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1", "2", "3"]);
  });

  it("drains a defensively-truncated page within one tick (no stranded tail)", async () => {
    const { client, calls, resolveNext } = stubClient();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    resolveNext(pageOf([ev("1")], true)); // truncated ⇒ keep draining
    await flush();
    expect(calls[1].after).toBe("1"); // immediate re-drain, not a 1s wait
    resolveNext(pageOf([ev("2")], false));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1", "2"]);
  });
});

describe("WorkflowEventPoller error retention", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sets error on reject, retains accumulated events + cursor, clears on recovery", async () => {
    const { client, calls, resolveNext, rejectNext } = stubClient();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    resolveNext(pageOf([ev("1")]));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1"]);

    vi.advanceTimersByTime(INTERVAL);
    rejectNext(new Error("backend down"));
    await flush();
    expect(last.error).toBe("backend down");
    expect(last.events.map((e) => e.id)).toEqual(["1"]); // events retained, not wiped

    vi.advanceTimersByTime(INTERVAL);
    expect(calls[2].after).toBe("1"); // cursor NOT reset by the failed poll
    resolveNext(pageOf([ev("2")]));
    await flush();
    expect(last.error).toBeNull(); // cleared on next success
    expect(last.events.map((e) => e.id)).toEqual(["1", "2"]);
  });
});

describe("WorkflowEventPoller StrictMode double-mount", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("start→stop→start spawns exactly ONE concurrent poll loop", () => {
    const { client, calls } = stubClient(); // never resolve: keep the first fetch pending
    const poller = new WorkflowEventPoller(client, () => {}, INTERVAL);

    poller.start(); // first poll dispatched, in flight
    poller.stop();
    poller.start(); // reuses instance; immediate poll skipped (in-flight guard)
    expect(calls).toHaveLength(1);
  });

  it("stop cancels the interval (no polls after unmount)", async () => {
    const { client, calls, resolveNext } = stubClient();
    const poller = new WorkflowEventPoller(client, () => {}, INTERVAL);

    poller.start();
    resolveNext(pageOf([ev("1")]));
    await flush();
    const seen = calls.length;
    poller.stop();
    vi.advanceTimersByTime(INTERVAL * 5);
    expect(calls).toHaveLength(seen); // no leaked interval firing post-stop
  });

  it("a fetch resolving after stop performs no state write (no post-unmount setState)", async () => {
    const { client, resolveNext } = stubClient();
    const states: WorkflowEventsState[] = [];
    const poller = new WorkflowEventPoller(
      client,
      (s) => states.push(s),
      INTERVAL,
    );

    poller.start();
    poller.stop(); // unmount while the first fetch is in flight
    resolveNext(pageOf([ev("1")]));
    await flush();
    expect(states).toHaveLength(0); // dropped result — no emit on a stopped poller
  });
});

describe("WorkflowEventPoller run-scoped board fold", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("boardFor folds ONLY the target run's slice (never cross-run step_key bleed)", async () => {
    const { client, resolveNext } = stubClient();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    // Two runs share step_key "s": runA completes it, runB fails it. A cross-run
    // fold would collide them; run-scoped fold keeps each in its own column.
    resolveNext(
      pageOf([
        ev("1", {
          run_id: "a",
          step_key: "s",
          name: "step_completed" as WorkflowEventName,
        }),
        ev("2", {
          run_id: "b",
          step_key: "s",
          name: "step_failed" as WorkflowEventName,
        }),
      ]),
    );
    await flush();

    expect(poller.boardFor("a").columns.get("s")).toBe("done");
    expect(poller.boardFor("b").columns.get("s")).toBe("failed");
    expect(last.runs.map((r) => r.runId).sort()).toEqual(["a", "b"]);
  });
});
