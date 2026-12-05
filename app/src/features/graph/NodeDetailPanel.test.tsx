// @vitest-environment jsdom

import type {
  GraphStepQuery,
  HyllaClient,
  NodeDetail,
  NodeSource,
} from "@/lib/hylla";
import { setSourceOpener } from "@/modules/editor/lib/sourceOpener";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import * as React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type GraphLayout,
  GraphLayoutProvider,
  graphLayoutFor,
} from "./graphLayout";
import { type GoIn, NodeDetailPanel } from "./NodeDetailPanel";
import { useGraphStore } from "./store";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/** A client whose detail never arrives: these tests read only the pin. */
const client = {
  nodeDetail: () => new Promise(() => {}),
} as unknown as HyllaClient;
const selectedFold = { canFold: false, isFolded: false, toggle: () => {} };

const PHONE = graphLayoutFor(375, 667);
/** The Mac app's pane at 1280x800. */
const PANE = graphLayoutFor(514, 700);
const WIDE = graphLayoutFor(1280, 800);

/** The panel inside a graph laid out as `layout`. */
function renderIn(layout: GraphLayout) {
  return render(
    <GraphLayoutProvider value={layout}>
      <NodeDetailPanel client={client} selectedFold={selectedFold} />
    </GraphLayoutProvider>,
  );
}

beforeEach(() => {
  useGraphStore.setState({
    scope: "Corpus",
    selection: "Z",
    pinned: false,
    list: null,
  });
});

afterEach(() => {
  cleanup();
  useGraphStore.setState({
    selection: null,
    pinned: false,
    list: null,
    head: null,
  });
  useGraphStore.getState().setPinReach(null);
});

describe("the Pin button", () => {
  it("refuses a node a filter hides, and says why", () => {
    useGraphStore.getState().setPinReach(() => "filtered");
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    const pin = screen.getByTestId("node-detail-pin") as HTMLButtonElement;
    expect(pin.disabled).toBe(true);
    expect(screen.getByTestId("node-detail-pin-refused").textContent).toContain(
      "filtered out",
    );
    fireEvent.click(pin);
    expect(useGraphStore.getState().pinned).toBe(false);
  });

  it("pins a node a fold hides; the canvas then opens the fold", () => {
    useGraphStore.getState().setPinReach(() => "folded");
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    expect(screen.queryByTestId("node-detail-pin-refused")).toBeNull();
    fireEvent.click(screen.getByTestId("node-detail-pin"));
    expect(useGraphStore.getState().pinned).toBe(true);
  });
});

describe("the Open source button", () => {
  const ARTIFACT = {
    Artifact: { artifact_id: "github.com/me/z", branch: "main" },
  } as const;
  const SPAN = {
    file_path: "src/z.rs",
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

  /** Node Z's detail, with `locator` as its span of a file. */
  const detail = (locator: NodeDetail["node"]["core"]["locator"]) =>
    ({
      node: {
        core: {
          id: "Z",
          scope: ARTIFACT,
          kind: "concept.Concept",
          name: "Z",
          locator,
          content: null,
        },
        version: { snapshot_start: 1, snapshot_end: null },
        enrichment: null,
      },
      incoming: [],
      outgoing: [],
    }) as NodeDetail;

  /** A client whose detail is a span of a file and whose source read answers
   * `answer`. */
  function sourceClient(answer: NodeSource) {
    const nodeSource = vi.fn(() => Promise.resolve(answer));
    return {
      client: {
        nodeDetail: () => Promise.resolve(detail(SPAN)),
        nodeSource,
      } as unknown as HyllaClient,
      nodeSource,
    };
  }

  /** The panel, once the detail read has answered. */
  async function renderAnswered(answered: HyllaClient, layout = WIDE) {
    await act(async () => {
      render(
        <GraphLayoutProvider value={layout}>
          <NodeDetailPanel client={answered} selectedFold={selectedFold} />
        </GraphLayoutProvider>,
      );
    });
  }

  beforeEach(() => {
    useGraphStore.setState({ scope: ARTIFACT });
  });

  afterEach(() => {
    setSourceOpener(null);
    vi.unstubAllEnvs();
  });

  it("opens the selected node's file at its lines", async () => {
    const open = vi.fn();
    setSourceOpener(open);
    const { client, nodeSource } = sourceClient({
      kind: "found",
      absolute_path: "/work/z.rs",
      start_line: 2,
      end_line: 5,
    });
    await renderAnswered(client);
    const button = screen.getByRole("button", {
      name: "Open source in the editor",
    });
    expect(button.hasAttribute("title")).toBe(false);
    await act(async () => {
      fireEvent.click(button);
    });
    expect(nodeSource.mock.calls).toEqual([[ARTIFACT, "Z"]]);
    expect(open.mock.calls).toEqual([["/work/z.rs", 2, 5]]);
    expect(screen.queryByTestId("node-detail-no-source")).toBeNull();
  });

  it("says why a node has no source, and turns the button off", async () => {
    const open = vi.fn();
    setSourceOpener(open);
    const { client } = sourceClient({ kind: "no_source", reason: "no_root" });
    await renderAnswered(client);
    const button = screen.getByRole("button", {
      name: "Open source in the editor",
    }) as HTMLButtonElement;
    await act(async () => {
      fireEvent.click(button);
    });
    expect(open).not.toHaveBeenCalled();
    expect(screen.getByTestId("node-detail-no-source").textContent).toBe(
      "No source: no folder on this computer holds this node's file.",
    );
    expect(button.disabled).toBe(true);
  });

  it("drops a failed open's error when the next open works", async () => {
    const open = vi.fn();
    setSourceOpener(open);
    const nodeSource = vi
      .fn<HyllaClient["nodeSource"]>()
      .mockRejectedValueOnce(new Error("the core is gone"))
      .mockResolvedValueOnce({
        kind: "found",
        absolute_path: "/work/z.rs",
        start_line: 2,
        end_line: 5,
      });
    const failing = {
      nodeDetail: () => Promise.resolve(detail(SPAN)),
      nodeSource,
    } as unknown as HyllaClient;
    await renderAnswered(failing);
    const button = screen.getByRole("button", {
      name: "Open source in the editor",
    });
    await act(async () => {
      fireEvent.click(button);
    });
    expect(screen.getByTestId("node-detail-no-source").textContent).toBe(
      "Can't open the source: the core is gone",
    );
    await act(async () => {
      fireEvent.click(button);
    });
    expect(open.mock.calls).toEqual([["/work/z.rs", 2, 5]]);
    expect(screen.queryByTestId("node-detail-no-source")).toBeNull();
  });

  it("turns the button on again when the graph's head moves", async () => {
    setSourceOpener(vi.fn());
    const { client } = sourceClient({ kind: "no_source", reason: "no_root" });
    await renderAnswered(client);
    const button = screen.getByRole("button", {
      name: "Open source in the editor",
    }) as HTMLButtonElement;
    await act(async () => {
      fireEvent.click(button);
    });
    expect(button.disabled).toBe(true);
    await act(async () => {
      useGraphStore
        .getState()
        .setHead({ node_count: 1, edge_count: 0, max_snapshot: 2 });
    });
    const again = screen.getByRole("button", {
      name: "Open source in the editor",
    }) as HTMLButtonElement;
    expect(again.disabled).toBe(false);
    expect(screen.queryByTestId("node-detail-no-source")).toBeNull();
  });

  it("is a finger's size where the panel's other buttons are", async () => {
    setSourceOpener(vi.fn());
    const { client } = sourceClient({ kind: "no_source", reason: "no_root" });
    await renderAnswered(client, PHONE);
    expect(
      screen
        .getByRole("button", { name: "Open source in the editor" })
        .className.split(/\s+/),
    ).toEqual(expect.arrayContaining(["min-h-11", "min-w-11"]));
  });

  it("is not shown for a node that is part of no file", async () => {
    setSourceOpener(vi.fn());
    const cases = [
      { name: "a concept", locator: null, shown: false },
      { name: "a span of a file", locator: SPAN, shown: true },
    ];
    for (const { name, locator, shown } of cases) {
      const answered = {
        nodeDetail: () => Promise.resolve(detail(locator)),
        nodeSource: vi.fn(),
      } as unknown as HyllaClient;
      await renderAnswered(answered);
      expect(screen.getByTestId("node-detail-kind").textContent, name).toBe(
        "concept.Concept",
      );
      expect(
        screen.queryByTestId("node-detail-open-source") !== null,
        name,
      ).toBe(shown);
      cleanup();
    }
  });

  it("is not shown while the node's detail is still loading", () => {
    setSourceOpener(vi.fn());
    const loading = {
      nodeDetail: () => new Promise(() => {}),
      nodeSource: vi.fn(),
    } as unknown as HyllaClient;
    render(<NodeDetailPanel client={loading} selectedFold={selectedFold} />);
    expect(screen.queryByTestId("node-detail-open-source")).toBeNull();
  });

  it("is not shown in the corpus, where no checkout holds a node's file", async () => {
    setSourceOpener(vi.fn());
    useGraphStore.setState({ scope: "Corpus" });
    const { client, nodeSource } = sourceClient({
      kind: "no_source",
      reason: "no_root",
    });
    await renderAnswered(client);
    expect(screen.getByTestId("node-detail-kind").textContent).toBe(
      "concept.Concept",
    );
    expect(screen.queryByTestId("node-detail-open-source")).toBeNull();
    expect(nodeSource).not.toHaveBeenCalled();
  });

  it("is not shown on the phone build, nor where no editor is mounted", async () => {
    const { client } = sourceClient({ kind: "no_source", reason: "no_root" });
    await renderAnswered(client);
    expect(screen.queryByTestId("node-detail-open-source")).toBeNull();
    cleanup();
    setSourceOpener(vi.fn());
    vi.stubEnv("MODE", "mobile");
    await renderAnswered(client);
    expect(screen.queryByTestId("node-detail-open-source")).toBeNull();
  });
});

describe("the info box at phone width", () => {
  it("is a bottom sheet of at most 45% of the graph, with no backdrop, while unpinned", () => {
    const { container } = renderIn(PHONE);
    const panel = screen.getByRole("region", { name: "Node detail" });
    const classes = panel.className.split(/\s+/);
    expect(classes).toEqual(
      expect.arrayContaining([
        "absolute",
        "inset-x-0",
        "bottom-0",
        "max-h-[45%]",
      ]),
    );
    expect(classes).not.toContain("top-0");
    expect(classes).not.toContain("inset-0");
    // Nothing covers the canvas above the sheet: the graph keeps its taps.
    expect(container.querySelector("[aria-hidden='true'].fixed")).toBeNull();
    expect(container.children).toHaveLength(1);
  });

  it("keeps its buttons at least 44 px on the phone", () => {
    renderIn(PHONE);
    for (const name of ["Close node detail", "Pin"])
      expect(
        screen.getByRole("button", { name }).className.split(/\s+/),
      ).toEqual(expect.arrayContaining(["min-h-11", "min-w-11"]));
  });

  it("keeps the pinned box as it is: the lower half, the graph above", () => {
    useGraphStore.setState({ pinned: true });
    renderIn(PHONE);
    const classes = screen
      .getByRole("region", { name: "Node detail" })
      .className.split(/\s+/);
    expect(classes).toEqual(expect.arrayContaining(["top-1/2", "bottom-0"]));
    expect(classes).not.toContain("max-h-[45%]");
  });
});

describe("the info box in a pane beside other panes", () => {
  it("is the bottom sheet, as on the phone, sized by the graph and not the window", () => {
    renderIn(PANE);
    const panel = screen.getByRole("region", { name: "Node detail" });
    expect(panel.dataset.sheet).toBe("true");
    const classes = panel.className.split(/\s+/);
    expect(classes).toEqual(
      expect.arrayContaining(["absolute", "bottom-0", "max-h-[45%]"]),
    );
    expect(classes.join(" ")).not.toMatch(/dvh|md:|sm:/);
    // A pointer, not a finger: no 44 px floor.
    expect(
      screen.getByRole("button", { name: "Pin" }).className.split(/\s+/),
    ).not.toContain("min-h-11");
  });

  it("carries the fold action where it is a sheet, and leaves it to the canvas beside the wide box", () => {
    renderIn(PANE);
    expect(screen.getByTestId("node-detail-fold-selected")).toBeTruthy();
    cleanup();
    renderIn(WIDE);
    expect(screen.queryByTestId("node-detail-fold-selected")).toBeNull();
  });
});

describe("the info box beside a wide graph", () => {
  it("sits at the right edge, as tall as the graph and no taller", () => {
    renderIn(WIDE);
    const classes = screen
      .getByRole("region", { name: "Node detail" })
      .className.split(/\s+/);
    expect(classes).toEqual(
      expect.arrayContaining(["absolute", "inset-y-0", "right-0", "w-80"]),
    );
  });
});

describe("the info box's header", () => {
  it("holds the title, Close and Pin; only the detail under it scrolls", () => {
    for (const layout of [PHONE, PANE, WIDE]) {
      renderIn(layout);
      const panel = screen.getByRole("region", { name: "Node detail" });
      const header = screen.getByTestId("node-detail-header");
      const body = screen.getByTestId("node-detail-body");
      expect(panel.className.split(/\s+/)).not.toContain("overflow-y-auto");
      expect(header.className.split(/\s+/)).toContain("shrink-0");
      expect(body.className.split(/\s+/)).toEqual(
        expect.arrayContaining([
          layout === PHONE ? "min-h-[60%]" : "min-h-0",
          "flex-1",
          "overflow-y-auto",
        ]),
      );
      // A sheet is titled by the selected node, from the first frame; the
      // box at the right edge keeps its fixed title.
      expect(header.querySelector("h2[data-panel-title]")?.textContent).toBe(
        layout === WIDE ? "Node detail" : "Z",
      );
      expect(
        header.contains(
          screen.getByRole("button", { name: "Close node detail" }),
        ),
      ).toBe(true);
      expect(header.contains(screen.getByTestId("node-detail-pin"))).toBe(true);
      cleanup();
    }
  });
});

describe("the Pin and Fold buttons", () => {
  it("show their key in sight, beside a name that stays the label", () => {
    renderIn(PANE);
    for (const [name, key] of [
      ["Pin", "P"],
      ["Collapse selected subtree", "F"],
    ] as const) {
      const button = screen.getByRole("button", { name });
      const hint = button.querySelector("kbd");
      expect(hint?.textContent, name).toBe(key);
      // The name already says the key: read once, not twice.
      expect(hint?.getAttribute("aria-hidden"), name).toBe("true");
      expect(button.getAttribute("aria-keyshortcuts"), name).toBe(key);
      expect(button.hasAttribute("title"), name).toBe(false);
    }
  });
});

describe("an edge row", () => {
  const PEER = "repo@main/src/a/very/long/path/to/the/module.rs/handler";
  const detail = {
    node: {
      core: { id: "Z", kind: "code.function_item", name: "z" },
      enrichment: null,
    },
    incoming: [],
    outgoing: [
      { from: "Z", to: PEER, edge_family: "contains", relation_kind: null },
    ],
  } as unknown as NodeDetail;
  const ready = {
    nodeDetail: () => Promise.resolve(detail),
  } as unknown as HyllaClient;

  it("names its peer by id for the page, and wraps a long one so all of it is in sight", async () => {
    render(
      <GraphLayoutProvider value={PANE}>
        <NodeDetailPanel client={ready} selectedFold={selectedFold} />
      </GraphLayoutProvider>,
    );
    const outgoing = await screen.findByTestId("node-detail-outgoing");
    const row = outgoing.querySelector("button");
    expect(row?.dataset.nodeId).toBe(PEER);
    expect(row?.textContent).toContain(PEER);
    const classes = row?.className.split(/\s+/) ?? [];
    expect(classes).toContain("break-words");
    expect(classes).not.toContain("truncate");
    expect(row?.hasAttribute("title")).toBe(false);
  });
});

describe("the walk of the graph", () => {
  const detail = {
    node: {
      core: { id: "Z", kind: "code.function_item", name: "z" },
      enrichment: null,
    },
    incoming: [],
    outgoing: [],
  } as unknown as NodeDetail;

  it("reads the selected node's steps from the core, and a row walks on", async () => {
    const graphStep = vi.fn((query: GraphStepQuery) =>
      Promise.resolve({
        items:
          query.request.direction === "up" &&
          query.request.relation === "contains"
            ? [
                {
                  start: "Z",
                  id: "FILE",
                  kind: "code.File",
                  name: "z.rs",
                  family: "contains",
                  verb: null,
                },
              ]
            : [],
        missing_ends: [],
        left_out: 0,
        left_out_verbs: [],
        missing_starts: [],
        limit: 100,
        next_cursor: null,
        truncated: false,
      }),
    );
    const ready = {
      nodeDetail: () => Promise.resolve(detail),
      graphStep,
    } as unknown as HyllaClient;
    render(
      <GraphLayoutProvider value={PANE}>
        <NodeDetailPanel client={ready} selectedFold={selectedFold} />
      </GraphLayoutProvider>,
    );
    const parents = await screen.findByTestId("step-walk-parents");
    const row = await within(parents).findByRole("button", { name: "z.rs" });
    expect(
      graphStep.mock.calls.every(
        ([query]) =>
          query.scope === "Corpus" &&
          query.request.starts.length === 1 &&
          query.request.starts[0] === "Z",
      ),
    ).toBe(true);
    fireEvent.click(row);
    expect(useGraphStore.getState().selection).toBe("FILE");
  });
});

describe("the sheet's title", () => {
  const detail = {
    node: {
      core: { id: "Z", kind: "code.function_item", name: "handle_request" },
      enrichment: null,
    },
    incoming: [],
    outgoing: [],
  } as unknown as NodeDetail;
  const ready = {
    nodeDetail: () => Promise.resolve(detail),
  } as unknown as HyllaClient;

  it("is the node's name in the narrow band and on the phone; its label still says what the box is", async () => {
    for (const layout of [PANE, PHONE]) {
      render(
        <GraphLayoutProvider value={layout}>
          <NodeDetailPanel client={ready} selectedFold={selectedFold} />
        </GraphLayoutProvider>,
      );
      const title = await screen.findByText("handle_request", {
        selector: "[data-testid='node-detail-title']",
      });
      expect(title.tagName, layout.band).toBe("H2");
      expect(
        screen.getByRole("region", { name: "Node detail" }),
        layout.band,
      ).toBeTruthy();
      cleanup();
    }
  });

  it("is the selected node's own name from the first frame, never the last node's", async () => {
    const named = (id: string, name: string) =>
      ({
        node: {
          core: { id, kind: "code.function_item", name },
          enrichment: null,
        },
        incoming: [],
        outgoing: [],
      }) as unknown as NodeDetail;
    const answers = new Map<string, NodeDetail>([
      ["A", named("A", "first_node")],
    ]);
    const slow = {
      // Only A's detail arrives: the others' titles must not wait for theirs.
      nodeDetail: (_scope: unknown, id: string) =>
        answers.has(id)
          ? Promise.resolve(answers.get(id))
          : new Promise(() => {}),
    } as unknown as HyllaClient;
    useGraphStore.setState({
      selection: "A",
      view: {
        nodes: [
          { id: "A", name: "first_node" },
          { id: "repo@main/src/lib.rs/second", name: "second_node" },
          { id: "repo@main/src/lib.rs/blank", name: "" },
        ],
      } as never,
    });
    /** Every title the page shows, read as each frame is put on screen. */
    const titles: string[] = [];
    function Frames(): null {
      // Drawn again with every selection, in the panel's own commit.
      useGraphStore((s) => s.selection);
      React.useLayoutEffect(() => {
        titles.push(
          document.querySelector("[data-testid='node-detail-title']")
            ?.textContent ?? "",
        );
      });
      return null;
    }
    render(
      <GraphLayoutProvider value={PANE}>
        <NodeDetailPanel client={slow} selectedFold={selectedFold} />
        <Frames />
      </GraphLayoutProvider>,
    );
    await screen.findByText("first_node", {
      selector: "[data-testid='node-detail-title']",
    });
    titles.length = 0;
    act(() => {
      useGraphStore.setState({ selection: "repo@main/src/lib.rs/second" });
    });
    expect(titles[0]).toBe("second_node");
    expect(titles).not.toContain("first_node");
    titles.length = 0;
    act(() => {
      useGraphStore.setState({ selection: "repo@main/src/lib.rs/blank" });
    });
    expect(titles[0]).toBe("blank");
    useGraphStore.setState({ view: null });
  });
});

describe("focus when the info box closes", () => {
  it("goes to the canvas when Close closes the sheet with focus in it", () => {
    const canvas = document.createElement("div");
    canvas.tabIndex = 0;
    canvas.setAttribute("aria-label", "Graph");
    document.body.appendChild(canvas);
    try {
      render(
        <GraphLayoutProvider value={PANE}>
          <NodeDetailPanel
            client={client}
            selectedFold={selectedFold}
            returnFocusTo={() => canvas}
          />
        </GraphLayoutProvider>,
      );
      const close = screen.getByRole("button", { name: "Close node detail" });
      close.focus();
      fireEvent.click(close);
      expect(screen.queryByRole("region", { name: "Node detail" })).toBeNull();
      expect(document.activeElement).toBe(canvas);
    } finally {
      canvas.remove();
    }
  });

  it("leaves focus alone when the sheet closes with focus elsewhere", () => {
    const outside = document.createElement("button");
    document.body.appendChild(outside);
    const canvas = document.createElement("div");
    canvas.tabIndex = 0;
    document.body.appendChild(canvas);
    try {
      render(
        <GraphLayoutProvider value={PHONE}>
          <NodeDetailPanel
            client={client}
            selectedFold={selectedFold}
            returnFocusTo={() => canvas}
          />
        </GraphLayoutProvider>,
      );
      outside.focus();
      act(() => useGraphStore.setState({ selection: null }));
      expect(document.activeElement).toBe(outside);
    } finally {
      outside.remove();
      canvas.remove();
    }
  });
});

describe("the phone sheet's compact header", () => {
  const LONG =
    "a_handler_with_a_name_long_enough_to_wrap_onto_more_than_two_lines_of_the_sheet";
  const detail = {
    node: {
      core: {
        id: `repo@main/src/hub.rs/${LONG}`,
        kind: "code.function_item",
        name: LONG,
      },
      enrichment: null,
    },
    incoming: [],
    outgoing: [],
  } as unknown as NodeDetail;
  const ready = {
    nodeDetail: () => Promise.resolve(detail),
  } as unknown as HyllaClient;
  const fold = { canFold: true, isFolded: false, toggle: () => {} };

  async function renderPhone(): Promise<void> {
    render(
      <GraphLayoutProvider value={PHONE}>
        <NodeDetailPanel client={ready} selectedFold={fold} />
      </GraphLayoutProvider>,
    );
    await screen.findByTestId("node-detail-id");
  }

  it("is the name, two lines at most, over one row of kind, Pin and Close", async () => {
    await renderPhone();
    const header = screen.getByTestId("node-detail-header");
    const title = screen.getByTestId("node-detail-title");
    expect(title.textContent).toBe(LONG);
    expect(title.className.split(/\s+/)).toEqual(
      expect.arrayContaining(["line-clamp-2", "break-words"]),
    );
    const row = screen.getByTestId("node-detail-header-kind").parentElement;
    expect(row?.textContent).toContain("function item");
    expect(row?.contains(screen.getByTestId("node-detail-pin"))).toBe(true);
    expect(
      row?.contains(screen.getByRole("button", { name: "Close node detail" })),
    ).toBe(true);
    // Header: the title, then the row; nothing else.
    expect(Array.from(header.children)).toEqual([title, row]);
  });

  it("moves the path, the counts, the fold and the pinned note into the scrolling body", async () => {
    useGraphStore.setState({ pinned: true });
    await renderPhone();
    const header = screen.getByTestId("node-detail-header");
    const body = screen.getByTestId("node-detail-body");
    for (const id of [
      "node-detail-pinned",
      "node-detail-fold-selected",
      "node-detail-id",
      "node-detail-incoming",
      "node-detail-outgoing",
    ]) {
      expect(body.contains(screen.getByTestId(id)), id).toBe(true);
      expect(header.contains(screen.getByTestId(id)), id).toBe(false);
    }
    // In the body the note comes first, then the fold, then the detail.
    const order = [
      "node-detail-pinned",
      "node-detail-fold-selected",
      "node-detail-id",
    ].map((id) => screen.getByTestId(id));
    for (let i = 1; i < order.length; i += 1)
      expect(
        order[i - 1].compareDocumentPosition(order[i]) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
  });

  it("gives the body at least 60% of a sheet of a set height", async () => {
    await renderPhone();
    const panel = screen.getByRole("region", { name: "Node detail" });
    expect(panel.className.split(/\s+/)).toContain("h-[45%]");
    const body = screen.getByTestId("node-detail-body");
    expect(body.className.split(/\s+/)).toContain("min-h-[60%]");
    expect(body.className.split(/\s+/)).not.toContain("min-h-0");
  });
});

describe("the Go in button", () => {
  /** The panel in the flow, offered `goIn`; focus goes back to `back`. */
  function renderGoIn(goIn: GoIn | null, back: HTMLElement | null = null) {
    return render(
      <NodeDetailPanel
        client={client}
        selectedFold={selectedFold}
        flow
        goIn={goIn}
        returnFocusTo={() => back}
      />,
    );
  }
  const goInButton = () => screen.queryByRole("button", { name: "Go in" });

  const cases = [
    { name: "a node the flow can go in to", goIn: "Z", shown: true },
    { name: "the node the flow is already in", goIn: null, shown: false },
    { name: "an offer made for another node", goIn: "Y", shown: false },
  ] as const;
  for (const c of cases) {
    it(`is ${c.shown ? "shown" : "hidden"} for ${c.name}`, () => {
      renderGoIn(c.goIn === null ? null : { id: c.goIn, run: vi.fn() });
      expect(goInButton() !== null).toBe(c.shown);
    });
  }

  it("goes in by the flow's own dive, and hands focus to the flow", () => {
    const run = vi.fn();
    const back = document.createElement("div");
    back.tabIndex = -1;
    document.body.append(back);
    try {
      renderGoIn({ id: "Z", run }, back);
      fireEvent.click(goInButton() as HTMLElement);
      expect(run).toHaveBeenCalledTimes(1);
      expect(document.activeElement).toBe(back);
    } finally {
      back.remove();
    }
  });

  it("is a plain button the keys reach and press", () => {
    const run = vi.fn();
    renderGoIn({ id: "Z", run });
    const button = goInButton() as HTMLButtonElement;
    expect(button.tagName).toBe("BUTTON");
    expect(button.type).toBe("button");
    expect(button.disabled).toBe(false);
    button.focus();
    expect(document.activeElement).toBe(button);
    // Enter or Space on a focused button is a click with no pointer (detail 0).
    fireEvent.click(button, { detail: 0 });
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("is not offered on the map, where nothing goes in", () => {
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    expect(goInButton()).toBeNull();
  });
});
