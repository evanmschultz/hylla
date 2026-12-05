// @vitest-environment jsdom

import type { AppStore } from "@/lib/appStore";
import type {
  CodeFlow,
  CodeFlowMode,
  CodeFlowNode,
  CodeFlowQuery,
  HyllaClient,
  NodeDetail,
  NodeSource,
  Scope,
} from "@/lib/hylla";
import { setSourceOpener } from "@/modules/editor/lib/sourceOpener";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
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
import { CodeFlowPane, NO_CALLS, NO_SCOPE, PICK_A_NODE } from "./CodeFlowPane";
import { useGraphStore } from "./store";
import { NO_SOURCE_WORDS } from "./useOpenNodeSource";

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

/** The width the drawing's view is measured at; a narrow one shows the strip. */
let viewWidth = 1200;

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
              contentRect: { width: viewWidth, height: 800 },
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

function show(client: HyllaClient, store: AppStore | null = null) {
  return render(
    <div style={{ width: 1200, height: 800 }}>
      <CodeFlowPane client={client} store={store} />
    </div>,
  );
}

/** A store that keeps what is set in it, as the app's settings store does. */
function keepingStore(): AppStore {
  const held = new Map<string, unknown>();
  return {
    get: async <T,>(key: string) => held.get(key) as T | undefined,
    set: async (key, value) => {
      held.set(key, value);
    },
    delete: async (key) => held.delete(key),
    entries: async <T,>() => [...held] as [string, T][],
    save: async () => {},
  };
}

/** The mode choice's item that says `name`. */
const modeItem = (name: string) =>
  within(screen.getByRole("radiogroup", { name: "Edges" })).getByRole("radio", {
    name,
  });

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

const request = (focus: string, mode: CodeFlowMode = "calls") => ({
  scope: SCOPE,
  request: { focus, mode, hops_up: 1, hops_down: 1 },
});

describe("the kinds the pane draws", () => {
  it("tells the drawn flow's kinds, sorted and once each, and none while nothing is drawn", async () => {
    const told: (readonly string[])[] = [];
    useGraphStore.setState({ selection: "f" });
    const fake = fakeClient();
    render(
      <div style={{ width: 1200, height: 800 }}>
        <CodeFlowPane
          client={fake.client}
          onKindsChange={(k) => told.push(k)}
        />
      </div>,
    );
    expect(told[told.length - 1]).toEqual([]);
    const flow = around("f", ["u"], ["d", "e"]);
    await fake.answer({
      ...flow,
      nodes: flow.nodes.map((n) =>
        n.id === "u"
          ? { ...n, kind: "code.impl_item" }
          : n.id === "d"
            ? { ...n, kind: "code.call_expression" }
            : n,
      ),
    });
    await waitFor(() =>
      expect(told[told.length - 1]).toEqual([
        "code.call_expression",
        "code.function_item",
        "code.impl_item",
      ]),
    );
    // A new scope has no drawing until its own read answers.
    act(() =>
      useGraphStore.setState({
        scope: { Artifact: { artifact_id: "other", branch: "main" } },
      }),
    );
    await waitFor(() => expect(told[told.length - 1]).toEqual([]));
  });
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

  it("re-centres on a box it clicked, once picked from outside the pane, with one read", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("d"), { detail: 1 });
    await act(async () => {});
    expect(asked).toHaveLength(1);
    await act(async () => useGraphStore.getState().select("d"));
    expect(asked).toEqual([request("f"), request("d")]);
  });

  it("reads nothing when the focus is picked again from outside the pane", async () => {
    const { asked } = await drawnAroundF();
    await act(async () => useGraphStore.getState().select("f"));
    fireEvent.click(box("d"), { detail: 1 });
    await act(async () => useGraphStore.getState().select("f"));
    expect(useGraphStore.getState().selection).toBe("f");
    expect(asked).toEqual([request("f")]);
  });

  it("reads nothing for a click on a box already selected in the pane", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("d"), { detail: 1 });
    fireEvent.click(box("u"), { detail: 1 });
    fireEvent.click(box("d"), { detail: 1 });
    await act(async () => {});
    expect(useGraphStore.getState().selection).toBe("d");
    expect(asked).toEqual([request("f")]);
  });

  it("keeps the focus it was mounted on over an older outside pick", async () => {
    useGraphStore.getState().select("old");
    useGraphStore.setState({ selection: "f" });
    const { client, asked } = fakeClient();
    show(client);
    await act(async () => {});
    expect(asked).toEqual([request("f")]);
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

  it("reads once when the graph head first arrives after the scope", async () => {
    useGraphStore.setState({ selection: "f", head: null });
    const { client, asked, answer } = fakeClient();
    show(client);
    await act(async () => {});
    expect(asked).toEqual([request("f")]);
    // The first head names the graph the read already asked about.
    await act(async () => useGraphStore.getState().setHead({ ...HEAD }));
    expect(asked).toEqual([request("f")]);
    await answer(around("f", ["u"], ["d"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]));
    await act(async () => {});
    expect(asked).toEqual([request("f")]);
    // A head that moves after it still reads again.
    await act(async () =>
      useGraphStore.getState().setHead({ ...HEAD, max_snapshot: 2 }),
    );
    expect(asked).toEqual([request("f"), request("f")]);
  });

  it("moves, reads and lays out nothing on hover, and shows the hover box after the rest", async () => {
    const { asked } = await drawnAroundF();
    fireEvent.click(box("u"), { detail: 1 });
    const places = () =>
      [...document.querySelectorAll<HTMLElement>("[data-flow-node]")].map(
        (el) => el.getAttribute("style"),
      );
    const before = { places: places(), laid: laidOut.length };
    const tip = () => document.querySelector('[role="tooltip"]');
    vi.useFakeTimers();
    try {
      for (const id of ["d", "f"]) {
        fireEvent.pointerOver(box(id), { pointerType: "mouse" });
        fireEvent.pointerEnter(box(id), { pointerType: "mouse" });
        fireEvent.mouseOver(box(id));
        fireEvent.mouseEnter(box(id));
        act(() => vi.advanceTimersByTime(150));
      }
      // The rest shows the hover box of the box under the pointer.
      expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
        "fn_f",
      );
      fireEvent.pointerLeave(
        document.querySelector(".flow-surface") as HTMLElement,
      );
      expect(tip()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
    await act(async () => {});
    expect(useGraphStore.getState().selection).toBe("u");
    expect(asked).toHaveLength(1);
    expect(laidOut).toHaveLength(before.laid);
    expect(places()).toEqual(before.places);
  });

  it("offers the three modes, Calls chosen, and keeps a mode across a remount", async () => {
    useGraphStore.setState({ selection: "f" });
    const store = keepingStore();
    const first = fakeClient();
    const { unmount } = show(first.client, store);
    await first.answer(around("f", ["u"], ["d"]));
    const items = within(
      screen.getByRole("radiogroup", { name: "Edges" }),
    ).getAllByRole("radio");
    expect(items.map((item) => item.textContent)).toEqual([
      "Calls",
      "Depends on",
      "Contains",
    ]);
    expect(modeItem("Calls").getAttribute("aria-checked")).toBe("true");
    fireEvent.click(modeItem("Contains"));
    await waitFor(async () =>
      expect(await store.get("graph.flow.mode")).toBe("contains"),
    );
    unmount();

    const again = fakeClient();
    show(again.client, store);
    // One read, in the kept mode: none runs in Calls while it is read.
    await waitFor(() =>
      expect(again.asked).toEqual([request("f", "contains")]),
    );
    await again.answer(around("f", [], []));
    await waitFor(() =>
      expect(modeItem("Contains").getAttribute("aria-checked")).toBe("true"),
    );
  });

  it("reads once with the new mode and the same focus, and keeps the last drawing until its answer", async () => {
    const { asked, answer } = await drawnAroundF();
    fireEvent.click(modeItem("Depends on"));
    await act(async () => {});
    expect(asked).toEqual([request("f"), request("f", "deps")]);
    expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]);
    expect(modeItem("Depends on").getAttribute("aria-checked")).toBe("true");
    await answer(around("f", ["v"], ["d"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_v"]));
    expect(asked).toHaveLength(2);
  });

  it("says each mode's cut in that mode's words", async () => {
    const cut = {
      ...COMPLETE,
      depth_limited_up: true,
      depth_limited_down: true,
    };
    const { answer } = await drawnAroundF();
    const cases: { mode: string; words: string }[] = [
      {
        mode: "Depends on",
        words:
          "More nodes that depend on this lie past the hops shown. More nodes this depends on lie past the hops shown.",
      },
      {
        mode: "Contains",
        words:
          "More containers lie past the hops shown. More contained nodes lie past the hops shown.",
      },
      {
        mode: "Calls",
        words:
          "More callers lie past the hops shown. More callees lie past the hops shown.",
      },
    ];
    for (const c of cases) {
      fireEvent.click(modeItem(c.mode));
      await act(async () => {});
      await answer(around("f", ["u"], ["d"], cut));
      await waitFor(() =>
        expect(screen.getByTestId("flow-status").textContent, c.mode).toBe(
          `3 nodes · 2 edges ${c.words}`,
        ),
      );
    }
  });

  it("says no calls are stored only in Calls, for a focus with no calls edge", async () => {
    useGraphStore.setState({ selection: "f" });
    const { client, answer } = fakeClient();
    show(client);
    await answer(around("f", [], []));
    await waitFor(() =>
      expect(screen.getByTestId("flow-note").textContent).toBe(NO_CALLS),
    );
    fireEvent.click(modeItem("Depends on"));
    await act(async () => {});
    await answer(around("f", [], []));
    await waitFor(() => expect(screen.queryByTestId("flow-note")).toBeNull());
    fireEvent.click(modeItem("Calls"));
    await act(async () => {});
    await answer(around("f", ["u"], []));
    await waitFor(() => expect(boxNames()).toEqual(["fn_f", "fn_u"]));
    expect(screen.queryByTestId("flow-note")).toBeNull();
  });

  it("selects the focus in the store when a new mode's answer lacks the selected box", async () => {
    const { answer } = await drawnAroundF();
    fireEvent.click(box("d"), { detail: 1 });
    expect(useGraphStore.getState().selection).toBe("d");
    fireEvent.click(modeItem("Contains"));
    await act(async () => {});
    expect(useGraphStore.getState().selection).toBe("d");
    await answer(around("f", ["u"], []));
    await waitFor(() => expect(boxNames()).toEqual(["fn_f", "fn_u"]));
    expect(useGraphStore.getState().selection).toBe("f");
    expect(box("f").hasAttribute("data-selected")).toBe(true);
  });

  it("keeps a node picked outside the pane over its own pin, when the new graph lacks the old selection", async () => {
    useGraphStore.setState({ selection: "f" });
    const { client, answer } = fakeClient();
    show(client);
    await answer(around("f", ["u", "v"], ["d"]));
    await waitFor(() =>
      expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u", "fn_v"]),
    );
    fireEvent.click(box("u"), { detail: 1 });
    fireEvent.click(box("u"), { detail: 1 });
    // v is off u's lit chain, so the click selects it and keeps the pin on u.
    fireEvent.click(box("v"), { detail: 1 });
    expect(useGraphStore.getState().selection).toBe("v");
    await act(async () => useGraphStore.getState().select("w"));
    await answer(around("w", [], ["u"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_u", "fn_w"]));
    expect(useGraphStore.getState().selection).toBe("w");
    expect(box("w").hasAttribute("data-selected")).toBe(true);
  });

  it("says no calls are in the graph only when the core cut nothing", async () => {
    useGraphStore.setState({ selection: "f" });
    const { client, answer } = fakeClient();
    show(client);
    await answer(around("f", [], [], { ...COMPLETE, edges_cut: 2 }));
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "1 node · 0 edges This node has no edges. At least 2 more edges to those nodes are not drawn.",
      ),
    );
    expect(screen.queryByTestId("flow-note")).toBeNull();
  });

  it("reads a mode once when it is chosen away and back while its read runs", async () => {
    const { asked, answer } = await drawnAroundF();
    fireEvent.click(modeItem("Depends on"));
    await act(async () => {});
    fireEvent.click(modeItem("Calls"));
    await act(async () => {});
    fireEvent.click(modeItem("Depends on"));
    await act(async () => {});
    await answer(around("f", ["v"], ["d"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_v"]));
    expect(asked).toEqual([request("f"), request("f", "deps")]);
  });

  it("names no mode's edges while the kept mode is read", async () => {
    useGraphStore.setState({ selection: "f" });
    let give: (value: unknown) => void = () => {};
    const store: AppStore = {
      ...keepingStore(),
      get: <T,>() =>
        new Promise<T | undefined>((ok) => {
          give = ok as (value: unknown) => void;
        }),
    };
    const { client, asked } = fakeClient();
    show(client, store);
    await act(async () => {});
    expect(screen.getByTestId("flow-status").textContent).toBe(
      "Reading the node's flow…",
    );
    expect(asked).toEqual([]);
    await act(async () => give("contains"));
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "Reading what contains the node and what it contains…",
      ),
    );
  });

  it("sizes the direction choice as the mode choice, for a finger", async () => {
    const { asked } = await (async () => {
      useGraphStore.setState({ selection: "f" });
      const fake = fakeClient();
      render(
        <div style={{ width: 1200, height: 800 }}>
          <CodeFlowPane client={fake.client} store={null} touch />
        </div>,
      );
      await fake.answer(around("f", [], []));
      return fake;
    })();
    expect(asked).toHaveLength(1);
    const size = (name: string) =>
      screen.getByRole("radiogroup", { name }).getAttribute("data-size");
    expect(size("Edges")).toBe("touch");
    expect(size("Direction")).toBe("touch");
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

describe("the strip's Open source button", () => {
  const LOCATOR = {
    file_path: "src/f.rs",
    start_byte: 0,
    end_byte: 10,
    start_line: 2,
    start_col: 0,
    end_line: 5,
    end_col: 1,
    region_hash: "ea797be75ac87c05",
    file_raw_hash: "ea797be75ac87c05",
    file_norm_hash: "eff696b098387009",
  };
  const FOUND: NodeSource = {
    kind: "found",
    absolute_path: "/work/f.rs",
    start_line: 2,
    end_line: 5,
  };

  /** The detail of node `id`: part of a file or of none. */
  const detailOf = (id: string, file: boolean) =>
    ({
      node: {
        core: {
          id,
          scope: SCOPE,
          kind: "code.function_item",
          name: `fn_${id}`,
          locator: file ? LOCATOR : null,
          content: null,
        },
        version: { snapshot_start: 1, snapshot_end: null },
        enrichment: null,
      },
      incoming: [],
      outgoing: [],
    }) as unknown as NodeDetail;

  /** A flow client whose nodes in `files` are part of a file, and whose
   * source read answers `answer`. */
  function sourcedClient(
    files: Record<string, boolean>,
    answer: NodeSource | Error,
  ) {
    const fake = fakeClient();
    const nodeSource = vi.fn((_scope: Scope, _id: string) =>
      answer instanceof Error
        ? Promise.reject(answer)
        : Promise.resolve(answer),
    );
    const client = {
      ...(fake.client as object),
      nodeDetail: (_scope: Scope, id: string) =>
        Promise.resolve(detailOf(id, files[id] === true)),
      nodeSource,
    } as unknown as HyllaClient;
    return { ...fake, client, nodeSource };
  }

  /** The pane drawn around f, with f selected, on a surface that shows the strip. */
  async function drawn(
    files: Record<string, boolean>,
    answer: NodeSource | Error = FOUND,
  ) {
    useGraphStore.setState({ selection: "f" });
    const fake = sourcedClient(files, answer);
    show(fake.client);
    await fake.answer(around("f", ["u"], ["d"]));
    await waitFor(() => expect(boxNames()).toEqual(["fn_d", "fn_f", "fn_u"]));
    await act(async () => {});
    return fake;
  }

  /** The strip under the drawing, or null when none shows. */
  const strip = () => document.querySelector<HTMLElement>(".flow-strip-row");
  const sourceButton = () =>
    screen.queryByRole("button", { name: "Open source" });

  const open = vi.fn();
  beforeEach(() => {
    viewWidth = 390;
    open.mockReset();
    setSourceOpener(open);
  });
  afterEach(() => {
    viewWidth = 1200;
    setSourceOpener(null);
    vi.unstubAllEnvs();
  });

  it("is offered right after the selected box's whole name, at a finger's size", async () => {
    await drawn({ f: true });
    const button = sourceButton();
    if (button === null) throw new Error("no Open source button");
    expect(strip()?.contains(button)).toBe(true);
    expect(button.tagName).toBe("BUTTON");
    expect(button.getAttribute("type")).toBe("button");
    const name = button.previousElementSibling;
    expect(name?.classList.contains("flow-strip")).toBe(true);
    expect(name?.textContent).toBe("Selected: fn_f");
    expect(button.className.split(/\s+/)).toEqual(
      expect.arrayContaining(["h-(--touch-target)", "min-w-(--touch-target)"]),
    );
  });

  it("is not offered for a node with no file, with nothing selected, on the phone build, or with no editor", async () => {
    const cases: {
      name: string;
      files: Record<string, boolean>;
      before?: () => void;
      after?: () => Promise<void>;
    }[] = [
      { name: "a node with no file", files: { f: false } },
      {
        name: "nothing selected",
        files: { f: true },
        after: () => act(async () => useGraphStore.getState().select(null)),
      },
      {
        name: "the phone build",
        files: { f: true },
        before: () => vi.stubEnv("MODE", "mobile"),
      },
      {
        name: "no editor",
        files: { f: true },
        before: () => setSourceOpener(null),
      },
    ];
    for (const { name, files, before, after } of cases) {
      before?.();
      await drawn(files);
      await after?.();
      if (name === "a node with no file")
        expect(strip()?.textContent, name).toBe("Selected: fn_f");
      expect(sourceButton(), name).toBeNull();
      cleanup();
      vi.unstubAllEnvs();
      setSourceOpener(open);
    }
  });

  it("opens the selected box's source as the info box does, and only that box's", async () => {
    const { nodeSource } = await drawn({ f: true, d: true });
    await act(async () => {
      fireEvent.click(sourceButton() as HTMLElement);
    });
    expect(nodeSource.mock.calls).toEqual([[SCOPE, "f"]]);
    expect(open.mock.calls).toEqual([["/work/f.rs", 2, 5]]);
    fireEvent.click(box("d"), { detail: 1 });
    await act(async () => {});
    await act(async () => {
      fireEvent.click(sourceButton() as HTMLElement);
    });
    expect(nodeSource.mock.calls).toEqual([
      [SCOPE, "f"],
      [SCOPE, "d"],
    ]);
    expect(within(strip() as HTMLElement).queryByRole("status")).toBeNull();
  });

  it("says why an open failed in the info box's words, and turns the button off when the node has no source", async () => {
    const cases: {
      answer: NodeSource | Error;
      words: string;
      off: boolean;
    }[] = [
      {
        answer: { kind: "no_source", reason: "no_root" },
        words: NO_SOURCE_WORDS.no_root,
        off: true,
      },
      {
        answer: new Error("the core is gone"),
        words: "Can't open the source: the core is gone",
        off: false,
      },
    ];
    for (const { answer, words, off } of cases) {
      await drawn({ f: true }, answer);
      const button = sourceButton() as HTMLButtonElement;
      await act(async () => {
        fireEvent.click(button);
      });
      expect(open).not.toHaveBeenCalled();
      expect(
        within(strip() as HTMLElement).getByRole("status").textContent,
      ).toBe(words);
      expect(button.disabled, words).toBe(off);
      cleanup();
    }
  });
});
