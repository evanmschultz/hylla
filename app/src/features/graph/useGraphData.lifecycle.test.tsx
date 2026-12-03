// @vitest-environment jsdom

import { createHyllaClient, type GraphHead, type GraphView } from "@/lib/hylla";
import { act, cleanup, renderHook } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGraphStore } from "./store";
import { POLL_INTERVAL_MS, useGraphData } from "./useGraphData";

const ARTIFACT = { artifact_id: "poll-lifecycle", branch: "test" };
const SCOPE = { Artifact: ARTIFACT };
const BASE_URL = "http://graph-lifecycle.test";
const HEAD: GraphHead = { node_count: 2, edge_count: 1, max_snapshot: 1 };
const CHANGED_HEAD: GraphHead = { ...HEAD, max_snapshot: 2 };
const VIEW: GraphView = {
  nodes: ["root", "child"].map((name) => ({
    id: `${ARTIFACT.artifact_id}@${ARTIFACT.branch}/${name}`,
    name,
    kind: "code.function_item",
    has_children: name === "root",
    enriched: false,
  })),
  edges: [
    {
      from: `${ARTIFACT.artifact_id}@${ARTIFACT.branch}/root`,
      to: `${ARTIFACT.artifact_id}@${ARTIFACT.branch}/child`,
      edge_family: "contains",
      relation_kind: null,
    },
  ],
  node_total: 2,
  edge_total: 1,
  truncated: false,
  excluded: {
    nodes: 0,
    nodes_by_kind: {},
    edges_dangling_filtered: 0,
    edges_dangling_unresolved: 0,
    edges_left_out: 0,
  },
  concept_groups: [],
};
const CHANGED_VIEW: GraphView = {
  ...VIEW,
  nodes: VIEW.nodes.map((node) => ({ ...node, enriched: true })),
};

type Phase = "artifacts" | "head" | "view";
type Start = { phase: Phase; at: number };

// Holding headers keeps the real transport's connect deadline and decoder in play.
function graphServer() {
  const starts: Start[] = [];
  const unexpected: string[] = [];
  const pending = new Set<() => void>();
  let held: Phase | undefined;
  let failure: Phase | undefined;
  let refusal: Phase | undefined;
  let breakage: Phase | undefined;
  let head = HEAD;
  let view = VIEW;
  let activeHeads = 0;
  let maxActiveHeads = 0;

  const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input));
    let phase: Start["phase"];
    let payload: unknown;
    if (
      url.origin === BASE_URL &&
      url.pathname === "/artifacts" &&
      url.search === "" &&
      init?.method === "GET"
    ) {
      phase = "artifacts";
      payload = [
        {
          artifact: ARTIFACT,
          meta: { display_name: "Lifecycle", latest_version: 1 },
        },
      ];
    } else if (
      url.origin === BASE_URL &&
      url.pathname === "/graph_head" &&
      init?.method === "GET" &&
      url.searchParams.get("artifact_id") === ARTIFACT.artifact_id &&
      url.searchParams.get("branch") === ARTIFACT.branch &&
      [...url.searchParams].length === 2
    ) {
      phase = "head";
      payload = head;
    } else if (
      url.origin === BASE_URL &&
      url.pathname === "/graph_view" &&
      url.search === "" &&
      init?.method === "POST" &&
      init.body ===
        JSON.stringify({
          scope: SCOPE,
          kinds: [],
          include_packages: false,
          include_concept_groups: true,
        })
    ) {
      phase = "view";
      payload = view;
    } else {
      const message = `Unexpected request: ${init?.method} ${url} ${String(init?.body)}`;
      unexpected.push(message);
      throw new Error(message);
    }
    starts.push({ phase, at: Date.now() });
    const shouldFail = phase === failure;
    if (shouldFail) failure = undefined;
    const shouldRefuse = phase === refusal;
    if (shouldRefuse) refusal = undefined;
    const shouldBreak = phase === breakage;
    if (shouldBreak) breakage = undefined;
    if (phase === "head") {
      activeHeads += 1;
      maxActiveHeads = Math.max(maxActiveHeads, activeHeads);
    }
    try {
      if (phase === held) {
        await new Promise<void>((resolve, reject) => {
          const signal = init?.signal;
          const release = () => {
            pending.delete(release);
            signal?.removeEventListener("abort", abort);
            resolve();
          };
          const abort = () => {
            pending.delete(release);
            signal?.removeEventListener("abort", abort);
            reject(new DOMException("Aborted", "AbortError"));
          };
          pending.add(release);
          signal?.addEventListener("abort", abort, { once: true });
          if (signal?.aborted) abort();
        });
      }
      if (shouldFail) throw new TypeError("Connection lost");
      if (shouldRefuse)
        return new Response(JSON.stringify({ error: "the read failed" }), {
          status: 500,
          headers: { "content-type": "application/json" },
        });
      if (shouldBreak)
        return new Response(
          new ReadableStream({
            start(controller) {
              controller.enqueue(new TextEncoder().encode('{"nodes":'));
              controller.error(new TypeError("Connection lost"));
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      return new Response(JSON.stringify(payload), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    } finally {
      if (phase === "head") activeHeads -= 1;
    }
  });
  return {
    fetch,
    starts,
    unexpected,
    count: (phase: Start["phase"]) =>
      starts.filter((start) => start.phase === phase).length,
    hold(phase: Phase) {
      held = phase;
    },
    /** The next call of `phase` loses its connection: the core is away. */
    failNext(phase: Phase) {
      failure = phase;
    },
    /** The core answers the next call of `phase` with its own error. */
    refuseNext(phase: Phase) {
      refusal = phase;
    },
    /** The core starts its answer to the next call of `phase`, then the
     * stream breaks: the core was reached. */
    breakNext(phase: Phase) {
      breakage = phase;
    },
    change() {
      head = CHANGED_HEAD;
      view = CHANGED_VIEW;
    },
    release() {
      held = undefined;
      for (const release of pending) release();
    },
    get activeHeads() {
      return activeHeads;
    },
    get maxActiveHeads() {
      return maxActiveHeads;
    },
  };
}

let server: ReturnType<typeof graphServer>;
let savedStore: ReturnType<typeof useGraphStore.getState>;
let savedUrl: string;
let savedHistoryState: unknown;

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function release() {
  await act(async () => {
    server.release();
    await vi.advanceTimersByTimeAsync(0);
  });
}

async function mount(strict = false) {
  const client = createHyllaClient({
    transport: { kind: "http", baseUrl: BASE_URL },
  });
  const hook = renderHook(() => useGraphData(client), {
    wrapper: strict ? StrictMode : undefined,
  });
  await advance(0);
  expect(useGraphStore.getState()).toMatchObject({
    scope: SCOPE,
    head: HEAD,
    view: VIEW,
    revision: 1,
    status: "ready",
    error: null,
  });
  expect(server.count("view")).toBe(1);
  expect(server.activeHeads).toBe(0);
  expect(vi.getTimerCount()).toBe(1);
  return hook;
}

beforeEach(() => {
  savedStore = useGraphStore.getState();
  savedUrl = window.location.href;
  savedHistoryState = window.history.state;
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  window.history.replaceState(
    null,
    "",
    `/?artifact_id=${ARTIFACT.artifact_id}&branch=${ARTIFACT.branch}`,
  );
  vi.useFakeTimers();
  vi.setSystemTime(0);
  server = graphServer();
  vi.stubGlobal("fetch", server.fetch);
});

afterEach(async () => {
  try {
    // Drain only after unmount. Restoring real timers would hide a leaked interval.
    cleanup();
    await release();
    expect(server.unexpected).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    window.history.replaceState(savedHistoryState, "", savedUrl);
    useGraphStore.setState(savedStore, true);
  }
});

describe("useGraphData polling lifecycle over HTTP", () => {
  it("enters loading while initial artifacts are held, then becomes ready", async () => {
    useGraphStore.getState().setEmpty();
    expect(useGraphStore.getState().status).toBe("empty");
    server.hold("artifacts");
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: BASE_URL },
    });
    renderHook(() => useGraphData(client));
    await advance(0);

    expect(server.count("artifacts")).toBe(1);
    expect(server.count("head")).toBe(0);
    expect(server.count("view")).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      status: "loading",
      error: null,
      view: null,
      revision: 0,
    });

    await release();
    expect(useGraphStore.getState()).toMatchObject({
      scope: SCOPE,
      head: HEAD,
      view: VIEW,
      revision: 1,
      status: "ready",
      error: null,
    });
    expect(server.count("view")).toBe(1);
    expect(vi.getTimerCount()).toBe(1);
  });

  it("retains a poll error until an unchanged healthy head refetches the view", async () => {
    await mount();
    const baseline = server.count("head");
    const revision = useGraphStore.getState().revision;
    server.failNext("head");
    await advance(POLL_INTERVAL_MS);

    expect(server.count("head") - baseline).toBe(1);
    expect(server.count("view")).toBe(1);
    expect(useGraphStore.getState()).toMatchObject({
      head: HEAD,
      view: VIEW,
      revision,
      status: "error",
      error: "request to /graph_head failed",
    });
    server.hold("view");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(2);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toMatchObject({
      head: HEAD,
      view: VIEW,
      revision,
      status: "error",
      error: "request to /graph_head failed",
    });

    await release();
    expect(useGraphStore.getState()).toMatchObject({
      head: HEAD,
      view: VIEW,
      revision: revision + 1,
      status: "ready",
      error: null,
    });
    const recovered = useGraphStore.getState();
    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(3);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toBe(recovered);
  });

  it("shows a view read that ran past its deadline as the error, and reads again only on Retry", async () => {
    await mount();
    server.change();
    server.hold("view");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("view")).toBe(2);

    await advance(10_000);
    expect(useGraphStore.getState()).toMatchObject({
      view: VIEW,
      status: "error",
      error: "request to /graph_view timed out after 10000ms",
      failedRead: true,
      read: null,
    });
    await advance(POLL_INTERVAL_MS * 10);
    expect(server.count("view")).toBe(2);

    server.release();
    act(() => useGraphStore.getState().retry());
    await advance(0);
    expect(server.count("view")).toBe(3);
    expect(useGraphStore.getState()).toMatchObject({
      view: CHANGED_VIEW,
      status: "ready",
      error: null,
    });
  });

  it("keeps a failed view read failed through a failed head read, and reads again only on Retry", async () => {
    await mount();
    server.change();
    server.refuseNext("view");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toMatchObject({
      head: CHANGED_HEAD,
      status: "error",
      failedRead: true,
    });

    server.failNext("head");
    await advance(POLL_INTERVAL_MS);
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      failedRead: true,
    });
    await advance(POLL_INTERVAL_MS * 5);
    expect(server.count("view")).toBe(2);

    act(() => useGraphStore.getState().retry());
    await advance(0);
    expect(server.count("view")).toBe(3);
    expect(useGraphStore.getState()).toMatchObject({
      view: CHANGED_VIEW,
      status: "ready",
      error: null,
    });
  });

  it("keeps a view read whose answer began and then broke failed, and reads again only on Retry", async () => {
    await mount();
    server.change();
    server.breakNext("view");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toMatchObject({
      head: CHANGED_HEAD,
      status: "error",
      failedRead: true,
    });
    await advance(POLL_INTERVAL_MS * 5);
    expect(server.count("view")).toBe(2);

    act(() => useGraphStore.getState().retry());
    await advance(0);
    expect(server.count("view")).toBe(3);
    expect(useGraphStore.getState()).toMatchObject({
      view: CHANGED_VIEW,
      status: "ready",
    });
  });

  it("records the head when a read that served a pick of its own scope fails, so no read follows by itself", async () => {
    await mount();
    server.change();
    server.hold("view");
    server.refuseNext("view");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("view")).toBe(2);

    act(() => useGraphStore.getState().pick(SCOPE));
    await release();
    expect(useGraphStore.getState()).toMatchObject({
      head: CHANGED_HEAD,
      status: "error",
      failedRead: true,
    });
    await advance(POLL_INTERVAL_MS * 5);
    expect(server.count("view")).toBe(2);
  });

  it("discards a held poll rejection after unmount without a store write", async () => {
    const hook = await mount();
    server.hold("head");
    server.failNext("head");
    await advance(POLL_INTERVAL_MS);
    expect(server.activeHeads).toBe(1);
    const atUnmount = useGraphStore.getState();
    const callsAtUnmount = [...server.starts];

    hook.unmount();
    await release();
    expect(server.activeHeads).toBe(0);
    expect(useGraphStore.getState()).toBe(atUnmount);
    expect(server.starts).toEqual(callsAtUnmount);
    expect(vi.getTimerCount()).toBe(0);
    await advance(POLL_INTERVAL_MS * 3);
    expect(useGraphStore.getState()).toBe(atUnmount);
    expect(server.starts).toEqual(callsAtUnmount);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("skips occupied ticks, permits a zero-start window, then resumes", async () => {
    await mount();
    const baseline = server.count("head");
    const stable = useGraphStore.getState();
    server.hold("head");

    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(1);
    expect(server.activeHeads).toBe(1);
    await advance(5_000);

    expect(server.count("head") - baseline).toBe(1);
    expect(server.maxActiveHeads).toBe(1);
    expect(server.activeHeads).toBe(1);
    expect(server.count("view")).toBe(1);
    expect(useGraphStore.getState()).toBe(stable);
    // A browser window opened after the held request sees no new starts.
    expect(server.starts.filter((start) => start.at > 2_000)).toEqual([]);

    await release();
    expect(useGraphStore.getState()).toBe(stable);
    await advance(1_000);
    expect(server.count("head") - baseline).toBe(2);
    expect(server.starts[server.starts.length - 1]).toEqual({
      phase: "head",
      at: 8_000,
    });
    expect(server.maxActiveHeads).toBe(1);
    expect(server.count("view")).toBe(1);
    expect(useGraphStore.getState()).toBe(stable);
  });

  it("keeps the chain occupied until the changed view lands exactly once", async () => {
    await mount();
    const baseline = server.count("head");
    const revision = useGraphStore.getState().revision;
    server.change();
    server.hold("view");

    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(1);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toMatchObject({
      head: CHANGED_HEAD,
      view: VIEW,
      revision,
    });
    const awaitingView = useGraphStore.getState();
    await advance(POLL_INTERVAL_MS * 2);
    expect(server.count("head") - baseline).toBe(1);
    expect(server.count("view")).toBe(2);
    expect(useGraphStore.getState()).toBe(awaitingView);

    await release();
    expect(useGraphStore.getState()).toMatchObject({
      head: CHANGED_HEAD,
      view: CHANGED_VIEW,
      revision: revision + 1,
      status: "ready",
      error: null,
    });
    const refreshed = useGraphStore.getState();
    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(2);
    expect(server.count("view")).toBe(2);
    expect(server.maxActiveHeads).toBe(1);
    expect(useGraphStore.getState()).toBe(refreshed);
  });

  it.each<Exclude<Phase, "artifacts">>([
    "head",
    "view",
  ])("StrictMode cleanup discards a held %s and stops its interval", async (phase) => {
    const hook = await mount(true);
    server.change();
    server.hold(phase);
    const baseline = server.count("head");
    await advance(POLL_INTERVAL_MS);
    expect(server.count("head") - baseline).toBe(1);
    expect(server.count("view")).toBe(phase === "view" ? 2 : 1);
    const atUnmount = useGraphStore.getState();
    const callsAtUnmount = [...server.starts];

    hook.unmount();
    await release();
    expect(useGraphStore.getState()).toBe(atUnmount);
    expect(server.starts).toEqual(callsAtUnmount);
    expect(vi.getTimerCount()).toBe(0);
    await advance(POLL_INTERVAL_MS * 3);
    expect(server.starts).toEqual(callsAtUnmount);
    expect(server.maxActiveHeads).toBe(1);
    expect(useGraphStore.getState()).toBe(atUnmount);
    expect(vi.getTimerCount()).toBe(0);
  });
});
