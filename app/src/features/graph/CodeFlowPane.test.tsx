// @vitest-environment jsdom

import type {
  CodeFlow,
  CodeFlowNode,
  CodeFlowQuery,
  HyllaClient,
  Scope,
} from "@/lib/hylla";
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
import {
  type LevelLayoutOptions,
  levelLayout,
  type PackedLevelGraph,
} from "../flow/layout/levelLayout";
import { CodeFlowPane, NO_SCOPE, PICK_A_NODE } from "./CodeFlowPane";
import { useGraphStore } from "./store";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/** Each layout asked of the worker; the test lays it out on the page. */
const { laidOut } = vi.hoisted(() => ({ laidOut: [] as unknown[] }));
vi.mock("../flow/layout/levelLayoutClient", () => ({
  createLevelLayoutClient: () => ({
    layout: (graph: PackedLevelGraph, options: LevelLayoutOptions = {}) => {
      laidOut.push(graph);
      return Promise.resolve({ result: levelLayout(graph, options), ms: 0 });
    },
    dispose: () => {},
  }),
}));

const realGetContext = HTMLCanvasElement.prototype.getContext;
beforeAll(() => {
  vi.stubGlobal("requestAnimationFrame", () => 0);
  vi.stubGlobal("cancelAnimationFrame", () => {});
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

const SCOPE: Scope = { Artifact: { artifact_id: "app", branch: "main" } };
const HEAD = { node_count: 3, edge_count: 2, max_snapshot: 1 };

beforeEach(() => {
  useGraphStore.setState(
    { ...useGraphStore.getInitialState(), scope: SCOPE, head: HEAD },
    true,
  );
});
afterEach(() => {
  cleanup();
  laidOut.length = 0;
});

const COMPLETE = {
  depth_limited_up: false,
  depth_limited_down: false,
  nodes_cut: 0,
  edges_cut: 0,
  capped_hubs: [],
};

const node = (id: string, column: number): CodeFlowNode => ({
  id,
  kind: "code.function_item",
  name: `fn_${id}`,
  column,
  via: column === 0 ? null : "x",
  more_up: false,
  more_down: false,
});

/** The answer around `focus`: its callers one column up, its callees one down. */
function around(
  focus: string,
  callers: string[],
  callees: string[],
  truncation = COMPLETE,
): CodeFlow {
  return {
    focus,
    nodes: [
      node(focus, 0),
      ...callers.map((id) => node(id, -1)),
      ...callees.map((id) => node(id, 1)),
    ],
    edges: [
      ...callers.map((id) => ({
        from: id,
        to: focus,
        family: "depends_on" as const,
        verb: "calls",
      })),
      ...callees.map((id) => ({
        from: focus,
        to: id,
        family: "depends_on" as const,
        verb: "calls",
      })),
    ],
    truncation,
    missing_focus: false,
  };
}

/** A client whose flow reads the test answers by hand. */
function fakeClient() {
  const asked: CodeFlowQuery[] = [];
  const pending: ((flow: CodeFlow) => void)[] = [];
  const client = {
    flowView: (query: CodeFlowQuery) => {
      asked.push(query);
      return new Promise<CodeFlow>((ok) => pending.push(ok));
    },
    nodeDetail: () => new Promise(() => {}),
  } as unknown as HyllaClient;
  const answer = async (flow: CodeFlow) => {
    await act(async () => pending.shift()?.(flow));
  };
  return { client, asked, answer };
}

function show(client: HyllaClient) {
  return render(
    <div style={{ width: 1200, height: 800 }}>
      <CodeFlowPane client={client} store={null} />
    </div>,
  );
}

/** The box of the node named `fn_<id>`, found by its name. */
const box = (id: string) =>
  screen
    .getAllByRole("button")
    .find((el) =>
      (el.getAttribute("aria-label") ?? "").startsWith(`fn_${id}`),
    ) as HTMLElement;
const boxNames = () =>
  [...document.querySelectorAll("[data-flow-node]")]
    .map((el) => (el.getAttribute("aria-label") ?? "").split(",")[0])
    .sort();

const request = (focus: string) => ({
  scope: SCOPE,
  request: { focus, mode: "calls", hops_up: 1, hops_down: 1 },
});

/** The pane drawn around f, which u calls and which calls d. */
async function drawnAroundF() {
  useGraphStore.setState({ selection: "f" });
  const fake = fakeClient();
  show(fake.client);
  await fake.answer(around("f", ["u"], ["d"]));
  await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]));
  return fake;
}

describe("CodeFlowPane", () => {
  it("asks for a pick and reads nothing while no node is picked", async () => {
    const { client, asked } = fakeClient();
    show(client);
    await act(async () => {});
    expect(screen.getByRole("status").textContent).toBe(PICK_A_NODE);
    expect(asked).toEqual([]);
  });

  it("reads nothing while the graph's scope is not known", async () => {
    useGraphStore.setState({ scope: null, selection: "f" });
    const { client, asked } = fakeClient();
    show(client);
    await act(async () => {});
    expect(screen.getByRole("status").textContent).toBe(NO_SCOPE);
    expect(asked).toEqual([]);
  });

  it("reads once, centred on the selection, one hop each way, in calls mode", async () => {
    const { asked } = await drawnAroundF();
    expect(asked).toEqual([request("f")]);
  });

  it("takes a node picked later, from the bar's search, as its focus", async () => {
    const { client, asked, answer } = fakeClient();
    show(client);
    await act(async () => useGraphStore.getState().select("f"));
    expect(asked).toEqual([request("f")]);
    await answer(around("f", [], ["d"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f"]));
  });

  it("selects a clicked box in the store and reads nothing", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("d"), { detail: 1 });
    expect(useGraphStore.getState().selection).toBe("d");
    expect(box("d").hasAttribute("data-selected")).toBe(true);
    await act(async () => {});
    expect(asked).toHaveLength(1);
  });

  it("goes in on Enter with one new read, and keeps the last drawing until its answer", async () => {
    const { asked, answer } = await drawnAroundF();
    fireEvent.click(box("d"), { detail: 1 });
    fireEvent.keyDown(box("d"), { key: "Enter" });
    await act(async () => {});
    expect(asked).toEqual([request("f"), request("d")]);
    expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]);
    expect(useGraphStore.getState().selection).toBe("d");
    await answer(around("d", ["f"], ["e"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_e", "fn_f"]));
    expect(asked).toHaveLength(2);
  });

  it("goes in on a double click with one new read", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("u"), { detail: 1 });
    fireEvent.click(box("u"), { detail: 2 });
    fireEvent.doubleClick(box("u"), { detail: 2 });
    await act(async () => {});
    expect(asked).toEqual([request("f"), request("u")]);
    expect(useGraphStore.getState().selection).toBe("u");
  });

  it("re-centres on a node picked outside the pane", async () => {
    const { asked } = await drawnAroundF();
    await act(async () => useGraphStore.getState().select("far"));
    expect(asked).toEqual([request("f"), request("far")]);
  });

  it("re-centres on a node it clicked before, once picked again outside the pane", async () => {
    const { asked, answer } = await drawnAroundF();
    fireEvent.click(box("u"), { detail: 1 });
    await act(async () => useGraphStore.getState().select("far"));
    await answer(around("far", [], []));
    await act(async () => useGraphStore.getState().select("u"));
    expect(asked).toEqual([request("f"), request("far"), request("u")]);
  });

  it("drops its focus when the scope changes, and reads nothing for the old node", async () => {
    const { asked } = await drawnAroundF();
    await act(async () =>
      useGraphStore
        .getState()
        .pick({ Artifact: { artifact_id: "lib", branch: "main" } }),
    );
    expect(screen.getByRole("status").textContent).toBe(PICK_A_NODE);
    expect(asked).toEqual([request("f")]);
  });

  it("reads again when the graph head moves, and not for the same head again", async () => {
    const { asked, answer } = await drawnAroundF();
    await act(async () => useGraphStore.getState().setHead({ ...HEAD }));
    expect(asked).toHaveLength(1);
    await act(async () =>
      useGraphStore.getState().setHead({ ...HEAD, max_snapshot: 2 }),
    );
    expect(asked).toEqual([request("f"), request("f")]);
    await answer(around("f", ["u"], ["d"]));
    expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]);
  });

  it("moves, reads and lays out nothing on hover", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("u"), { detail: 1 });
    const places = () =>
      [...document.querySelectorAll<HTMLElement>("[data-flow-node]")].map(
        (el) => el.getAttribute("style"),
      );
    const before = { places: places(), laid: laidOut.length };
    vi.useFakeTimers();
    try {
      for (const id of ["d", "f"]) {
        fireEvent.pointerOver(box(id));
        fireEvent.pointerEnter(box(id));
        fireEvent.mouseOver(box(id));
        fireEvent.mouseEnter(box(id));
        act(() => vi.advanceTimersByTime(150));
      }
    } finally {
      vi.useRealTimers();
    }
    await act(async () => {});
    expect(useGraphStore.getState().selection).toBe("u");
    expect(asked).toHaveLength(1);
    expect(laidOut).toHaveLength(before.laid);
    expect(places()).toEqual(before.places);
  });

  it("says what the core cut, in callers and callees", async () => {
    useGraphStore.setState({ selection: "f" });
    const { client, answer } = fakeClient();
    show(client);
    await answer(
      around("f", ["u"], ["d"], {
        ...COMPLETE,
        depth_limited_up: true,
        depth_limited_down: true,
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "3 nodes · 2 edges More callers lie past the hops shown. More callees lie past the hops shown.",
      ),
    );
  });
});
