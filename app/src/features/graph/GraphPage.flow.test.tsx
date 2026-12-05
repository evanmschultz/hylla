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
  /** How many flow layouts were asked for. */
  layouts: 0,
  /** Whether the flow's reads never end. */
  flowHangs: false,
  /** Whether the flow's reads fail. */
  flowFails: false,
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
        if (desktop.flowHangs) return new Promise(() => {});
        if (desktop.flowFails) throw new Error("the read failed");
        // The answer names the focus it was asked for, as the core does.
        const asked = (args as { query: { request: { focus: string } } }).query
          .request.focus;
        return {
          focus: asked,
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
  const { useGraphDrawn } = await import("./graphLayout");
  return {
    ...real,
    // Mounted in the frame, it fills the boxes the graph fills, as the
    // canvas does.
    GraphCanvas: ({ onReady }: { onReady?: () => void }) => {
      useGraphDrawn(true);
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
      layout: (graph: Parameters<typeof levelLayout>[0], options = {}) => {
        desktop.layouts += 1;
        return Promise.resolve({ result: levelLayout(graph, options), ms: 0 });
      },
      dispose: () => {},
    }),
  };
});

import GraphPage from "./GraphPage";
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
  useGraphStore.setState({ selection: "big@main/root" });
  desktop.views.length = 0;
  desktop.flows.length = 0;
  desktop.saved.length = 0;
  desktop.layout = "flow";
  desktop.readyMounts = 0;
  desktop.layouts = 0;
  desktop.flowHangs = false;
  desktop.flowFails = false;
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
    edges_left_out: 0,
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

  it("mounts nothing of the map while a kept Flow layout is read", async () => {
    render(<GraphPage />);
    // The kept layout is not read yet: the map's spinner is not shown first.
    expect(screen.queryByRole("status", { name: "Loading graph" })).toBeNull();
    expect(screen.queryByTestId("graph-canvas-root")).toBeNull();
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(screen.queryByRole("status", { name: "Loading graph" })).toBeNull();
  });

  it("hands focus to the flow when the info box closes with no drawing shown", async () => {
    desktop.flowHangs = true;
    render(<GraphPage />);
    await waitFor(() => expect(desktop.flows).toHaveLength(1));
    expect(document.querySelector("section.flow-surface")).toBeNull();
    const close = screen.getByRole("button", { name: "Close node detail" });
    close.focus();
    expect(document.activeElement).toBe(close);
    fireEvent.click(close);
    await waitFor(() =>
      expect(screen.queryByTestId("node-detail-panel")).toBeNull(),
    );
    expect(document.activeElement).toBe(screen.getByTestId("graph-flow-root"));
  });

  it("offers the search field, so a node can be picked in Flow", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(screen.getByLabelText("Search query")).toBeTruthy();
  });

  it("offers in the kind filter only what Flow has, never the map's kinds", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(desktop.views).toHaveLength(1));
    await act(async () =>
      desktop.views[0]?.answer({
        ...VIEW,
        nodes: [
          ...VIEW.nodes,
          {
            id: "big@main/src",
            name: "src",
            kind: "file.Source",
            has_children: true,
            enriched: false,
          },
        ],
        node_total: 2,
      }),
    );
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    await waitFor(() =>
      expect(
        [
          ...screen
            .getByTestId("search-kind")
            .querySelectorAll<HTMLOptionElement>("option"),
        ].map((o) => o.value),
      ).toEqual(["__any__", "code.function_item"]),
    );
  });

  it("never says the graph's boxes are updating while Flow is shown", async () => {
    desktop.layout = "graph";
    desktop.readyMounts = 1;
    render(<GraphPage />);
    await waitFor(() => expect(desktop.views).toHaveLength(1));
    await act(async () => desktop.views[0]?.answer(VIEW));
    await waitFor(() => expect(screen.getByTestId("canvas-stub")).toBeTruthy());
    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(screen.queryAllByTestId("graph-box-updating")).toEqual([]);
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

/**
 * Sizes the drawing by the room the info box takes in a frame of `w` by `h`:
 * the side room is 320 px wide, the bottom room 45% high. The observer says
 * the same size, so the view starts at it. Returns the undo.
 */
function sizeDrawingByRoom(w: number, h: number): () => void {
  const drawn = (el: Element) => {
    const room = el
      .closest("[data-detail-room]")
      ?.getAttribute("data-detail-room");
    return {
      width: room === "side" ? w - 320 : w,
      height: room === "bottom" ? Math.round(h * 0.55) : h,
    };
  };
  const isView = (el: Element) => el.classList.contains("flow-view");
  const base = {
    width: Object.getOwnPropertyDescriptor(Element.prototype, "clientWidth"),
    height: Object.getOwnPropertyDescriptor(Element.prototype, "clientHeight"),
  };
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return isView(this) ? drawn(this).width : base.width?.get?.call(this);
    },
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return isView(this) ? drawn(this).height : base.height?.get?.call(this);
    },
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly callback: ResizeObserverCallback) {}
      observe(target: Element) {
        this.callback(
          [
            {
              target,
              contentRect: isView(target)
                ? drawn(target)
                : { width: w, height: h },
            } as unknown as ResizeObserverEntry,
          ],
          this as unknown as ResizeObserver,
        );
      }
      unobserve() {}
      disconnect() {}
    },
  );
  return () => {
    Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
    Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  };
}

/** The flow's world, which carries the camera. */
const world = () => {
  const el = document.querySelector<HTMLElement>(".flow-world");
  if (el === null) throw new Error("no drawing");
  return el;
};

/** The box named `name` on screen, in the drawing's own px. */
function screenRect(name: string) {
  const el = [
    ...document.querySelectorAll<HTMLElement>("[data-flow-node]"),
  ].find((b) => (b.getAttribute("aria-label") ?? "").split(",")[0] === name);
  if (el === undefined) throw new Error(`no box ${name}`);
  const m = /translate\(([-\d.e]+)px, ([-\d.e]+)px\) scale\(([-\d.e]+)\)/.exec(
    world().style.transform,
  );
  if (m === null) throw new Error(world().style.transform);
  const [x, y, k] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const x0 = x + k * Number.parseFloat(el.style.left);
  const y0 = y + k * Number.parseFloat(el.style.top);
  return {
    el,
    x0,
    y0,
    x1: x0 + k * Number.parseFloat(el.style.width),
    y1: y0 + k * Number.parseFloat(el.style.height),
  };
}

/** Pans by Shift and an arrow until `placed` holds for `name`; bounded. */
function panUntil(
  name: string,
  key: "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown",
  placed: (r: ReturnType<typeof screenRect>) => boolean,
) {
  const surface = screen.getByRole("region", { name: "Code flow" });
  for (let i = 0; i < 60 && !placed(screenRect(name)); i += 1)
    fireEvent.keyDown(surface, { key, shiftKey: true });
  expect(placed(screenRect(name)), `${name} never placed`).toBe(true);
}

/**
 * Watches the camera from now on, also across a drawing put in place of the
 * last; the reader stops watching and returns each new value it took, in
 * order.
 */
function watchCamera(): () => string[] {
  const records: MutationRecord[] = [];
  const observer = new MutationObserver((batch) => records.push(...batch));
  observer.observe(document.body, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["style"],
    attributeOldValue: true,
  });
  const cam = (style: string | null) =>
    /transform:\s*([^;]+)/.exec(style ?? "")?.[1]?.trim() ?? "";
  const worldsIn = (node: Node) =>
    node instanceof Element
      ? [
          ...(node.classList.contains("flow-world") ? [node] : []),
          ...node.querySelectorAll(".flow-world"),
        ]
      : [];
  const first = cam(world().getAttribute("style"));
  return () => {
    const values = [first];
    records.push(...observer.takeRecords());
    for (const r of records) {
      if (r.type === "attributes") {
        if ((r.target as Element).classList.contains("flow-world"))
          values.push(cam(r.oldValue));
      } else {
        // A world taken away keeps the last camera it showed.
        for (const node of r.removedNodes)
          for (const w of worldsIn(node))
            values.push(cam(w.getAttribute("style")));
      }
    }
    values.push(cam(world().getAttribute("style")));
    observer.disconnect();
    return values.filter((v, i) => i > 0 && v !== values[i - 1]);
  };
}

describe("the info box's room and the selected box", () => {
  const cases = [
    {
      name: "the side room in the wide band",
      frame: { w: 1200, h: 800 },
      sheet: false,
      room: "side",
      // Under the room: past the drawing's 880 px, still within 1200.
      under: (r: ReturnType<typeof screenRect>) =>
        r.x0 >= 0 && r.x1 > 880 && r.x1 <= 1200,
      clear: (r: ReturnType<typeof screenRect>) => r.x0 >= 0 && r.x1 <= 880,
      toward: "ArrowLeft",
      away: "ArrowRight",
      view: { w: 880, h: 800 },
    },
    {
      name: "the bottom room in the narrow band",
      frame: { w: 600, h: 700 },
      sheet: true,
      room: "bottom",
      // Under the room: past the drawing's 385 px, still within 700.
      under: (r: ReturnType<typeof screenRect>) =>
        r.y0 >= 0 && r.y1 > 385 && r.y1 <= 700,
      clear: (r: ReturnType<typeof screenRect>) => r.y0 >= 0 && r.y1 <= 385,
      toward: "ArrowUp",
      away: "ArrowDown",
      view: { w: 600, h: 385 },
    },
  ] as const;

  for (const c of cases) {
    it(`brings a box clicked under ${c.name} into view by one jump, and moves nothing for a box in view or a closed room`, async () => {
      const undo = sizeDrawingByRoom(c.frame.w, c.frame.h);
      const rect = c.sheet
        ? vi
            .spyOn(HTMLElement.prototype, "getBoundingClientRect")
            .mockReturnValue({
              x: 0,
              y: 0,
              top: 0,
              left: 0,
              right: c.frame.w,
              bottom: c.frame.h,
              width: c.frame.w,
              height: c.frame.h,
              toJSON: () => ({}),
            } as DOMRect)
        : null;
      try {
        render(<GraphPage />);
        await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
        const frame = screen.getByTestId("graph-flow-frame");
        expect(frame.getAttribute("data-detail-room")).toBe(c.room);
        const layouts = desktop.layouts;
        const reads = desktop.flows.length;

        // Closing the room moves nothing.
        let moves = watchCamera();
        act(() => useGraphStore.getState().select(null));
        expect(frame.getAttribute("data-detail-room")).toBe("none");
        expect(moves()).toEqual([]);

        // A box under where the room opens, clicked: one jump shows it whole.
        panUntil("leaf", c.toward, c.under);
        moves = watchCamera();
        fireEvent.click(screenRect("leaf").el, { detail: 1 });
        expect(frame.getAttribute("data-detail-room")).toBe(c.room);
        expect(useGraphStore.getState().selection).toBe("big@main/leaf");
        expect(moves()).toHaveLength(1);
        const shown = screenRect("leaf");
        expect(shown.x0).toBeGreaterThanOrEqual(0);
        expect(shown.y0).toBeGreaterThanOrEqual(0);
        expect(shown.x1).toBeLessThanOrEqual(c.view.w);
        expect(shown.y1).toBeLessThanOrEqual(c.view.h);
        expect(world().style.transition).toBe("");

        // A box already in view when the room opens: the camera stays.
        act(() => useGraphStore.getState().select(null));
        panUntil("leaf", c.away, c.clear);
        moves = watchCamera();
        fireEvent.click(screenRect("leaf").el, { detail: 1 });
        expect(frame.getAttribute("data-detail-room")).toBe(c.room);
        expect(useGraphStore.getState().selection).toBe("big@main/leaf");
        expect(moves()).toEqual([]);

        // No layout and no read for any of it.
        await act(async () => {});
        expect(desktop.layouts).toBe(layouts);
        expect(desktop.flows).toHaveLength(reads);
        expect(boxes()).toEqual(["leaf", "root"]);
      } finally {
        rect?.mockRestore();
        undo();
        vi.stubGlobal("ResizeObserver", FixedObserver);
      }
    });
  }

  it("moves the camera once for a box picked from search under the opening room: its own drawing's home", async () => {
    const undo = sizeDrawingByRoom(1200, 800);
    try {
      render(<GraphPage />);
      await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
      const frame = screen.getByTestId("graph-flow-frame");
      act(() => useGraphStore.getState().select(null));
      expect(frame.getAttribute("data-detail-room")).toBe("none");
      panUntil(
        "leaf",
        "ArrowLeft",
        (r) => r.x0 >= 0 && r.x1 > 880 && r.x1 <= 1200,
      );
      const layouts = desktop.layouts;
      const reads = desktop.flows.length;
      const moves = watchCamera();
      // A pick from outside the pane, as search makes: a new focus.
      act(() => useGraphStore.getState().select("big@main/leaf"));
      expect(frame.getAttribute("data-detail-room")).toBe("side");
      await waitFor(() => expect(desktop.layouts).toBe(layouts + 1));
      await act(async () => {});
      expect(desktop.flows).toHaveLength(reads + 1);
      // No jump on the drawing the new focus replaces: only its home.
      expect(moves()).toHaveLength(1);
      const shown = screenRect("leaf");
      expect(shown.x0).toBeGreaterThanOrEqual(0);
      expect(shown.x1).toBeLessThanOrEqual(880);
    } finally {
      undo();
      vi.stubGlobal("ResizeObserver", FixedObserver);
    }
  });

  it("brings a box picked from search under the room into view by one jump on the drawing kept when the new focus's read fails", async () => {
    const undo = sizeDrawingByRoom(1200, 800);
    try {
      render(<GraphPage />);
      await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
      const frame = screen.getByTestId("graph-flow-frame");
      act(() => useGraphStore.getState().select(null));
      expect(frame.getAttribute("data-detail-room")).toBe("none");
      panUntil(
        "leaf",
        "ArrowLeft",
        (r) => r.x0 >= 0 && r.x1 > 880 && r.x1 <= 1200,
      );
      const layouts = desktop.layouts;
      const reads = desktop.flows.length;
      desktop.flowFails = true;
      const moves = watchCamera();
      act(() => useGraphStore.getState().select("big@main/leaf"));
      expect(frame.getAttribute("data-detail-room")).toBe("side");
      await waitFor(() =>
        expect(screen.getByTestId("flow-read-error")).toBeTruthy(),
      );
      await act(async () => {});
      expect(desktop.flows).toHaveLength(reads + 1);
      // The last drawing stays: no layout, and one jump shows the box whole.
      expect(desktop.layouts).toBe(layouts);
      expect(boxes()).toEqual(["leaf", "root"]);
      expect(moves()).toHaveLength(1);
      const shown = screenRect("leaf");
      expect(shown.x0).toBeGreaterThanOrEqual(0);
      expect(shown.x1).toBeLessThanOrEqual(880);
    } finally {
      undo();
      vi.stubGlobal("ResizeObserver", FixedObserver);
    }
  });
});

describe("Go in, the info box's way into a box", () => {
  const goInButton = () => screen.queryByRole("button", { name: "Go in" });
  /** The box named `name`. */
  const flowBox = (name: string) => {
    const el = [
      ...document.querySelectorAll<HTMLElement>("[data-flow-node]"),
    ].find((b) => (b.getAttribute("aria-label") ?? "").split(",")[0] === name);
    if (el === undefined) throw new Error(`no box ${name}`);
    return el;
  };

  it("is offered for a box the flow can go in to, never for the box it is in", async () => {
    render(<GraphPage />);
    await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
    expect(useGraphStore.getState().selection).toBe("big@main/root");
    expect(goInButton()).toBeNull();
    fireEvent.click(flowBox("leaf"), { detail: 1 });
    expect(useGraphStore.getState().selection).toBe("big@main/leaf");
    expect(goInButton()).not.toBeNull();
  });

  it("goes in to the selected box as a double click on it does", async () => {
    const ways = [
      {
        name: "a double click",
        goIn: () => {
          fireEvent.click(flowBox("leaf"), { detail: 2 });
          fireEvent.doubleClick(flowBox("leaf"));
        },
      },
      {
        name: "Go in",
        goIn: () => fireEvent.click(goInButton() as HTMLElement),
      },
    ];
    const after: unknown[] = [];
    for (const way of ways) {
      useGraphStore.setState(useGraphStore.getInitialState(), true);
      useGraphStore.setState({ selection: "big@main/root" });
      desktop.flows.length = 0;
      render(<GraphPage />);
      await waitFor(() => expect(boxes()).toEqual(["leaf", "root"]));
      // The first tap or click selects the box.
      fireEvent.click(flowBox("leaf"), { detail: 1 });
      way.goIn();
      await waitFor(() => expect(desktop.flows).toHaveLength(2), {
        timeout: 2000,
      });
      await act(async () => {});
      const state = useGraphStore.getState();
      after.push({
        asked: desktop.flows.map(
          (f) =>
            (f as { query: { request: { focus: string } } }).query.request
              .focus,
        ),
        selection: state.selection,
        // In the box it went in to, nothing is offered to go in to.
        offered: goInButton() !== null,
      });
      // jsdom moves no focus on a pointer's press, so only Go in is checked:
      // it hands the keys to the flow, where a double click leaves them.
      if (way.name === "Go in")
        expect(
          screen
            .getByTestId("graph-flow-root")
            .contains(document.activeElement),
        ).toBe(true);
      cleanup();
      for (const view of desktop.views) view.answer({ nodes: [], edges: [] });
      await act(async () => {});
    }
    expect(after[0], ways[0].name).toEqual({
      asked: ["big@main/root", "big@main/leaf"],
      selection: "big@main/leaf",
      offered: false,
    });
    expect(after[1], ways[1].name).toEqual(after[0]);
  });
});
