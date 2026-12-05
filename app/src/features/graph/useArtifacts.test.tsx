// @vitest-environment jsdom

/**
 * The artifact picker and the graph reads it starts.
 *
 * The picker keeps up with the corpus: the list is read again when the app
 * stops waiting for an ingest, when the graph's head moves and when the
 * picker is opened, and the picker never says there are no artifacts beside
 * a drawn graph of one.
 *
 * The graph reads of the poller, after its own ticks and the picker's picks,
 * run over a fake client whose reads the test ends by hand: at most one
 * `graph_view` runs at a time, a slow one is waited for and said so, and a
 * failed one is shown with Retry and started again on its own only once for
 * each move of the head.
 */

import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { desktop } from "@/features/kanban/desktop.test-support";
import {
  type ArtifactRef,
  type ArtifactSummary,
  createHyllaClient,
  type GraphHead,
  type GraphView,
  type GraphViewQuery,
  type HyllaClient,
  HyllaClientError,
  type Scope,
} from "@/lib/hylla";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { act, useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { GraphShell } from "./GraphBar";
import { graphLayoutFor, useGraphBar } from "./graphLayout";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";
import { POLL_INTERVAL_MS, useGraphData } from "./useGraphData";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const NARROW = graphLayoutFor(514, 700);
const SEED: ArtifactRef = { artifact_id: "seed", branch: "main" };
const NEW: ArtifactRef = { artifact_id: "grown", branch: "main" };

function summary(ref: ArtifactRef): ArtifactSummary {
  return {
    artifact: ref,
    meta: { display_name: ref.artifact_id, latest_version: 1000000 },
  };
}

/** Reports a run the way the ingest box does. */
function Running({ run }: { run: boolean }): null {
  const { setIngestRun } = useGraphBar();
  useEffect(() => setIngestRun(run), [run, setIngestRun]);
  return null;
}

/** The desktop's artifact list, which a test changes as an ingest would. */
let listed: ArtifactSummary[] = [];

async function renderPicker(run = false) {
  const { client, calls } = desktop({
    hylla_list_artifacts: () => listed,
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 1 }),
  });
  const tree = (now: boolean) => (
    <GraphShell layout={NARROW}>
      <Running run={now} />
      <ArtifactPane client={client} />
    </GraphShell>
  );
  let result: ReturnType<typeof render> | undefined;
  await act(async () => {
    result = render(tree(run));
  });
  const rerun = async (now: boolean): Promise<void> => {
    await act(async () => {
      result?.rerender(tree(now));
    });
  };
  return {
    rerun,
    reads: () => calls("hylla_list_artifacts").length,
    statReads: () => calls("hylla_graph_stats").length,
  };
}

/** An observer that finds every row it watches in sight at once. */
function allInSight(): void {
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(
        private readonly report: (
          entries: { isIntersecting: boolean; target: Element }[],
        ) => void,
      ) {}
      observe(target: Element): void {
        this.report([{ isIntersecting: true, target }]);
      }
      unobserve(): void {}
      disconnect(): void {}
    },
  );
}

const ARTIFACT_A: ArtifactRef = { artifact_id: "big", branch: "main" };
const ARTIFACT_B: ArtifactRef = { artifact_id: "small", branch: "main" };
const SCOPE_A: Scope = { Artifact: ARTIFACT_A };
const SCOPE_B: Scope = { Artifact: ARTIFACT_B };
const HEAD_A: GraphHead = { node_count: 9, edge_count: 1, max_snapshot: 1 };
const HEAD_B: GraphHead = { node_count: 3, edge_count: 1, max_snapshot: 1 };

function viewOf(name: string): GraphView {
  return {
    nodes: [
      {
        id: `${name}/root`,
        name,
        kind: "code.function_item",
        has_children: false,
        enriched: false,
      },
    ],
    edges: [],
    node_total: 1,
    edge_total: 0,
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
}
const VIEW_A = viewOf("a");
const VIEW_B = viewOf("b");

/** What the page says once a read has run for 40 s. */
const OVERDUE =
  "The graph is taking longer than 40 s. It is still loading in the background.";
/** What the client says of a read it gave up at its hard limit. */
const GIVEN_UP = "the graph read was given up after 300 s: no answer came";

type GraphViewOutcome = Awaited<
  ReturnType<HyllaClient["graphViewWatched"]>["settled"]
>;

/** One `graph_view` call, ended by the test. */
interface Read {
  query: GraphViewQuery;
  startedAt: number;
  /** True once the call itself has ended on the backend. */
  ended: boolean;
  /** Answers, and the read has ended. */
  ok(view: GraphView): void;
  /** The backend refuses, and the read has ended. */
  fail(err: Error): void;
  /** The wait for the answer ran out; the read is still running. */
  timeout(): void;
  /** The transport gave the read up with its deadline, as HTTP does. */
  givenUp(): void;
  /** The running read answers late: its wait ran out, and its view is used. */
  lateOk(view: GraphView): void;
  /** The running read fails late, after its wait ran out. */
  lateFail(err: Error): void;
}

function fakeClient() {
  const reads: Read[] = [];
  /** The head each artifact reports now; a test moves one to move its data. */
  const heads = { a: HEAD_A, b: HEAD_B };
  /** Every scope `graph_head` was asked for, in order. */
  const headPolls: (Scope | null)[] = [];
  /** Errors the next `graph_head` calls throw, one each. */
  const headFailures: Error[] = [];
  /** While set, every `graph_head` call waits for it. */
  let headGate: Promise<void> | null = null;
  /** The most `graph_view` calls that ran on the backend at one time. */
  let mostRunning = 0;
  function graphViewWatched(query: GraphViewQuery) {
    let answered!: {
      resolve: (v: GraphView) => void;
      reject: (e: unknown) => void;
    };
    let ended!: (outcome: GraphViewOutcome) => void;
    const answer = new Promise<GraphView>((resolve, reject) => {
      answered = { resolve, reject };
    });
    const settled = new Promise<GraphViewOutcome>((resolve) => {
      ended = (outcome) => {
        read.ended = true;
        resolve(outcome);
      };
    });
    const read: Read = {
      query,
      startedAt: Date.now(),
      ended: false,
      ok(view) {
        answered.resolve(view);
        ended({ ok: true, view });
      },
      fail(err) {
        answered.reject(err);
        ended({ ok: false, error: err });
      },
      timeout() {
        answered.reject(
          new HyllaClientError("tauri", "invoke hylla_graph_view timed out", {
            timeoutMs: 10_000,
          }),
        );
      },
      givenUp() {
        const err = new HyllaClientError(
          "network",
          "request to /graph_view timed out after 10000ms",
          { timeoutMs: 10_000 },
        );
        // As the client builds it: the read's end comes first, the answer from it.
        ended({ ok: false, error: err });
        answered.reject(err);
      },
      lateOk: (view) => ended({ ok: true, view }),
      lateFail: (err) => ended({ ok: false, error: err }),
    };
    reads.push(read);
    mostRunning = Math.max(mostRunning, reads.filter((r) => !r.ended).length);
    return { answer, settled };
  }
  const client = {
    listArtifacts: async () =>
      [ARTIFACT_A, ARTIFACT_B].map((artifact) => ({
        artifact,
        meta: { display_name: artifact.artifact_id, latest_version: 1 },
      })),
    graphHead: async (scope: Scope | null) => {
      headPolls.push(scope);
      if (headGate) await headGate;
      if (headFailures.length > 0) throw headFailures.shift();
      return JSON.stringify(scope) === JSON.stringify(SCOPE_A)
        ? heads.a
        : heads.b;
    },
    graphView: (query: GraphViewQuery) => graphViewWatched(query).answer,
    graphViewWatched,
  } as unknown as HyllaClient;
  /** Holds every `graph_head` call until the returned function runs. */
  function holdHeads(): () => void {
    let open!: () => void;
    headGate = new Promise((resolve) => {
      open = resolve;
    });
    return () => {
      headGate = null;
      open();
    };
  }
  return {
    client,
    reads,
    heads,
    headPolls,
    headFailures,
    holdHeads,
    mostRunning: () => mostRunning,
  };
}

/** The error a view read over HTTP raises when the core drops the
 * connection before it sends a byte: a server that closes every connection
 * at once, so no other server can take its port. */
async function realAwayError(): Promise<Error> {
  const server = createServer();
  server.on("connection", (socket) => socket.destroy());
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  try {
    const read = createHyllaClient({
      transport: { kind: "http", baseUrl: `http://127.0.0.1:${port}` },
    }).graphViewWatched({
      scope: SCOPE_A,
      kinds: [],
      include_concept_groups: false,
    });
    // The same error rejects the answer; `settled` is the one read here.
    read.answer.catch(() => {});
    const outcome = await read.settled;
    if (outcome.ok) throw new Error("a closed connection answered a view read");
    return outcome.error as Error;
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

function mount(client: HyllaClient) {
  return renderHook(() => {
    useGraphData(client);
    return useArtifacts(client);
  });
}

let savedStore: ReturnType<typeof useGraphStore.getState>;

describe("the picker", () => {
  beforeEach(() => {
    listed = [];
    // The picker's lazy stats watch rows as they scroll into sight.
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
  });

  afterEach(() => {
    cleanup();
    clearMocks();
    vi.unstubAllGlobals();
    useGraphStore.setState({
      scope: null,
      head: null,
      view: null,
      status: "idle",
    });
  });

  describe("the artifact list", () => {
    it("is read again when the picker is opened, so an ingest that outlived the wait shows up", async () => {
      const { reads } = await renderPicker();
      const before = reads();
      listed = [summary(NEW)];
      await act(async () => {
        fireEvent.click(screen.getByTestId("graph-bar-artifacts"));
      });
      expect(reads()).toBe(before + 1);
      expect(screen.getByTestId("artifact-row-grown")).toBeTruthy();
    });

    it("refreshes every row's counts when the whole corpus's head moves", async () => {
      allInSight();
      listed = [summary(SEED), summary(NEW)];
      await act(async () => {
        useGraphStore.setState({ scope: "Corpus", status: "ready" });
      });
      const { statReads } = await renderPicker();
      await act(async () => {});
      const before = statReads();
      expect(before).toBe(2);
      await act(async () => {
        useGraphStore.setState({
          head: { node_count: 9, edge_count: 4, max_snapshot: 2 },
        });
      });
      await act(async () => {});
      expect(statReads()).toBe(before + 2);
    });

    it("is read again when an ingest ends, and shows the new artifact", async () => {
      const { rerun, reads } = await renderPicker(true);
      expect(screen.getByTestId("artifact-pane-empty")).toBeTruthy();
      const before = reads();
      listed = [summary(NEW)];
      await rerun(false);
      expect(reads()).toBe(before + 1);
      expect(screen.getByTestId("artifact-row-grown")).toBeTruthy();
      expect(screen.queryByTestId("artifact-pane-empty")).toBeNull();
    });

    it("is read again whenever the graph's head moves, and only then", async () => {
      const { reads } = await renderPicker();
      const before = reads();
      listed = [summary(SEED)];
      await act(async () => {
        useGraphStore.setState({
          scope: { Artifact: SEED },
          head: { node_count: 5, edge_count: 2, max_snapshot: 1 },
        });
      });
      expect(reads()).toBe(before + 1);
      expect(screen.getByTestId("artifact-row-seed")).toBeTruthy();
      // Nothing else reads it: no poll of its own.
      await act(async () => {
        useGraphStore.setState({ status: "loading" });
      });
      expect(reads()).toBe(before + 1);
    });

    it("never says there are none beside a drawn graph of an artifact", async () => {
      await renderPicker();
      expect(screen.getByTestId("artifact-pane-empty")).toBeTruthy();
      await act(async () => {
        useGraphStore.setState({
          scope: { Artifact: SEED },
          status: "ready",
        });
      });
      expect(screen.queryByTestId("artifact-pane-empty")).toBeNull();
      expect(screen.queryByText(/No artifacts/)).toBeNull();
    });

    it("is read once more when it lacks the artifact the graph draws", async () => {
      const { reads } = await renderPicker();
      const before = reads();
      listed = [summary(SEED)];
      await act(async () => {
        useGraphStore.setState({
          scope: { Artifact: SEED },
          status: "ready",
        });
      });
      expect(reads()).toBe(before + 1);
      expect(screen.getByTestId("artifact-row-seed")).toBeTruthy();
    });
  });

  describe("a row's stats", () => {
    it("are fetched once for a row still waiting its turn when the list is read again", async () => {
      const A: ArtifactRef = { artifact_id: "a", branch: "main" };
      const B: ArtifactRef = { artifact_id: "b", branch: "main" };
      let finishA = (): void => {};
      const asked: string[] = [];
      const client = {
        listArtifacts: () => Promise.resolve([summary(A), summary(B)]),
        graphStats: (scope: { Artifact: ArtifactRef }) => {
          asked.push(scope.Artifact.artifact_id);
          if (scope.Artifact.artifact_id === "a")
            return new Promise((resolve) => {
              finishA = () => resolve({ node_count: 1, edge_count: 0 });
            });
          return Promise.resolve({ node_count: 2, edge_count: 0 });
        },
        enrichmentCoverage: () => Promise.resolve({ coverage_ratio: 1 }),
      } as unknown as HyllaClient;
      const { result } = renderHook(() => useArtifacts(client));
      await act(async () => {});
      // A takes the one slot; B waits its turn.
      act(() => {
        result.current.requestStats(A);
        result.current.requestStats(B);
      });
      expect(asked).toEqual(["a"]);
      // The list is read again, and B is asked for again while it still waits.
      await act(async () => {
        result.current.reload("all");
      });
      act(() => {
        result.current.requestStats(B);
      });
      await act(async () => {
        finishA();
      });
      await act(async () => {});
      expect(asked.filter((id) => id === "b")).toEqual(["b"]);
    });
  });
});

describe("the graph reads", () => {
  beforeEach(() => {
    savedStore = useGraphStore.getState();
    useGraphStore.setState(useGraphStore.getInitialState(), true);
    vi.useFakeTimers();
    vi.setSystemTime(0);
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    useGraphStore.setState(savedStore, true);
  });

  describe("one graph read at a time", () => {
    it("starts no second read while the first has not ended", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(0);
      expect(reads).toHaveLength(1);

      await advance(30_000);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState().status).toBe("loading");
    });

    it("uses a read that ends after the ten second wait", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(15_000);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
        scope: SCOPE_A,
      });
      expect(reads).toHaveLength(1);
    });

    it("shows a read whose wait ran out as still loading, not as an error", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(0);
      expect(useGraphStore.getState().read).toEqual({
        since: 0,
        stalled: false,
      });
      await advance(10_000);
      reads[0].timeout();
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "loading",
        error: null,
        read: { since: 0, stalled: true },
      });

      await advance(20_000);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState().read?.stalled).toBe(true);
    });

    it("shows a read the transport gave up as the error at once, never as still loading", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(10_000);
      const seen: (boolean | undefined)[] = [];
      const stop = useGraphStore.subscribe((s) => seen.push(s.read?.stalled));
      await act(async () => reads[0].givenUp());
      await advance(0);
      stop();
      expect(seen).not.toContain(true);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: "request to /graph_view timed out after 10000ms",
        failedRead: true,
        read: null,
      });

      await advance(POLL_INTERVAL_MS * 10);
      expect(reads).toHaveLength(1);
    });

    it("uses the view of a read that answers after its wait ran out, with no second read", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(15_000);
      expect(useGraphStore.getState().read?.stalled).toBe(true);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
        scope: SCOPE_A,
        read: null,
      });
    });

    it("shows the error of a read that fails after its wait ran out, and starts no new read until Retry", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(15_000);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].lateFail(new Error("backend down")));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: "backend down",
        failedRead: true,
        read: null,
      });
      await advance(POLL_INTERVAL_MS * 10);
      expect(reads).toHaveLength(1);

      act(() => useGraphStore.getState().retry());
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(reads[1].startedAt).toBe(45_000);
      await act(async () => reads[1].ok(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
        read: null,
      });
    });

    it("frees the poller when a read is given up at its hard limit: Retry reads at once", async () => {
      const { client, reads } = fakeClient();
      mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(290_000);
      expect(reads).toHaveLength(1);
      await act(async () =>
        reads[0].lateFail(
          new HyllaClientError("tauri", GIVEN_UP, { timeoutMs: 300_000 }),
        ),
      );
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: GIVEN_UP,
        failedRead: true,
        read: null,
      });

      act(() => useGraphStore.getState().retry());
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(useGraphStore.getState().status).toBe("loading");
    });

    it("lets a picker click win over a stalled read that answers late", async () => {
      const { client, reads } = fakeClient();
      const hook = mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(0);
      expect(useGraphStore.getState().read?.stalled).toBe(true);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(reads[1].query.scope).toEqual(SCOPE_B);
      expect(useGraphStore.getState()).toMatchObject({
        view: null,
        status: "loading",
        read: { since: 10_000, stalled: true },
      });

      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        view: VIEW_B,
      });
    });

    it("reads again after the backend refused, while the head stands still, only when Retry is pressed", async () => {
      const { client, reads, headPolls } = fakeClient();
      mount(client);
      await advance(0);
      await act(async () => reads[0].fail(new Error("backend down")));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: "backend down",
        failedRead: true,
      });
      expect(reads).toHaveLength(1);

      headPolls.length = 0;
      await advance(POLL_INTERVAL_MS * 5);
      expect(headPolls).toHaveLength(5);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState().error).toBe("backend down");

      act(() => useGraphStore.getState().retry());
      await advance(0);
      expect(reads).toHaveLength(2);
      await act(async () => reads[1].ok(VIEW_A));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        error: null,
        view: VIEW_A,
      });
    });

    it("lets a picker click wait for the poller's read, and the click's scope wins", async () => {
      const { client, reads } = fakeClient();
      const hook = mount(client);
      await advance(0);
      expect(reads).toHaveLength(1);
      expect(reads[0].query.scope).toEqual(SCOPE_A);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(reads[1].query.scope).toEqual(SCOPE_B);
      expect(useGraphStore.getState().view).toBeNull();

      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        view: VIEW_B,
      });
    });

    it("lets the last of two quick picks win", async () => {
      const { client, reads } = fakeClient();
      const hook = mount(client);
      await advance(0);
      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      expect(reads).toHaveLength(2);
      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_A);
      });
      await advance(0);
      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      expect(reads).toHaveLength(3);
      expect(reads[2].query.scope).toEqual(SCOPE_A);
      await act(async () => reads[2].ok(VIEW_A));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        scope: SCOPE_A,
        view: VIEW_A,
      });
    });
  });

  describe("one scope for the poller and the picker", () => {
    it("shows a failed graph_head of a pick, then reads the pick's view once the head answers", async () => {
      const { client, reads, headFailures } = fakeClient();
      const hook = mount(client);
      await advance(0);
      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);

      headFailures.push(new Error("head down"));
      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: "head down",
        failedRead: false,
        scope: SCOPE_B,
      });
      expect(reads).toHaveLength(1);

      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(2);
      expect(reads[1].query.scope).toEqual(SCOPE_B);
      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        head: HEAD_B,
        view: VIEW_B,
      });
    });

    it("keeps a pick made while the bootstrap probes the artifacts", async () => {
      const { client, reads, holdHeads } = fakeClient();
      const release = holdHeads();
      const hook = mount(client);
      await advance(0);
      expect(reads).toHaveLength(0);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      release();
      await advance(0);
      expect(reads).toHaveLength(1);
      expect(reads[0].query.scope).toEqual(SCOPE_B);
      await act(async () => reads[0].ok(VIEW_B));
      await advance(POLL_INTERVAL_MS * 2);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        view: VIEW_B,
      });
    });

    const OFFSET = (head: GraphHead): GraphHead => ({
      ...head,
      max_snapshot: head.max_snapshot + 1,
    });

    async function pickedB() {
      const fake = fakeClient();
      const hook = mount(fake.client);
      await advance(0);
      await act(async () => fake.reads[0].ok(VIEW_A));
      await advance(0);
      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      await act(async () => fake.reads[1].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        scope: SCOPE_B,
        view: VIEW_B,
      });
      return fake;
    }

    it("polls the pressed artifact's head, not the one picked at start", async () => {
      const { reads, headPolls, heads } = await pickedB();
      headPolls.length = 0;
      heads.a = OFFSET(heads.a);

      await advance(POLL_INTERVAL_MS * 2);
      expect(headPolls).toEqual([SCOPE_B, SCOPE_B]);
      expect(reads).toHaveLength(2);
      expect(useGraphStore.getState()).toMatchObject({
        scope: SCOPE_B,
        view: VIEW_B,
        head: HEAD_B,
      });
    });

    it("keeps the pressed artifact's view when a poll fails once, then recovers on it", async () => {
      const { reads, headFailures } = await pickedB();
      headFailures.push(new Error("blip"));
      await advance(POLL_INTERVAL_MS);
      expect(useGraphStore.getState().status).toBe("error");

      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(3);
      expect(reads[2].query.scope).toEqual(SCOPE_B);
      await act(async () => reads[2].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        view: VIEW_B,
      });
    });

    it("refetches the pressed artifact when its own head moves", async () => {
      const { reads, heads } = await pickedB();
      heads.b = OFFSET(heads.b);

      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(3);
      expect(reads[2].query.scope).toEqual(SCOPE_B);
      await act(async () => reads[2].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        scope: SCOPE_B,
        head: heads.b,
        view: VIEW_B,
      });
    });

    it("never writes the old artifact's view over a pick made while its refetch waited", async () => {
      const { client, reads, heads } = fakeClient();
      const hook = mount(client);
      await advance(0);
      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);

      heads.a = OFFSET(heads.a);
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(2);
      expect(reads[1].query.scope).toEqual(SCOPE_A);
      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      await act(async () => reads[1].ok(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(3);
      expect(reads[2].query.scope).toEqual(SCOPE_B);
      await act(async () => reads[2].ok(VIEW_B));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        scope: SCOPE_B,
        view: VIEW_B,
      });
    });
  });

  describe("a read that outlives its wait holds the one read slot", () => {
    it("says at 40 s that the read still runs, and starts no second read on Retry or poll", async () => {
      const { client, reads, mostRunning } = fakeClient();
      mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(30_000);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: OVERDUE,
        failedRead: false,
        read: { since: 0, stalled: true },
      });

      act(() => useGraphStore.getState().retry());
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "loading",
        read: { since: 0, stalled: true },
      });
      await advance(60_000);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(POLL_INTERVAL_MS * 3);
      expect(reads).toHaveLength(1);
      expect(mostRunning()).toBe(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
        read: null,
      });
    });

    it("serves a pick of another scope when the slow read ends, drops its view, and counts the wait", async () => {
      const { client, reads, mostRunning } = fakeClient();
      const hook = mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(35_000);
      expect(useGraphStore.getState().error).toBe(OVERDUE);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "loading",
        scope: SCOPE_B,
        read: { since: 45_000, stalled: true },
      });
      await advance(30_000);
      expect(reads).toHaveLength(1);

      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(reads[1].query.scope).toEqual(SCOPE_B);
      expect(useGraphStore.getState()).toMatchObject({
        view: null,
        read: { since: 45_000, stalled: true },
      });
      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      expect(mostRunning()).toBe(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_B,
        view: VIEW_B,
        read: null,
      });
    });

    it("uses the late view when the same scope is picked again while its read runs", async () => {
      const { client, reads } = fakeClient();
      const hook = mount(client);
      await advance(10_000);
      reads[0].timeout();
      await advance(0);

      act(() => {
        hook.result.current.selectArtifact(ARTIFACT_A);
      });
      await advance(0);
      expect(useGraphStore.getState().read).toEqual({
        since: 0,
        stalled: true,
      });
      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(POLL_INTERVAL_MS * 3);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        scope: SCOPE_A,
        view: VIEW_A,
        head: HEAD_A,
      });
    });

    it("lets a new mount join the read an old mount left on the core", async () => {
      const { client, reads } = fakeClient();
      const first = mount(client);
      await advance(10_000);
      reads[0].timeout();
      first.unmount();

      mount(client);
      await advance(0);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState().read).toEqual({
        since: 0,
        stalled: true,
      });
      await act(async () => reads[0].lateOk(VIEW_A));
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(1);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
      });
    });
  });

  describe("after a failed read, the poller keeps reading the head", () => {
    it("when the core comes back at the same head, reads again by itself only after a core that was away, else on Retry", async () => {
      const cases: { name: string; error: Error; byItself: boolean }[] = [
        {
          name: "recovers with no click when the core comes back",
          error: new HyllaClientError(
            "network",
            "request to /graph_view failed",
          ),
          byItself: true,
        },
        {
          name: "keeps a failed read failed and reads on Retry",
          error: new Error("core down"),
          byItself: false,
        },
      ];
      for (const c of cases) {
        useGraphStore.setState(useGraphStore.getInitialState(), true);
        const { client, reads, headFailures } = fakeClient();
        const page = mount(client);
        await advance(0);
        await act(async () => reads[0].fail(c.error));
        await advance(0);
        headFailures.push(new Error("head down"), new Error("head down"));
        await advance(POLL_INTERVAL_MS * 2);
        expect(useGraphStore.getState().status, c.name).toBe("error");
        expect(reads, c.name).toHaveLength(1);

        await advance(POLL_INTERVAL_MS * 3);
        if (c.byItself) {
          expect(reads, c.name).toHaveLength(2);
        } else {
          expect(useGraphStore.getState().failedRead, c.name).toBe(true);
          expect(reads, c.name).toHaveLength(1);
          act(() => useGraphStore.getState().retry());
          await advance(0);
          expect(reads, c.name).toHaveLength(2);
        }
        await act(async () => reads[1].ok(VIEW_A));
        await advance(POLL_INTERVAL_MS * 3);
        expect(reads, c.name).toHaveLength(2);
        expect(useGraphStore.getState(), c.name).toMatchObject({
          status: "ready",
          error: null,
          view: VIEW_A,
        });
        page.unmount();
      }
    });

    it("reads again by itself at the same head only when the core was away, never after the core failed the read", async () => {
      // A real failed fetch of the view: the error the HTTP leg raises when
      // no core listens, so the "away" rule is held to the transport's bytes.
      vi.useRealTimers();
      const away = await realAwayError();
      vi.useFakeTimers();
      vi.setSystemTime(0);
      const cases: {
        name: string;
        error: Error;
        headDown: boolean;
        reads: number;
      }[] = [
        {
          name: "a read given up at its limit",
          error: new HyllaClientError("tauri", GIVEN_UP, {
            timeoutMs: 300_000,
          }),
          headDown: true,
          reads: 1,
        },
        {
          name: "an error the core answered",
          error: new HyllaClientError("http", "500 /graph_view: read failed", {
            status: 500,
          }),
          headDown: true,
          reads: 1,
        },
        {
          name: "a core that could not be reached",
          error: new HyllaClientError(
            "network",
            "request to /graph_view failed",
          ),
          headDown: false,
          reads: 2,
        },
        {
          name: "an answer the core began and then stalled or broke",
          error: new HyllaClientError(
            "network",
            "body read from /graph_view timed out after 30000ms",
            { responded: true },
          ),
          headDown: true,
          reads: 1,
        },
        {
          name: "a phone link that dropped after the call left the phone",
          error: new HyllaClientError("tauri", "link down", {
            cause: new RemoteError("disconnected", "link dropped"),
          }),
          headDown: true,
          reads: 1,
        },
        {
          name: "a phone link the desktop broke after the call left the phone",
          error: new HyllaClientError("tauri", "link down", {
            cause: new RemoteError("protocol", "bad frame"),
          }),
          headDown: true,
          reads: 1,
        },
        {
          name: "a real fetch of the view that found no core",
          error: away,
          headDown: false,
          reads: 2,
        },
        {
          name: "a phone link that was down before the call left",
          error: new HyllaClientError("tauri", "link down", {
            cause: new RemoteNotConnected("hylla_graph_view"),
          }),
          headDown: false,
          reads: 2,
        },
        {
          name: "a phone call that never left on a dropping link",
          error: new HyllaClientError("tauri", "link down", {
            cause: new RemoteError(
              "disconnected",
              "link dropped",
              undefined,
              true,
            ),
          }),
          headDown: false,
          reads: 2,
        },
      ];
      for (const c of cases) {
        useGraphStore.setState(useGraphStore.getInitialState(), true);
        const { client, reads, headFailures } = fakeClient();
        const page = mount(client);
        await advance(0);
        await act(async () => reads[0].fail(c.error));
        await advance(0);
        if (c.headDown) {
          headFailures.push(new Error("head down"));
          await advance(POLL_INTERVAL_MS);
        }
        await advance(POLL_INTERVAL_MS);
        expect(reads, c.name).toHaveLength(c.reads);
        page.unmount();
      }
    });

    it("reads again by itself at most once for each head while the core keeps dropping the read", async () => {
      const { client, reads, heads } = fakeClient();
      mount(client);
      const dropped = () =>
        new HyllaClientError("network", "request to /graph_view failed");
      await advance(0);
      await act(async () => reads[0].fail(dropped()));
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(2);
      // The head answers, yet the read is dropped again: the core is not
      // away, so the page waits for Retry or a head move.
      await act(async () => reads[1].fail(dropped()));
      await advance(POLL_INTERVAL_MS * 3);
      expect(reads).toHaveLength(2);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        failedRead: true,
      });
      heads.a = { ...HEAD_A, max_snapshot: 2 };
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(3);
    });

    it("reads again by itself after a failed head poll, even when the core drops that read too", async () => {
      const { client, reads, headFailures } = fakeClient();
      mount(client);
      await advance(0);
      await act(async () => reads[0].ok(VIEW_A));
      headFailures.push(new Error("head down"));
      await advance(POLL_INTERVAL_MS);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        failedRead: false,
      });
      // The head answers; the core drops again before the view read leaves.
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(2);
      await act(async () =>
        reads[1].fail(
          new HyllaClientError("network", "request to /graph_view failed"),
        ),
      );
      expect(useGraphStore.getState().failedRead).toBe(false);
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(3);
      await act(async () => reads[2].ok(VIEW_A));
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        view: VIEW_A,
      });
    });

    it("reads once by itself when the head moves after a failed read", async () => {
      const { client, reads, heads } = fakeClient();
      mount(client);
      await advance(0);
      await act(async () => reads[0].fail(new Error("view down")));
      await advance(0);

      heads.a = { ...heads.a, max_snapshot: heads.a.max_snapshot + 1 };
      await advance(POLL_INTERVAL_MS);
      expect(reads).toHaveLength(2);
      await act(async () => reads[1].ok(VIEW_A));
      await advance(0);
      expect(useGraphStore.getState()).toMatchObject({
        status: "ready",
        head: heads.a,
        view: VIEW_A,
      });
    });

    it("reads a view that always fails during a live ingest at most once per head move, never two at once", async () => {
      const { client, reads, heads, mostRunning } = fakeClient();
      mount(client);
      await advance(0);
      await act(async () => reads[0].fail(new Error("view down")));
      await advance(0);

      for (let move = 1; move <= 4; move += 1) {
        heads.a = { ...heads.a, max_snapshot: heads.a.max_snapshot + 1 };
        await advance(POLL_INTERVAL_MS);
        expect(reads).toHaveLength(move + 1);
        await advance(POLL_INTERVAL_MS * 3);
        expect(reads).toHaveLength(move + 1);
        await act(async () => reads[move].fail(new Error("view down")));
        await advance(POLL_INTERVAL_MS * 3);
        expect(reads).toHaveLength(move + 1);
        expect(useGraphStore.getState()).toMatchObject({
          status: "error",
          failedRead: true,
        });
      }
      expect(mostRunning()).toBe(1);
    });

    it("never lets a late head failure overwrite a Retry just pressed", async () => {
      const { client, reads, headFailures, holdHeads } = fakeClient();
      mount(client);
      await advance(0);
      await act(async () => reads[0].fail(new Error("view down")));
      await advance(0);

      const release = holdHeads();
      await advance(POLL_INTERVAL_MS);
      headFailures.push(new Error("head down"));
      act(() => useGraphStore.getState().retry());
      const seen: string[] = [];
      const stop = useGraphStore.subscribe((s) => seen.push(s.status));
      release();
      await advance(0);
      stop();
      expect(seen).not.toContain("error");
      expect(reads).toHaveLength(2);
    });
  });

  describe("a pick belongs to the mount it was made in", () => {
    afterEach(() => {
      window.history.replaceState(null, "", "/");
    });

    it("lets a later mount honour the URL link and its check", async () => {
      const { client, reads } = fakeClient();
      const first = mount(client);
      await advance(0);
      await act(async () => reads[0].ok(VIEW_A));
      await advance(0);
      act(() => {
        first.result.current.selectArtifact(ARTIFACT_B);
      });
      await advance(0);
      await act(async () => reads[1].ok(VIEW_B));
      await advance(0);
      first.unmount();

      window.history.replaceState(null, "", "/?artifact_id=gone&branch=main");
      mount(client);
      await advance(0);
      expect(reads).toHaveLength(2);
      expect(useGraphStore.getState()).toMatchObject({
        status: "error",
        error: 'Unknown graph scope "gone@main" — not in the ingested corpus.',
        retryable: false,
      });
    });
  });
});
