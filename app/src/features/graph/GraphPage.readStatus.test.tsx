// @vitest-environment jsdom

import type { GraphView } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VIEW } from "./compactGraph.test-support";

/** One `hylla_graph_open` call, ended by the test. */
interface ViewCall {
  answer(view: GraphView): void;
  refuse(why: string): void;
}

// The desktop at Tauri's IPC, answering before any module loads. Each test
// sets the graph's head and ends each view read by hand.
const desktop = vi.hoisted(() => ({
  head: { node_count: 1, edge_count: 0, max_snapshot: 1 },
  views: [] as ViewCall[],
}));
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  const { graphReplies } = await import("./compactGraph.test-support");
  const graph = graphReplies();
  mockIPC(
    (cmd, args) => {
      if (cmd === "hylla_list_artifacts")
        return [
          {
            artifact: { artifact_id: "big", branch: "main" },
            meta: { display_name: "big", latest_version: 1 },
          },
        ];
      if (cmd === "hylla_graph_published") return desktop.head;
      if (cmd === "hylla_graph_part") return graph.part(args);
      if (cmd === "hylla_graph_open") {
        const snapshot = desktop.head.max_snapshot;
        return new Promise<GraphView>((resolve, reject) => {
          desktop.views.push({ answer: resolve, refuse: reject });
        }).then((view) => graph.open(view, snapshot));
      }
      return null;
    },
    { shouldMockEvents: true },
  );
});

// The canvas needs WebGL, which jsdom lacks; this suite looks at what sits
// around it. A test that sets `canvas.real` mounts the real canvas over a
// renderer that cannot start, or with `canvas.unstoppable` over one that
// starts and then cannot stop.
const canvas = vi.hoisted(() => ({
  real: false,
  unstoppable: false,
  pending: false,
}));
vi.mock("./GraphCanvas", async (importOriginal) => {
  const real = await importOriginal<typeof import("./GraphCanvas")>();
  return {
    ...real,
    GraphCanvas: (props: Parameters<typeof real.GraphCanvas>[0]) =>
      canvas.real ? (
        <real.GraphCanvas {...props} />
      ) : (
        <div data-testid="canvas-stub" />
      ),
  };
});
vi.mock("@cosmos.gl/graph", () => ({
  Graph: class {
    // Never ready, so it draws nothing.
    readonly isReady = true;
    readonly ready = new Promise<void>(() => {});
    constructor() {
      if (!canvas.unstoppable && !canvas.pending) throw new Error("no WebGL");
    }
    setConfigPartial() {}
    getZoomLevel() {
      return 1;
    }
    stop() {
      if (canvas.unstoppable) throw new Error("no WebGL context");
    }
    destroy() {}
  },
}));

import GraphPage from "./GraphPage";
import { useGraphStore } from "./store";
import { POLL_INTERVAL_MS } from "./useGraphData";

// jsdom has no IntersectionObserver; the picker only watches whether its list
// is scrolled, which nothing here asks.
vi.stubGlobal(
  "IntersectionObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  },
);

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

const OVERDUE =
  "The graph is taking longer than 40 s. It is still loading in the background.";
const OVERDUE_WAITING =
  "The graph is taking longer than 40 s. It waits for an earlier read to end.";
const GIVEN_UP_OVER_VIEW =
  "the graph read was given up after 300 s; this view may be old";

/** The page's one status region for reads: it stays for the page's life. */
function announcer(): HTMLElement {
  const regions = document.querySelectorAll<HTMLElement>(
    '[data-testid="graph-read-announcer"]',
  );
  expect(regions).toHaveLength(1);
  expect(regions[0].getAttribute("role")).toBe("status");
  return regions[0];
}

/** The read's words as a screen reader hears them and as the page shows
 * them, or `null` when the page shows no line. */
function readStatus(): { spoken: string; shown: string } | null {
  const line = screen.queryByTestId("graph-read-status");
  const spoken = announcer().textContent ?? "";
  if (line === null) {
    expect(spoken).toBe("");
    return null;
  }
  expect(line.getAttribute("aria-hidden")).toBe("true");
  return { spoken, shown: line.textContent ?? "" };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  desktop.head = { node_count: 1, edge_count: 0, max_snapshot: 1 };
  desktop.views.length = 0;
  canvas.real = false;
  canvas.unstoppable = false;
  canvas.pending = false;
});

afterEach(async () => {
  cleanup();
  // End every read still running, so none holds the next test's reads.
  for (const call of desktop.views) call.answer(VIEW);
  await vi.advanceTimersByTimeAsync(0);
  vi.useRealTimers();
});

describe("the graph page while a read is slow", () => {
  it("says still loading in a quiet status line, heard at start and then every 30 s", async () => {
    render(<GraphPage />);
    await advance(0);
    expect(desktop.views).toHaveLength(1);
    expect(readStatus()).toBeNull();

    await advance(10_000);
    expect(readStatus()).toEqual({
      spoken: "Still loading",
      shown: "Still loading (10 s)",
    });
    await advance(5_000);
    expect(readStatus()).toEqual({
      spoken: "Still loading",
      shown: "Still loading (15 s)",
    });
    await advance(15_000);
    expect(readStatus()).toEqual({
      spoken: "Still loading (30 s)",
      shown: "Still loading (30 s)",
    });
    const line = screen.getByTestId("graph-read-status");
    expect(line.closest('[role="alert"]')).toBeNull();
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(desktop.views).toHaveLength(1);

    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(readStatus()).toBeNull();
  });

  it("keeps a loaded canvas through a slow refetch, with the line over it after 2 s, in one status region", async () => {
    render(<GraphPage />);
    const region = announcer();
    await advance(0);
    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();

    desktop.head = { ...desktop.head, max_snapshot: 2 };
    await advance(POLL_INTERVAL_MS);
    expect(desktop.views).toHaveLength(2);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(readStatus()).toBeNull();
    await advance(1_000);
    expect(readStatus()).toBeNull();
    await advance(1_000);
    expect(readStatus()).toEqual({
      spoken: "Refreshing…",
      shown: "Refreshing…",
    });

    await advance(8_000);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(readStatus()).toEqual({
      spoken: "Still loading",
      shown: "Still loading (10 s)",
    });
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(announcer()).toBe(region);

    await act(async () => desktop.views[1].answer(VIEW));
    await advance(0);
    expect(readStatus()).toBeNull();
    expect(announcer()).toBe(region);
  });

  it("says at 40 s that the read still runs, keeps counting, and its button only hides and says so", async () => {
    render(<GraphPage />);
    // The kept packages choice is read first; then the map's read starts.
    await advance(0);
    await advance(40_000);
    expect(screen.getByText("Graph unavailable")).toBeTruthy();
    expect(screen.getByText(OVERDUE)).toBeTruthy();
    expect(readStatus()?.shown).toBe("Still loading (40 s)");
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Hide" }));
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    await advance(20_000);
    expect(desktop.views).toHaveLength(1);
    expect(readStatus()?.shown).toBe("Still loading (60 s)");

    await act(async () => desktop.views[0].answer(VIEW));
    await advance(POLL_INTERVAL_MS);
    expect(desktop.views).toHaveLength(1);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(readStatus()).toBeNull();
  });

  it("keeps a shown view through an overdue refresh, says so over it once, and keeps it with Retry when the refresh is given up", async () => {
    render(<GraphPage />);
    await advance(0);
    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    desktop.head = { ...desktop.head, max_snapshot: 2 };
    await advance(POLL_INTERVAL_MS);
    expect(desktop.views).toHaveLength(2);

    await advance(40_000);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(readStatus()).toEqual({
      spoken: OVERDUE,
      shown: `${OVERDUE} Still loading (40 s)`,
    });
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Hide" })).toBeNull();
    await advance(30_000);
    expect(readStatus()).toEqual({
      spoken: OVERDUE,
      shown: `${OVERDUE} Still loading (70 s)`,
    });

    await advance(230_000);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(readStatus()).toEqual({
      spoken: GIVEN_UP_OVER_VIEW,
      shown: GIVEN_UP_OVER_VIEW,
    });
    await advance(POLL_INTERVAL_MS * 5);
    expect(desktop.views).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await advance(0);
    expect(desktop.views).toHaveLength(3);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(readStatus()).toBeNull();
  });

  it("counts the notice from the start of a wait behind a read of another scope, and says it waits", async () => {
    render(<GraphPage />);
    await advance(0);
    expect(desktop.views).toHaveLength(1);
    act(() =>
      useGraphStore
        .getState()
        .pick({ Artifact: { artifact_id: "small", branch: "main" } }),
    );
    await advance(0);
    expect(desktop.views).toHaveLength(1);

    await advance(40_000);
    expect(screen.getByText("Graph unavailable")).toBeTruthy();
    expect(screen.getByText(OVERDUE_WAITING)).toBeTruthy();
    expect(readStatus()?.shown).toBe(
      "Waiting for an earlier read to end (40 s)",
    );
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Hide" })).toBeTruthy();

    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    expect(desktop.views).toHaveLength(2);
    expect(screen.getByText(OVERDUE)).toBeTruthy();
    expect(readStatus()?.shown).toBe("Still loading (40 s)");

    // The give-up of its own read counts from that read's start, at 40 s.
    await advance(299_000);
    expect(
      screen.queryByText(
        "the graph read was given up after 300 s: no answer came",
      ),
    ).toBeNull();
    await advance(1_000);
    expect(
      screen.getByText(
        "the graph read was given up after 300 s: no answer came",
      ),
    ).toBeTruthy();
  });

  it("gives a read with no reply up at 300 s, says so, and Retry reads", async () => {
    render(<GraphPage />);
    await advance(0);
    await advance(300_000);
    expect(
      screen.getByText(
        "the graph read was given up after 300 s: no answer came",
      ),
    ).toBeTruthy();
    expect(readStatus()).toBeNull();
    expect(desktop.views).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await advance(0);
    expect(desktop.views).toHaveLength(2);
  });
});

describe("the graph page when a read fails", () => {
  it("offers no Retry for a broken scope link", async () => {
    window.history.replaceState(null, "", "/?artifact_id=big");
    try {
      render(<GraphPage />);
      await advance(0);
      expect(screen.getByText("Graph unavailable")).toBeTruthy();
      expect(screen.getByText(/Incomplete graph scope link/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    } finally {
      window.history.replaceState(null, "", "/");
    }
  });

  it("keeps reload and kind selection available while loading and after drawing fails", async () => {
    canvas.real = true;
    render(<GraphPage />);
    await advance(0);
    expect(screen.getByLabelText("Filter by kind")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Reload graph" }));
    await advance(0);
    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    expect(screen.getByText("Could not draw the graph.")).toBeTruthy();
    const filter = screen.getByLabelText("Filter by kind");
    fireEvent.change(filter, { target: { value: "code.function_item" } });
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await advance(POLL_INTERVAL_MS * 5);
    expect(screen.getByDisplayValue("code.function_item")).toBeTruthy();
    expect(desktop.views).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Reload graph" }));
    await advance(0);
    expect(desktop.views).toHaveLength(2);
  });

  it("marks a renderer that cannot stop as a failed read, so no read starts by itself", async () => {
    canvas.real = true;
    canvas.unstoppable = true;
    const page = render(<GraphPage />);
    await advance(0);
    await act(async () => desktop.views[0].answer(VIEW));
    await advance(0);
    expect(useGraphStore.getState().status).toBe("ready");

    page.unmount();
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: "Failed to stop graph renderer during cleanup: no WebGL context",
      failedRead: true,
    });
  });

  it("shows the reason with Retry, reads nothing on its own, and reads once on Retry", async () => {
    render(<GraphPage />);
    await advance(0);
    await act(async () => desktop.views[0].refuse("the core is down"));
    await advance(0);
    expect(screen.getByText("Graph unavailable")).toBeTruthy();
    expect(screen.getByText("the core is down")).toBeTruthy();

    await advance(POLL_INTERVAL_MS * 10);
    expect(desktop.views).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await advance(0);
    expect(desktop.views).toHaveLength(2);
    await act(async () => desktop.views[1].answer(VIEW));
    await advance(0);
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
  });
});

describe("the graph page with unfinished parts", () => {
  it("draws a view whose node has no summary and whose concept has no summary yet", async () => {
    render(<GraphPage />);
    await advance(0);
    const unfinished = {
      ...VIEW,
      concept_groups: [
        {
          concept_id: "__corpus__@concepts/root-concept",
          slug: "root-concept",
          summary: "",
          summary_missing: true,
          members: ["big@main/root"],
        },
      ],
    };
    // The one node is unenriched, so both parts are unfinished.
    expect(VIEW.nodes[0].enriched).toBe(false);
    await act(async () => desktop.views[0].answer(unfinished));
    await advance(0);
    expect(screen.getByTestId("canvas-stub")).toBeTruthy();
    expect(screen.queryByText("Graph unavailable")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(useGraphStore.getState()).toMatchObject({
      status: "ready",
      view: { node_total: 1, concept_groups: unfinished.concept_groups },
    });
  });
});

it("shows the current open’s timings, not the previous read after reload", async () => {
  canvas.real = true;
  canvas.pending = true;
  render(<GraphPage />);
  await advance(0);
  for (const [index, delay] of [31, 12].entries()) {
    if (index) {
      fireEvent.click(screen.getByRole("button", { name: "Reload graph" }));
      await advance(0);
    }
    await advance(delay);
    await act(async () => desktop.views[index].answer(VIEW));
    await advance(0);
    const status = screen.queryByTestId("graph-bar-status");
    if (status?.getAttribute("aria-expanded") === "false")
      fireEvent.click(status);
    expect(screen.getByTestId("graph-hud").textContent).toContain("Load times");
    fireEvent.click(screen.getByRole("button", { name: "Show load times" }));
    expect(screen.getByText(`Header: ${delay} ms`)).toBeTruthy();
    expect(screen.getByText(`Body: ${delay} ms`)).toBeTruthy();
    expect(screen.getByText("Original preparation: 1 ms")).toBeTruthy();
    if (index) expect(screen.queryByText("Header: 31 ms")).toBeNull();
  }
});
