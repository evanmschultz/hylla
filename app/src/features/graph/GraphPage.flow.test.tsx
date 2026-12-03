// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/** One read the test ends by hand. */
interface Held {
  answer(value: unknown): void;
}

// The desktop at Tauri's IPC, answering before any module loads. The map's
// view reads wait until the test ends them; the flow answers at once.
const desktop = vi.hoisted(() => ({
  views: [] as Held[],
  flows: [] as unknown[],
  layout: "flow" as unknown,
  saved: [] as unknown[],
  /** How many more canvas mounts say they are ready. */
  readyMounts: 0,
}));
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd, args) => {
      if (cmd === "hylla_list_artifacts")
        return [
          {
            artifact: { artifact_id: "big", branch: "main" },
            meta: { display_name: "big", latest_version: 1 },
          },
        ];
      if (cmd === "hylla_graph_head")
        return { node_count: 2, edge_count: 1, max_snapshot: 1 };
      if (cmd === "hylla_graph_view")
        return new Promise((resolve) =>
          desktop.views.push({ answer: resolve }),
        );
      if (cmd === "hylla_node_detail") return new Promise(() => {});
      if (cmd === "hylla_search")
        return { items: [], next_cursor: null, truncated: false };
      if (cmd === "hylla_app_store_get") {
        const { key } = args as { key: string };
        return key === "graph.layout" ? desktop.layout : null;
      }
      if (cmd === "hylla_app_store_set") {
        desktop.saved.push(args);
        return null;
      }
      if (cmd === "hylla_flow_view") {
        desktop.flows.push(args);
        return {
          focus: "big@main/root",
          nodes: [
            {
              id: "big@main/root",
              kind: "code.function_item",
              name: "root",
              column: 0,
              via: null,
              more_up: false,
              more_down: false,
            },
            {
              id: "big@main/leaf",
              kind: "code.function_item",
              name: "leaf",
              column: 1,
              via: "big@main/root",
              more_up: false,
              more_down: false,
            },
          ],
          edges: [
            {
              from: "big@main/root",
              to: "big@main/leaf",
              family: "depends_on",
              verb: "calls",
            },
          ],
          truncation: {
            depth_limited_up: false,
            depth_limited_down: false,
            nodes_cut: 0,
            edges_cut: 0,
            capped_hubs: [],
          },
          missing_focus: false,
        };
      }
      return null;
    },
    { shouldMockEvents: true },
  );
});

vi.mock("./GraphCanvas", async (importOriginal) => {
  const real = await importOriginal<typeof import("./GraphCanvas")>();
  const { useEffect } = await import("react");
  return {
    ...real,
    GraphCanvas: ({ onReady }: { onReady?: () => void }) => {
      useEffect(() => {
        if (desktop.readyMounts <= 0) return;
        desktop.readyMounts -= 1;
        onReady?.();
      }, [onReady]);
      return <div data-testid="canvas-stub" />;
    },
  };
});
vi.mock("../flow/layout/levelLayoutClient", async () => {
  const { levelLayout } = await import("../flow/layout/levelLayout");
  return {
    createLevelLayoutClient: () => ({
      layout: (graph: Parameters<typeof levelLayout>[0], options = {}) =>
        Promise.resolve({ result: levelLayout(graph, options), ms: 0 }),
      dispose: () => {},
    }),
  };
});

import GraphPage from "./GraphPage";
import { useGraphStore } from "./store";

const realGetContext = HTMLCanvasElement.prototype.getContext;
beforeAll(() => {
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
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly callback: ResizeObserverCallback) {}
      observe(target: Element) {
        this.callback(
          [
            {
              target,
              contentRect: { width: 1200, height: 800 },
            } as unknown as ResizeObserverEntry,
          ],
          this as unknown as ResizeObserver,
        );
      }
      unobserve() {}
      disconnect() {}
    },
  );
  HTMLCanvasElement.prototype.getContext = (() => null) as never;
});
afterAll(() => {
  vi.unstubAllGlobals();
  HTMLCanvasElement.prototype.getContext = realGetContext;
});

beforeEach(() => {
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  useGraphStore.setState({ selection: "big@main/root" });
  desktop.views.length = 0;
  desktop.flows.length = 0;
  desktop.saved.length = 0;
  desktop.layout = "flow";
  desktop.readyMounts = 0;
});
afterEach(async () => {
  cleanup();
  // End every map read still running, so none holds the next test's reads.
  for (const view of desktop.views) view.answer({ nodes: [], edges: [] });
  await act(async () => {});
});

/** A map view of one node. */
const VIEW = {
  nodes: [
    {
      id: "big@main/root",
      name: "root",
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
  },
  concept_groups: [],
};

/** The flow's boxes, by name. */
const boxes = () =>
  [...document.querySelectorAll("[data-flow-node]")]
    .map((el) => (el.getAttribute("aria-label") ?? "").split(",")[0])
    .sort();

describe("the graph page in the Flow layout", () => {
  it("draws the flow of the selection while the map is still loading", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(useGraphStore.getState().status).toBe("loading");
    expect(desktop.views).toHaveLength(1);
    expect(desktop.flows).toEqual([
      {
        query: {
          scope: { Artifact: { artifact_id: "big", branch: "main" } },
          request: {
            focus: "big@main/root",
            mode: "calls",
            hops_up: 1,
            hops_down: 1,
          },
        },
      },
    ]);
    expect(screen.queryByRole("status", { name: "Loading graph" })).toBeNull();
  });

  it("keeps the flow when the map's read fails", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    act(() => useGraphStore.getState().setError("the map broke", true));
    expect(boxes()).toEqual(["leaf", "root"]);
    expect(screen.queryByText("Graph unavailable")).toBeNull();
  });

  it("shows the node's detail beside the flow, with no Pin for the map", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(screen.getByRole("region", { name: "Node detail" })).toBeTruthy();
    expect(screen.queryByTestId("node-detail-pin")).toBeNull();
    expect(useGraphStore.getState().flowShown).toBe(true);
  });

  it("switches back to the map by the Graph choice, and keeps the choice", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    const choice = screen.getByRole("radio", { name: "Graph" });
    expect(
      screen.getByRole("radio", { name: "Flow" }).getAttribute("aria-checked"),
    ).toBe("true");
    fireEvent.click(choice);
    await waitFor(() => expect(boxes()).toEqual([]));
    expect(screen.getByRole("status", { name: "Loading graph" })).toBeTruthy();
    await waitFor(() =>
      expect(desktop.saved).toContainEqual(
        expect.objectContaining({ key: "graph.layout", value: "graph" }),
      ),
    );
    expect(useGraphStore.getState().flowShown).toBe(false);
  });

  it("gives the node's detail its own room beside the flow, never over it", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    const frame = screen.getByTestId("graph-flow-frame");
    const flow = screen.getByTestId("graph-flow-root");
    const room = screen.getByTestId("graph-flow-detail-room");
    const panel = screen.getByTestId("node-detail-panel");
    expect(flow.parentElement).toBe(frame);
    expect(room.parentElement).toBe(frame);
    expect(frame.getAttribute("data-detail-room")).toBe("side");
    expect(frame.classList.contains("flex-row")).toBe(true);
    expect(room.classList.contains("w-80")).toBe(true);
    expect(room.classList.contains("shrink-0")).toBe(true);
    expect(room.contains(panel)).toBe(true);
    expect(flow.contains(panel)).toBe(false);
    expect(flow.classList.contains("flex-1")).toBe(true);
    // Closed, the room takes no width: the flow has it all again.
    act(() => useGraphStore.getState().select(null));
    expect(screen.queryByTestId("node-detail-panel")).toBeNull();
    expect(frame.getAttribute("data-detail-room")).toBe("none");
    expect(room.classList.contains("w-80")).toBe(false);
  });

  it("keeps the sheet's room under the flow where the detail is a sheet", async () => {
    const rect = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockReturnValue({
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        right: 600,
        bottom: 700,
        width: 600,
        height: 700,
        toJSON: () => ({}),
      } as DOMRect);
    try {
      render(<GraphPage />);
      await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
      const frame = screen.getByTestId("graph-flow-frame");
      const room = screen.getByTestId("graph-flow-detail-room");
      expect(screen.getByTestId("node-detail-panel").dataset.sheet).toBe(
        "true",
      );
      expect(frame.getAttribute("data-detail-room")).toBe("bottom");
      expect(frame.classList.contains("flex-col")).toBe(true);
      expect(room.classList.contains("h-[45%]")).toBe(true);
      expect(room.contains(screen.getByTestId("node-detail-panel"))).toBe(true);
    } finally {
      rect.mockRestore();
    }
  });

  it("offers the search field, so a node can be picked in Flow", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(screen.getByLabelText("Search query")).toBeTruthy();
  });

  it("says the renderer is missing back on the map until the new canvas is ready", async () => {
    desktop.layout = "graph";
    desktop.readyMounts = 1;
    render(<GraphPage />);
    await waitFor(() => expect(desktop.views).toHaveLength(1));
    await act(async () => desktop.views[0]?.answer(VIEW));
    const summary = () => screen.getByTestId("graph-data-summary").textContent;
    await waitFor(() => expect(summary()).toContain("renderer: ready"));
    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    fireEvent.click(screen.getByRole("radio", { name: "Graph" }));
    await waitFor(() => expect(screen.getByTestId("canvas-stub")).toBeTruthy());
    expect(summary()).toContain("renderer: missing");
  });
});
