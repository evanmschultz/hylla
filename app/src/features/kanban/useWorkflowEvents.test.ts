// @vitest-environment jsdom

import {
  createHyllaClient,
  type HyllaClient,
  type WorkflowEvent,
  type WorkflowEventPage,
} from "@/lib/hylla";
import type { WorkflowEventName } from "@/lib/hylla/types";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  INITIAL_WORKFLOW_EVENTS_STATE,
  useWorkflowEvents,
  WorkflowEventPoller,
  type WorkflowEventsState,
} from "./useWorkflowEvents";

/**
 * Locks the {@link WorkflowEventPoller} core — the cursor poll loop,
 * single-in-flight guard, and error retention the kanban run selector rests
 * on — and the hook over it. Hylla's own client runs for real; only the
 * desktop answers, through Tauri's own IPC mock, each page held until the
 * test lets it land, so fake timers drive every ordering deterministically.
 *
 * Falsifier targets: duplicate-event double-count, cursor reset on error, leaked
 * interval, concurrent double-fetch on strict mount.
 */

afterEach(() => {
  cleanup();
  clearMocks();
});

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
    caused_by: null,
    ...over,
  };
}

function pageOf(items: WorkflowEvent[], truncated = false): WorkflowEventPage {
  return { items, truncated };
}

/** Drain the microtask queue so a page's landing, through the client and the
 * poller's post-await state write, settles (fake timers don't fake microtasks). */
async function flush(): Promise<void> {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
}

/** The desktop's `hylla_workflow_events`: each call records what the client
 * sent and is answered when the test resolves or rejects it. */
function desk(): {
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
  mockWindows("main");
  mockIPC((cmd, raw) => {
    if (cmd !== "hylla_workflow_events")
      throw `the test's desktop has no ${cmd}`;
    const args = (raw ?? {}) as {
      after?: string;
      runId?: string;
      limit?: number;
    };
    calls.push({ after: args.after, runId: args.runId, limit: args.limit });
    return new Promise<WorkflowEventPage>((resolve, reject) =>
      queue.push({ resolve, reject }),
    );
  });
  return {
    client: createHyllaClient({ transport: { kind: "tauri" } }),
    calls,
    resolveNext: (p) => queue.shift()?.resolve(p),
    rejectNext: (e) => queue.shift()?.reject(e),
  };
}

describe("WorkflowEventPoller cursor drain (no silent caps)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("advances the cursor to the last seen id and never refetches seen events", async () => {
    const { client, calls, resolveNext } = desk();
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
    poller.stop();
  });

  it("drains a defensively-truncated page within one tick (no stranded tail)", async () => {
    const { client, calls, resolveNext } = desk();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    resolveNext(pageOf([ev("1")], true)); // truncated ⇒ keep draining
    await flush();
    expect(calls[1].after).toBe("1"); // immediate re-drain, not a 1s wait
    resolveNext(pageOf([ev("2")], false));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1", "2"]);
    poller.stop();
  });
});

describe("WorkflowEventPoller error retention", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sets error on reject, retains accumulated events + cursor, clears on recovery", async () => {
    const { client, calls, resolveNext, rejectNext } = desk();
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s), INTERVAL);

    poller.start();
    resolveNext(pageOf([ev("1")]));
    await flush();
    expect(last.events.map((e) => e.id)).toEqual(["1"]);

    vi.advanceTimersByTime(INTERVAL);
    // The desktop's own refusal: a command rejects with its words.
    rejectNext("backend down");
    await flush();
    expect(last.error).toBe("backend down");
    expect(last.events.map((e) => e.id)).toEqual(["1"]); // events retained, not wiped

    vi.advanceTimersByTime(INTERVAL);
    expect(calls[2].after).toBe("1"); // cursor NOT reset by the failed poll
    resolveNext(pageOf([ev("2")]));
    await flush();
    expect(last.error).toBeNull(); // cleared on next success
    expect(last.events.map((e) => e.id)).toEqual(["1", "2"]);
    poller.stop();
  });

  // The feed is polled once a second while it fails: a failure said already
  // is no change, so the view showing it is not drawn again.
  it("a poll failing again in the same words sets no new state", async () => {
    const { client, rejectNext } = desk();
    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return useWorkflowEvents(client, INTERVAL);
    });
    await act(async () => {
      rejectNext("backend down");
      await flush();
    });
    expect(result.current.error).toBe("backend down");
    const shown = renders;

    for (let i = 0; i < 5; i += 1) {
      await act(async () => {
        vi.advanceTimersByTime(INTERVAL);
        rejectNext("backend down");
        await flush();
      });
    }

    expect(renders - shown).toBe(0);
    expect(result.current.error).toBe("backend down");
  });
});

describe("WorkflowEventPoller StrictMode double-mount", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("start→stop→start spawns exactly ONE concurrent poll loop", () => {
    const { client, calls } = desk(); // never resolve: keep the first fetch pending
    const poller = new WorkflowEventPoller(client, () => {}, INTERVAL);

    poller.start(); // first poll dispatched, in flight
    poller.stop();
    poller.start(); // reuses instance; immediate poll skipped (in-flight guard)
    expect(calls).toHaveLength(1);
    poller.stop();
  });

  it("stop cancels the interval (no polls after unmount)", async () => {
    const { client, calls, resolveNext } = desk();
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
    const { client, resolveNext } = desk();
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

describe("WorkflowEventPoller cadence is the desktop's declaration", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  /** A desktop answering the feed empty and `board.sync` with `declared`. */
  function declaring(declared: () => unknown): {
    client: HyllaClient;
    polls: () => number;
  } {
    let polls = 0;
    mockWindows("main");
    mockIPC((cmd) => {
      if (cmd === "hylla_board_sync_settings") return declared();
      if (cmd === "hylla_workflow_events") {
        polls += 1;
        return pageOf([]);
      }
      throw `the test's desktop has no ${cmd}`;
    });
    return {
      client: createHyllaClient({ transport: { kind: "tauri" } }),
      polls: () => polls,
    };
  }

  it("polls at the declared cadence, not one of its own", async () => {
    const { client, polls } = declaring(() => ({
      mark_poll_ms: 2500,
      archived_page_bytes: 1,
      comment_timeout_ms: 60_000,
    }));
    const poller = new WorkflowEventPoller(client, () => {});
    poller.start();
    await flush();
    expect(polls()).toBe(1);
    vi.advanceTimersByTime(2499);
    await flush();
    expect(polls()).toBe(1);
    vi.advanceTimersByTime(1);
    await flush();
    expect(polls()).toBe(2);
    poller.stop();
  });

  it("says when no cadence is declared, rather than picking one", async () => {
    const { client, polls } = declaring(() => {
      throw "No board sync setting (`board.sync`) is declared";
    });
    let last: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
    const poller = new WorkflowEventPoller(client, (s) => (last = s));
    poller.start();
    await flush();
    expect(last.error).toContain("board.sync");
    vi.advanceTimersByTime(60_000);
    await flush();
    expect(polls()).toBe(1);
    poller.stop();
  });
});

describe("useWorkflowEvents run status snapshot", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("updates an already-selected run after a later poll without a run-id change", async () => {
    const { client, resolveNext } = desk();
    const selectedRunId = "r";
    const { result } = renderHook(() => useWorkflowEvents(client, INTERVAL));

    await act(async () => {
      resolveNext(pageOf([ev("1", { name: "step_started" })]));
      await flush();
    });
    expect(result.current.runs.map((run) => run.status)).toEqual(["running"]);

    await act(async () => {
      vi.advanceTimersByTime(INTERVAL);
      resolveNext(
        pageOf([
          ev("2", {
            name: "workflow_completed",
            step_key: null,
            caused_by: "1",
          }),
        ]),
      );
      await flush();
    });

    const feed = result.current;
    expect(feed.runs.map((run) => run.runId)).toEqual([selectedRunId]);
    expect(feed.runs.map((run) => run.status)).toEqual(["completed"]);
    expect(feed.events.map((e) => e.caused_by)).toEqual([null, "1"]);
  });
});
