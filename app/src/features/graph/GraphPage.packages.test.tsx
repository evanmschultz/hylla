// @vitest-environment jsdom

/**
 * The graph page and its packages switch: the first read of the map asks
 * with the kept choice, once it is known, so one heavy read goes out on load;
 * and the switch is in the bar only where the map is drawn.
 */

import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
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

// The desktop at Tauri's IPC, answering before any module loads. The kept
// packages choice waits until the test answers it.
const desktop = vi.hoisted(() => ({
  layout: "graph" as unknown,
  packages: undefined as unknown,
  /** The kept packages choice's read, until the test answers it. */
  packagesRead: null as ((value: unknown) => void) | null,
  views: [] as { include_packages?: boolean }[],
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
        return { node_count: 1, edge_count: 0, max_snapshot: 1 };
      if (cmd === "hylla_graph_view") {
        desktop.views.push(
          (args as { query: { include_packages?: boolean } }).query,
        );
        return {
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
            edges_left_out: 0,
          },
          concept_groups: [],
        };
      }
      if (cmd === "hylla_node_detail") return new Promise(() => {});
      if (cmd === "hylla_flow_view") return new Promise(() => {});
      if (cmd === "hylla_search")
        return { items: [], next_cursor: null, truncated: false };
      if (cmd === "hylla_app_store_get") {
        const { key } = args as { key: string };
        if (key === "graph.layout") return desktop.layout;
        if (key === "graph.packages")
          return new Promise((resolve) => {
            desktop.packagesRead = resolve;
          });
        return null;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
});

vi.mock("./GraphCanvas", async (importOriginal) => {
  const real = await importOriginal<typeof import("./GraphCanvas")>();
  return {
    ...real,
    GraphCanvas: () => <div data-testid="canvas-stub" />,
  };
});

import GraphPage from "./GraphPage";
import { GRAPH_PACKAGES_LABEL } from "./PackagesSwitch";
import { useGraphStore } from "./store";

/** A view of 1200 by 800 px. */
class FixedObserver {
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
}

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
  vi.stubGlobal("ResizeObserver", FixedObserver);
  HTMLCanvasElement.prototype.getContext = (() => null) as never;
});
afterAll(() => {
  vi.unstubAllGlobals();
  HTMLCanvasElement.prototype.getContext = realGetContext;
});

beforeEach(() => {
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  desktop.layout = "graph";
  desktop.packagesRead = null;
  desktop.views.length = 0;
});
afterEach(async () => {
  cleanup();
  desktop.packagesRead?.(null);
  await act(async () => {});
});

/** Lets every answered call of the desktop land. */
async function settle(): Promise<void> {
  for (let i = 0; i < 20; i += 1) await act(async () => {});
}

describe("the graph page's packages switch", () => {
  it("reads the map once on load, with the kept choice", async () => {
    for (const kept of ["shown", "hidden"] as const) {
      useGraphStore.setState(useGraphStore.getInitialState(), true);
      desktop.views.length = 0;
      desktop.packagesRead = null;
      const { unmount } = render(<GraphPage />);
      await waitFor(() => expect(desktop.packagesRead, kept).not.toBeNull());
      // Every other call answers at once: a read that does not wait for the
      // kept choice goes out now, without it.
      await settle();
      expect(desktop.views, kept).toEqual([]);
      await act(async () => desktop.packagesRead?.(kept));
      await waitFor(() =>
        expect(useGraphStore.getState().status, kept).toBe("ready"),
      );
      await settle();
      expect(
        desktop.views.map((query) => query.include_packages),
        kept,
      ).toEqual([kept === "shown" ? true : undefined]);
      expect(
        desktop.views.map((query) => "include_packages" in query),
        kept,
      ).toEqual([kept === "shown"]);
      unmount();
    }
  });

  it("is in the bar on the map and not in the flow", async () => {
    for (const [layout, shown] of [
      ["graph", true],
      ["flow", false],
    ] as const) {
      desktop.layout = layout;
      const { unmount } = render(<GraphPage />);
      await waitFor(() => expect(desktop.packagesRead, layout).not.toBeNull());
      await act(async () => desktop.packagesRead?.("hidden"));
      await waitFor(() =>
        expect(useGraphStore.getState().flowShown, layout).toBe(!shown),
      );
      await settle();
      expect(
        screen.queryByRole("switch", {
          name: GRAPH_PACKAGES_LABEL.hidden,
        }) !== null,
        layout,
      ).toBe(shown);
      unmount();
    }
  });
});
