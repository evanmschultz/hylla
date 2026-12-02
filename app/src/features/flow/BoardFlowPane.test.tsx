// @vitest-environment jsdom
import type { KanbanBoardGraph, KanbanGraphCard } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { useState } from "react";
import {
  afterAll,
  afterEach,
  beforeAll,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { BOARD_WORDS, BoardFlowPane } from "./BoardFlowPane";
import {
  DEFAULT_FLOW_DIRECTION,
  type FlowDirection,
} from "./FlowDirectionChoice";
import { FlowPane } from "./FlowPane";
import {
  type LevelLayoutOptions,
  levelLayout,
  type PackedLevelGraph,
} from "./layout/levelLayout";
import { boardFlowState, type FlowState } from "./useBoardFlow";

/** Each layout asked of the worker; the test lays it out on the page. */
const { laidOut, failing } = vi.hoisted(() => ({
  laidOut: [] as { graph: unknown; options: unknown }[],
  /** While set, each layout fails with this message. */
  failing: { why: null as string | null },
}));
vi.mock("./layout/levelLayoutClient", () => ({
  createLevelLayoutClient: () => ({
    layout: (graph: PackedLevelGraph, options: LevelLayoutOptions = {}) => {
      laidOut.push({ graph, options });
      if (failing.why !== null) return Promise.reject(new Error(failing.why));
      return Promise.resolve({ result: levelLayout(graph, options), ms: 0 });
    },
    dispose: () => {},
  }),
}));

/** A view of the given width, 800 px high. */
const observerOf = (width: number) =>
  class {
    constructor(private readonly callback: ResizeObserverCallback) {}
    observe(target: Element) {
      this.callback(
        [
          {
            target,
            contentRect: { width, height: 800 },
          } as unknown as ResizeObserverEntry,
        ],
        this as unknown as ResizeObserver,
      );
    }
    unobserve() {}
    disconnect() {}
  };

const realGetContext = HTMLCanvasElement.prototype.getContext;
beforeAll(() => {
  vi.stubGlobal("requestAnimationFrame", () => 0);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  HTMLCanvasElement.prototype.getContext = (() => null) as never;
});
afterEach(() => {
  cleanup();
  laidOut.length = 0;
  failing.why = null;
});
afterAll(() => {
  vi.unstubAllGlobals();
  HTMLCanvasElement.prototype.getContext = realGetContext;
});

const card = (id: string): KanbanGraphCard => ({
  id,
  key: `key-${id}`,
  title: `Card ${id}`,
  column: "Ready",
  archived: false,
});

/** a over b over c, one chain; d stands alone. */
const BOARD: KanbanBoardGraph = {
  cards: ["a", "b", "c", "d"].map(card),
  edges: [
    { from: "b", to: "a", kind: "parent" },
    { from: "c", to: "b", kind: "parent" },
  ],
  left_out: {
    cards: 0,
    not_shown: 0,
    ties_unread: false,
    links_elsewhere: 0,
    waits_elsewhere: 0,
    waits_out_of_sight: 0,
    duties_unreadable: 0,
    archived: 0,
    ties: 0,
  },
};

function Held({ opened, flow: given }: { opened: string[]; flow?: FlowState }) {
  const [flow] = useState(() => given ?? boardFlowState(BOARD));
  const [direction, setDirection] = useState<FlowDirection>(
    DEFAULT_FLOW_DIRECTION,
  );
  return (
    <div style={{ width: 1200, height: 800 }}>
      <BoardFlowPane
        flow={flow}
        label="Board flow"
        direction={direction}
        onDirectionChange={setDirection}
        onOpen={(id) => opened.push(id)}
      />
    </div>
  );
}

async function setup(width = 1200, flow?: FlowState) {
  vi.stubGlobal("ResizeObserver", observerOf(width));
  const opened: string[] = [];
  render(<Held opened={opened} flow={flow} />);
  await screen.findAllByRole("button", { name: "Card a" });
  // A box's name says it is selected or pinned, so it is found by its index.
  const box = (id: string) =>
    document.querySelector(
      `[data-flow-node="${"abcd".indexOf(id)}"]`,
    ) as HTMLElement;
  const marks = () =>
    ["a", "b", "c", "d"]
      .map((id) => {
        const el = box(id);
        const on = ["lit", "dim", "selected", "pinned"].filter((m) =>
          el.hasAttribute(`data-${m}`),
        );
        return `${id}:${on.join(",")}`;
      })
      .join(" ");
  return { opened, box, marks };
}

const directions = () =>
  within(screen.getByRole("radiogroup", { name: "Direction" }))
    .getAllByRole("radio")
    .map((r) => `${r.textContent} ${r.getAttribute("aria-checked")}`);

describe("BoardFlowPane", () => {
  it("keeps the last graph drawn when a later read failed, and says so in its own status line", async () => {
    const ready = boardFlowState(BOARD);
    if (ready.state !== "ready") throw new Error(ready.state);
    const why =
      "Could not read the board's cards and ties: the link dropped — the last graph read stays shown.";
    const { box } = await setup(1200, { ...ready, error: why });
    expect(box("a")).not.toBeNull();
    const line = screen.getByRole("status", {
      name: "Latest flow unavailable",
    });
    expect(line.textContent).toBe(why);
    expect(screen.getByTestId("flow-status").textContent).toBe(
      "4 cards · 2 ties",
    );
  });

  it("keeps the last drawing when a newer layout fails, and says the failure in the status line", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const pane = (flow: FlowState) => (
      <div style={{ width: 1200, height: 800 }}>
        <BoardFlowPane
          flow={flow}
          label="Board flow"
          direction={DEFAULT_FLOW_DIRECTION}
          onDirectionChange={() => {}}
          onOpen={() => {}}
        />
      </div>
    );
    const { rerender } = render(pane(boardFlowState(BOARD)));
    await screen.findAllByRole("button", { name: "Card a" });

    failing.why = "the worker stopped";
    rerender(
      pane(
        boardFlowState({
          ...BOARD,
          cards: [...BOARD.cards, card("e")],
        }),
      ),
    );
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "Could not lay out the cards: Error: the worker stopped — the last drawing stays shown.",
      ),
    );
    expect(laidOut).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: "Card a" })).not.toHaveLength(
      0,
    );
    expect(screen.queryByRole("button", { name: "Card e" })).toBeNull();
  });

  it("says a layout failure in the words given now, and lays nothing out again when only those words change", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    failing.why = "the worker stopped";
    const flow = boardFlowState(BOARD);
    const pane = (layoutFailed: string) => (
      <div style={{ width: 1200, height: 800 }}>
        <FlowPane
          flow={flow}
          words={{ ...BOARD_WORDS, layoutFailed }}
          label="Board flow"
          direction={DEFAULT_FLOW_DIRECTION}
          onDirectionChange={() => {}}
          onOpen={() => {}}
        />
      </div>
    );
    const { rerender } = render(pane("Could not lay out the cards"));
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "Could not lay out the cards: Error: the worker stopped",
      ),
    );
    rerender(pane("The cards could not be laid out"));
    expect(screen.getByTestId("flow-status").textContent).toBe(
      "The cards could not be laid out: Error: the worker stopped",
    );
    await act(async () => {});
    expect(laidOut).toHaveLength(1);
  });

  it("says no failure line while the graph is current", async () => {
    await setup();
    expect(
      screen.queryByRole("status", { name: "Latest flow unavailable" }),
    ).toBeNull();
  });

  it("says in the count line how many cards the board's choices leave out", async () => {
    const narrowed = boardFlowState(BOARD, {
      keep: new Set(["a", "b", "c"]),
      columnLabel: (id) => id,
    });
    if (narrowed.state !== "ready") throw new Error(narrowed.state);
    await setup(1200, narrowed);
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toBe(
        "3 cards · 2 ties 1 card the board's search and filters leave out.",
      ),
    );
  });

  it("lights the chain on a first click and pins on the second, never on hover", async () => {
    const { box, marks } = await setup();
    expect(marks()).toBe("a: b: c: d:");
    fireEvent.pointerEnter(box("b"));
    fireEvent.pointerOver(box("b"));
    expect(marks()).toBe("a: b: c: d:");
    fireEvent.click(box("b"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim");
    fireEvent.click(box("b"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit,selected,pinned c:lit d:dim");
    // Another card of the pinned chain takes the pin.
    fireEvent.click(box("c"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit c:lit,selected,pinned d:dim");
    // A background click clears the selection but not the pin.
    fireEvent.click(screen.getByRole("region", { name: "Board flow" }));
    expect(marks()).toBe("a:lit b:lit c:lit,selected,pinned d:dim");
  });

  it("goes in on a double click and takes back the pin its clicks made", async () => {
    const { box, marks, opened } = await setup();
    fireEvent.click(box("b"), { detail: 1 });
    // The double click: its first click pins the selected card, then it goes in.
    fireEvent.click(box("b"), { detail: 1 });
    fireEvent.click(box("b"), { detail: 2 });
    fireEvent.doubleClick(box("b"), { detail: 2 });
    expect(opened).toEqual(["b"]);
    expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim");
  });

  it("goes in on Enter and keeps the pin; P toggles it", async () => {
    const { box, marks, opened } = await setup();
    fireEvent.click(box("a"), { detail: 1 });
    fireEvent.keyDown(box("a"), { key: "p" });
    expect(marks()).toBe("a:lit,selected,pinned b:lit c:lit d:dim");
    fireEvent.keyDown(box("a"), { key: "Enter" });
    expect(opened).toEqual(["a"]);
    expect(marks()).toBe("a:lit,selected,pinned b:lit c:lit d:dim");
    fireEvent.keyDown(box("a"), { key: "p" });
    expect(marks()).toBe("a:lit,selected b:lit c:lit d:dim");
  });

  it("starts left to right at every width", async () => {
    for (const width of [320, 1200]) {
      await setup(width);
      expect(directions()).toEqual([
        "Left to right true",
        "Top to bottom false",
      ]);
      expect(laidOut.map((l) => l.options)).toEqual([{ direction: "RIGHT" }]);
      cleanup();
      laidOut.length = 0;
    }
  });

  it("lays the same graph out again on a new direction, and keeps the selection and the pin", async () => {
    const { box, marks } = await setup();
    fireEvent.click(box("b"), { detail: 1 });
    fireEvent.click(box("b"), { detail: 1 });
    const before = marks();
    fireEvent.click(screen.getByRole("radio", { name: "Top to bottom" }));
    await waitFor(() => expect(laidOut).toHaveLength(2));
    expect(laidOut[1].graph).toBe(laidOut[0].graph);
    expect(laidOut[1].options).toEqual({ direction: "DOWN" });
    await act(async () => {});
    expect(directions()).toEqual(["Left to right false", "Top to bottom true"]);
    expect(marks()).toBe(before);
  });

  it("animates nothing when the person asks for reduced motion", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query.includes("prefers-reduced-motion"),
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }));
    try {
      const { box } = await setup();
      fireEvent.click(box("b"), { detail: 1 });
      fireEvent.click(screen.getByRole("radio", { name: "Top to bottom" }));
      await waitFor(() => expect(laidOut).toHaveLength(2));
      await act(async () => {});
      const pane = document.querySelector("[data-flow-pane]") as HTMLElement;
      for (const el of pane.querySelectorAll<HTMLElement>("*")) {
        expect(el.style.transition).toBe("");
        expect(el.style.animation).toBe("");
      }
      // The direction's buttons drop the colour fade their kind has.
      for (const radio of screen.getAllByRole("radio")) {
        expect(radio.className).toContain("motion-reduce:transition-none");
      }
    } finally {
      vi.stubGlobal("matchMedia", undefined);
    }
  });
});

describe("FlowPane's selection", () => {
  /** The pane with a selection the test holds, as a page that keeps one. */
  function Selecting({
    told,
    given,
  }: {
    told: (string | null)[];
    given?: string | null;
  }) {
    return (
      <div style={{ width: 1200, height: 800 }}>
        <FlowPane
          flow={boardFlowState(BOARD)}
          words={BOARD_WORDS}
          label="Board flow"
          direction={DEFAULT_FLOW_DIRECTION}
          onDirectionChange={() => {}}
          onOpen={() => {}}
          onSelect={(id) => told.push(id)}
          selected={given}
        />
      </div>
    );
  }
  const box = (id: string) =>
    document.querySelector(
      `[data-flow-node="${"abcd".indexOf(id)}"]`,
    ) as HTMLElement;

  it("tells onSelect each node a click or a key selects, and null when it is cleared", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const told: (string | null)[] = [];
    render(<Selecting told={told} />);
    await screen.findAllByRole("button", { name: "Card a" });
    fireEvent.click(box("b"), { detail: 1 });
    // A second click pins: the selection stays, so nothing new is told.
    fireEvent.click(box("b"), { detail: 1 });
    fireEvent.keyDown(box("b"), { key: "p" });
    fireEvent.click(box("d"), { detail: 1 });
    fireEvent.click(screen.getByRole("region", { name: "Board flow" }));
    expect(told).toEqual(["b", "d", null]);
  });

  it("selects the caller's selection while its graph holds it, and tells nothing back", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const told: (string | null)[] = [];
    const { rerender } = render(<Selecting told={told} given="c" />);
    await screen.findAllByRole("button", { name: "Card a" });
    await act(async () => {});
    expect(box("c").hasAttribute("data-selected")).toBe(true);
    rerender(<Selecting told={told} given="gone" />);
    expect(box("c").hasAttribute("data-selected")).toBe(true);
    rerender(<Selecting told={told} given="a" />);
    expect(box("a").hasAttribute("data-selected")).toBe(true);
    expect(told).toEqual([]);
  });
});
