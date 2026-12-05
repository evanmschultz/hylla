// @vitest-environment jsdom
import type { KanbanBoardGraph, KanbanGraphCard } from "@/lib/hylla";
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

/**
 * A box by its card's id. A box's name says it is selected or pinned, and its
 * index moves when a pin hides boxes, so it is found by its title.
 */
const boxOf = (id: string) =>
  [...document.querySelectorAll<HTMLElement>("[data-flow-node]")].find(
    (el) => el.querySelector(".flow-box-title")?.textContent === `Card ${id}`,
  ) ?? null;

/** Each card's marks; a card the drawing hides is "hidden". */
const marksOf = (ids: readonly string[]) =>
  ids
    .map((id) => {
      const el = boxOf(id);
      if (el === null) return `${id}:hidden`;
      const on = ["lit", "dim", "selected", "pinned"].filter((m) =>
        el.hasAttribute(`data-${m}`),
      );
      return `${id}:${on.join(",")}`;
    })
    .join(" ");

async function setup(width = 1200, flow?: FlowState) {
  vi.stubGlobal("ResizeObserver", observerOf(width));
  const opened: string[] = [];
  render(<Held opened={opened} flow={flow} />);
  await screen.findAllByRole("button", { name: "Card a" });
  const box = (id: string) => boxOf(id) as HTMLElement;
  const marks = () => marksOf(["a", "b", "c", "d"]);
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

  it("on a 100 ms rest shows a box and lights the chain, and picks nothing", async () => {
    const { box, marks } = await setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const tip = () => document.querySelector('[role="tooltip"]');
    const keyRows = () => document.querySelectorAll(".flow-key-row").length;
    const before = { laid: laidOut.length, rows: keyRows() };
    const mouse = { pointerType: "mouse" };
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      fireEvent.pointerOver(box("b"), mouse);
      act(() => vi.advanceTimersByTime(99));
      expect(tip()).toBeNull();
      expect(marks()).toBe("a: b: c: d:");
      act(() => vi.advanceTimersByTime(1));
      expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
        "Card b",
      );
      // Lit as a click lights it, while nothing is selected or pinned; the
      // key keeps its rows, so it keeps its corner.
      expect(marks()).toBe("a:lit b:lit c:lit d:dim");
      expect(keyRows()).toBe(before.rows);
      fireEvent.pointerLeave(surface);
      expect(tip()).toBeNull();
      expect(marks()).toBe("a: b: c: d:");
      // A leave before the rest is done shows and lights nothing.
      fireEvent.pointerOver(box("d"), mouse);
      act(() => vi.advanceTimersByTime(60));
      fireEvent.pointerLeave(surface);
      act(() => vi.advanceTimersByTime(200));
      expect(tip()).toBeNull();
      expect(marks()).toBe("a: b: c: d:");
    } finally {
      vi.useRealTimers();
    }
    await act(async () => {});
    expect(laidOut).toHaveLength(before.laid);
  });

  it("with a selection or a pin, hover only shows the box and lights nothing", async () => {
    const { box, marks } = await setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const tip = () => document.querySelector('[role="tooltip"]');
    const mouse = { pointerType: "mouse" };
    const restOn = (id: string) => {
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      try {
        fireEvent.pointerOver(box(id), mouse);
        act(() => vi.advanceTimersByTime(100));
      } finally {
        vi.useRealTimers();
      }
    };
    fireEvent.click(box("b"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim");
    restOn("d");
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      "Card d",
    );
    expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim");
    fireEvent.pointerLeave(surface);
    fireEvent.click(box("b"), { detail: 1 });
    await waitFor(() =>
      expect(marks()).toBe("a:lit b:lit,selected,pinned c:lit d:hidden"),
    );
    restOn("a");
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      "Card a",
    );
    expect(marks()).toBe("a:lit b:lit,selected,pinned c:lit d:hidden");
  });

  it("lights the chain on a first click and pins on the second", async () => {
    const { box, marks } = await setup();
    expect(marks()).toBe("a: b: c: d:");
    fireEvent.click(box("b"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim");
    fireEvent.click(box("b"), { detail: 1 });
    // The pin draws only its chain, and dims nothing.
    await waitFor(() =>
      expect(marks()).toBe("a:lit b:lit,selected,pinned c:lit d:hidden"),
    );
    // A click on another card of the chain selects it; a second pins it.
    fireEvent.click(box("c"), { detail: 1 });
    expect(marks()).toBe("a:lit b:lit,pinned c:lit,selected d:hidden");
    fireEvent.click(box("c"), { detail: 1 });
    await waitFor(() =>
      expect(marks()).toBe("a:lit b:lit c:lit,selected,pinned d:hidden"),
    );
    // A background click clears the selection but not the pin.
    fireEvent.click(screen.getByRole("region", { name: "Board flow" }));
    expect(marks()).toBe("a:lit b:lit c:lit,selected,pinned d:hidden");
  });

  it("offers no Open source in the strip under the drawing: a card has no source", async () => {
    setSourceOpener(() => {});
    try {
      const { box } = await setup(390);
      fireEvent.click(box("b"), { detail: 1 });
      const strip = document.querySelector(".flow-strip-row");
      expect(strip?.textContent).toBe("Selected: Card b");
      expect(strip?.querySelector("button")).toBeNull();
      expect(screen.queryByRole("button", { name: /Open source/ })).toBeNull();
    } finally {
      setSourceOpener(null);
    }
  });

  it("goes in on a double click and takes back the pin its clicks made", async () => {
    const { box, marks, opened } = await setup();
    fireEvent.click(box("b"), { detail: 1 });
    // The double click: its first click pins the selected card, then it goes in.
    fireEvent.click(box("b"), { detail: 1 });
    fireEvent.click(box("b"), { detail: 2 });
    fireEvent.doubleClick(box("b"), { detail: 2 });
    expect(opened).toEqual(["b"]);
    await waitFor(() =>
      expect(marks()).toBe("a:lit b:lit,selected c:lit d:dim"),
    );
  });

  it("goes in on Enter and keeps the pin; P toggles it", async () => {
    const { box, marks, opened } = await setup();
    fireEvent.click(box("a"), { detail: 1 });
    fireEvent.keyDown(box("a"), { key: "p" });
    await waitFor(() =>
      expect(marks()).toBe("a:lit,selected,pinned b:lit c:lit d:hidden"),
    );
    fireEvent.keyDown(box("a"), { key: "Enter" });
    expect(opened).toEqual(["a"]);
    expect(marks()).toBe("a:lit,selected,pinned b:lit c:lit d:hidden");
    fireEvent.keyDown(box("a"), { key: "p" });
    await waitFor(() =>
      expect(marks()).toBe("a:lit,selected b:lit c:lit d:dim"),
    );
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
    await waitFor(() => expect(laidOut).toHaveLength(2));
    await waitFor(() => expect(boxOf("d")).toBeNull());
    const before = marks();
    fireEvent.click(screen.getByRole("radio", { name: "Top to bottom" }));
    await waitFor(() => expect(laidOut).toHaveLength(3));
    // The pinned chain, laid out again.
    expect(laidOut[2].graph).toBe(laidOut[1].graph);
    expect(laidOut[2].options).toEqual({ direction: "DOWN" });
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
  const box = (id: string) => boxOf(id) as HTMLElement;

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

describe("FlowPane's pin", () => {
  /** a over b over c, and e under a; d stands alone. */
  const BRANCH: KanbanBoardGraph = {
    ...BOARD,
    cards: ["a", "b", "c", "d", "e"].map(card),
    edges: [...BOARD.edges, { from: "e", to: "a", kind: "parent" }],
  };

  function Pinning({
    flow,
    told,
    given,
    touch,
    opened,
  }: {
    flow: FlowState;
    told?: (string | null)[];
    given?: string | null;
    touch?: boolean;
    opened?: string[];
  }) {
    return (
      <div style={{ width: 1200, height: 800 }}>
        <FlowPane
          flow={flow}
          words={BOARD_WORDS}
          label="Board flow"
          direction={DEFAULT_FLOW_DIRECTION}
          onDirectionChange={() => {}}
          onOpen={(id) => opened?.push(id)}
          touch={touch}
          {...(told === undefined
            ? {}
            : {
                onSelect: (id: string | null) => told.push(id),
                selected: given,
              })}
        />
      </div>
    );
  }

  const status = () => screen.getByTestId("flow-status");
  const strip = () => document.querySelector("[data-flow-pinned]");
  const pinByClicks = async (id: string) => {
    fireEvent.click(boxOf(id) as HTMLElement, { detail: 1 });
    fireEvent.click(boxOf(id) as HTMLElement, { detail: 1 });
    await waitFor(() =>
      expect(boxOf(id)?.hasAttribute("data-pinned")).toBe(true),
    );
    await waitFor(() => expect(status().textContent).toMatch(/pinned chain/));
  };
  const start = async (flow: FlowState = boardFlowState(BOARD)) => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const view = render(<Pinning flow={flow} />);
    await screen.findAllByRole("button", { name: "Card a" });
    return view;
  };

  it("lays out only the pinned chain, says what it hides, and draws every card again on unpin with no new layout", async () => {
    await start();
    expect(strip()).toBeNull();
    await pinByClicks("b");
    expect(laidOut).toHaveLength(2);
    const chain = laidOut[1].graph as PackedLevelGraph;
    expect(chain.width).toHaveLength(3);
    expect([...chain.upper]).toEqual([0, 1]);
    expect([...chain.lower]).toEqual([1, 2]);
    expect(marksOf(["a", "b", "c", "d"])).toBe(
      "a:lit b:lit,selected,pinned c:lit d:hidden",
    );
    expect(status().getAttribute("role")).toBe("status");
    expect(status().textContent).toBe(
      "3 cards · 2 ties 1 card is outside the pinned chain and hidden.",
    );
    expect(strip()?.textContent).toContain("Pinned: Card b");

    const unpin = screen.getByRole("button", { name: "Unpin Card b" });
    act(() => unpin.focus());
    fireEvent.click(unpin);
    await waitFor(() => expect(boxOf("d")).not.toBeNull());
    expect(laidOut).toHaveLength(2);
    expect(status().textContent).toBe("4 cards · 2 ties");
    expect(strip()).toBeNull();
    expect(marksOf(["a", "b", "c", "d"])).toBe(
      "a:lit b:lit,selected c:lit d:dim",
    );
    // The button went with the strip; the keys went to the box, not the page.
    await waitFor(() => expect(document.activeElement).toBe(boxOf("b")));
  });

  it("says in the status line how many cards the pin hides, in each form", async () => {
    const lone = (ids: string[]) => ({
      ...BOARD,
      cards: [...BOARD.cards, ...ids.map(card)],
    });
    const narrowed = boardFlowState(BOARD, {
      keep: new Set(["a", "b", "c"]),
      columnLabel: (id) => id,
    });
    const cases: [string, FlowState, string][] = [
      [
        "none hidden",
        narrowed,
        "3 cards · 2 ties Every card is in the pinned chain. 1 card the board's search and filters leave out.",
      ],
      [
        "one hidden",
        boardFlowState(BOARD),
        "3 cards · 2 ties 1 card is outside the pinned chain and hidden.",
      ],
      [
        "several hidden",
        boardFlowState(lone(["e", "f"])),
        "3 cards · 2 ties 3 cards are outside the pinned chain and hidden.",
      ],
    ];
    for (const [name, flow, said] of cases) {
      await start(flow);
      await pinByClicks("b");
      expect(status().textContent, name).toBe(said);
      cleanup();
      laidOut.length = 0;
    }
  });

  it("pins a box whose chain is the whole graph with no new layout, and a click on the chain still selects", async () => {
    await start(
      boardFlowState(BOARD, {
        keep: new Set(["a", "b", "c"]),
        columnLabel: (id) => id,
      }),
    );
    expect(laidOut).toHaveLength(1);
    await pinByClicks("b");
    expect(laidOut).toHaveLength(1);
    expect(marksOf(["a", "b", "c"])).toBe("a:lit b:lit,selected,pinned c:lit");
    expect(status().textContent).toBe(
      "3 cards · 2 ties Every card is in the pinned chain. 1 card the board's search and filters leave out.",
    );
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    expect(marksOf(["a", "b", "c"])).toBe("a:lit,selected b:lit,pinned c:lit");
    await act(async () => {});
    expect(laidOut).toHaveLength(1);
  });

  it("names the pinned box once on a narrow surface: in the pin's strip, not again under the drawing", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(390));
    render(<Pinning flow={boardFlowState(BOARD)} />);
    await screen.findAllByRole("button", { name: "Card a" });
    await pinByClicks("b");
    const named = () =>
      (document.body.textContent ?? "").split("Pinned: Card b").length - 1;
    expect(named()).toBe(1);
    expect(strip()?.textContent).toContain("Pinned: Card b");
    expect(document.querySelector(".flow-strip-row")).toBeNull();
    // Another box of the chain, selected, is still named under the drawing.
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    expect(document.querySelector(".flow-strip")?.textContent).toBe(
      "Selected: Card a",
    );
  });

  it("holds the strip above the drawing, outside the panned scene, with buttons a finger can press", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    render(<Pinning flow={boardFlowState(BOARD)} touch />);
    await screen.findAllByRole("button", { name: "Card a" });
    await pinByClicks("b");
    const bar = strip() as HTMLElement;
    const surface = screen.getByRole("region", { name: "Board flow" });
    expect(bar.closest(".flow-world")).toBeNull();
    expect(surface.contains(bar)).toBe(false);
    // Before the surface in the page, so Tab reaches it first.
    expect(
      bar.compareDocumentPosition(surface) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).not.toBe(0);
    const buttons = within(bar).getAllByRole("button");
    expect(buttons.map((b) => b.getAttribute("aria-label"))).toEqual([
      "Show pinned box Card b",
      "Unpin Card b",
    ]);
    for (const button of buttons) {
      expect(button.getAttribute("data-size")).toBe("touch");
    }
    for (const el of [bar, ...bar.querySelectorAll("*")]) {
      expect(el.hasAttribute("title")).toBe(false);
    }
  });

  it("brings the pinned box into view and gives it the keys on Show pinned box", async () => {
    const { container } = await start();
    await pinByClicks("b");
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      container.querySelector<HTMLElement>(".flow-world")?.style.transform ??
      "";
    for (let i = 0; i < 40; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
    const panned = world();
    fireEvent.click(
      screen.getByRole("button", { name: "Show pinned box Card b" }),
    );
    await waitFor(() => expect(document.activeElement).toBe(boxOf("b")));
    expect(world()).not.toBe(panned);
  });

  it("selects on a click while pinned, and pins that box's own chain of the whole graph on a second", async () => {
    await start(boardFlowState(BRANCH));
    await pinByClicks("c");
    const ids = ["a", "b", "c", "d", "e"];
    expect(marksOf(ids)).toBe(
      "a:lit b:lit c:lit,selected,pinned d:hidden e:hidden",
    );
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    expect(marksOf(ids)).toBe(
      "a:lit,selected b:lit c:lit,pinned d:hidden e:hidden",
    );
    expect(laidOut).toHaveLength(2);
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    await waitFor(() => expect(boxOf("e")).not.toBeNull());
    expect(marksOf(ids)).toBe(
      "a:lit,selected,pinned b:lit c:lit d:hidden e:lit",
    );
    expect(
      (laidOut[laidOut.length - 1].graph as PackedLevelGraph).width,
    ).toHaveLength(4);
  });

  it("drops the pin for a pick from outside off the pinned chain, and never replaces the caller's pick", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const told: (string | null)[] = [];
    const flow = boardFlowState(BOARD);
    const { rerender } = render(<Pinning flow={flow} told={told} />);
    await screen.findAllByRole("button", { name: "Card a" });
    await pinByClicks("b");
    expect(told).toEqual(["b"]);
    // On the chain: selected, and the pin stays.
    rerender(<Pinning flow={flow} told={told} given="a" />);
    await waitFor(() =>
      expect(marksOf(["a", "b", "c", "d"])).toBe(
        "a:lit,selected b:lit,pinned c:lit d:hidden",
      ),
    );
    // Off it: the pin goes, so the pick is drawn.
    rerender(<Pinning flow={flow} told={told} given="d" />);
    await waitFor(() => expect(boxOf("d")).not.toBeNull());
    expect(marksOf(["a", "b", "c", "d"])).toBe(
      "a:dim b:dim c:dim d:lit,selected",
    );
    expect(strip()).toBeNull();
    expect(told).toEqual(["b"]);
  });

  it("pins on P and unpins on Esc, and the keys stay on the box", async () => {
    await start();
    const a = boxOf("a") as HTMLElement;
    act(() => a.focus());
    fireEvent.keyDown(a, { key: "p" });
    await waitFor(() => expect(boxOf("d")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(boxOf("a")));
    fireEvent.keyDown(document.activeElement as HTMLElement, {
      key: "Escape",
    });
    await waitFor(() => expect(boxOf("d")).not.toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(boxOf("a")));
    expect(document.activeElement).not.toBe(document.body);
  });

  it("brings no old box into view when the drawing comes back after a gap, so typing elsewhere keeps its keys", async () => {
    const flow = boardFlowState(BOARD);
    const { rerender } = await start(flow);
    const a = boxOf("a") as HTMLElement;
    act(() => a.focus());
    fireEvent.keyDown(a, { key: "p" });
    await waitFor(() => expect(boxOf("d")).toBeNull());
    fireEvent.keyDown(document.activeElement as HTMLElement, {
      key: "Escape",
    });
    await waitFor(() => expect(boxOf("d")).not.toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(boxOf("a")));
    const search = document.createElement("input");
    document.body.append(search);
    try {
      // A search that matches nothing takes the drawing away, then one that
      // matches brings it back while the person types.
      rerender(<Pinning flow={{ state: "empty", words: "No cards match." }} />);
      expect(boxOf("a")).toBeNull();
      act(() => search.focus());
      rerender(<Pinning flow={flow} />);
      await waitFor(() => expect(boxOf("a")).not.toBeNull());
      await act(async () => {});
      expect(document.activeElement).toBe(search);
    } finally {
      search.remove();
    }
  });

  it("gives a box the keys after a pin only when they are in the pane, at the pin and when its drawing comes", async () => {
    const search = document.createElement("input");
    document.body.append(search);
    try {
      const cases: [string, () => void][] = [
        [
          "pinned by P, then the keys went elsewhere before the drawing came",
          () => {
            const b = boxOf("b") as HTMLElement;
            act(() => b.focus());
            fireEvent.keyDown(b, { key: "p" });
            search.focus();
          },
        ],
        [
          "pinned by P, then a click on a blank part of the page before the drawing came",
          () => {
            const b = boxOf("b") as HTMLElement;
            act(() => b.focus());
            fireEvent.keyDown(b, { key: "p" });
            // A click on the page's blank part leaves the keys on the body.
            fireEvent.pointerDown(document.body);
            act(() => b.blur());
          },
        ],
        [
          "pinned by clicks while the keys were on the page, not in the pane",
          () => {
            act(() => search.focus());
            act(() => search.blur());
            fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
            fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
          },
        ],
      ];
      for (const [name, pin] of cases) {
        await start();
        pin();
        await waitFor(() => expect(boxOf("d"), name).toBeNull());
        await act(async () => {});
        expect(document.activeElement, name).not.toBe(boxOf("b"));
        cleanup();
        laidOut.length = 0;
      }
    } finally {
      search.remove();
    }
  });

  it("gives no box the keys after a double click goes in", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const opened = document.createElement("input");
    document.body.append(opened);
    try {
      render(
        <div style={{ width: 1200, height: 800 }}>
          <FlowPane
            flow={boardFlowState(BOARD)}
            words={BOARD_WORDS}
            label="Board flow"
            direction={DEFAULT_FLOW_DIRECTION}
            onDirectionChange={() => {}}
            // The card's view takes the keys, as a page that opens it would.
            onOpen={() => opened.focus()}
          />
        </div>,
      );
      await screen.findAllByRole("button", { name: "Card a" });
      const b = boxOf("b") as HTMLElement;
      act(() => b.focus());
      fireEvent.click(b, { detail: 1 });
      fireEvent.click(b, { detail: 1 });
      fireEvent.click(b, { detail: 2 });
      fireEvent.doubleClick(b, { detail: 2 });
      await waitFor(() => expect(boxOf("d")).not.toBeNull());
      await act(async () => {});
      expect(document.activeElement).toBe(opened);
    } finally {
      opened.remove();
    }
  });

  it("draws the whole graph as unpinned while the chain's layout failed, and a click off the chain drops the pin", async () => {
    await start();
    failing.why = "the worker stopped";
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    await waitFor(() =>
      expect(status().textContent).toBe(
        "Could not lay out the cards: Error: the worker stopped — the last drawing stays shown.",
      ),
    );
    const ids = ["a", "b", "c", "d"];
    expect(marksOf(ids)).toBe("a:lit b:lit,selected,pinned c:lit d:dim");
    fireEvent.click(boxOf("d") as HTMLElement, { detail: 1 });
    await act(async () => {});
    expect(marksOf(ids)).toBe("a:dim b:dim c:dim d:lit,selected");
    expect(strip()).toBeNull();
    expect(status().textContent).toBe("4 cards · 2 ties");
  });

  it("goes in by a double click while pinned with no new layout, and keeps the camera where the person moved it", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const opened: string[] = [];
    const { container } = render(
      <Pinning flow={boardFlowState(BRANCH)} opened={opened} />,
    );
    await screen.findAllByRole("button", { name: "Card a" });
    await pinByClicks("c");
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      container.querySelector<HTMLElement>(".flow-world")?.style.transform ??
      "";
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    const home = world();
    fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
    const panned = world();
    expect(panned).not.toBe(home);
    const asked = laidOut.length;
    // The double click: its first click pins a for a moment, then it goes in
    // and puts the pin on c back.
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 1 });
    fireEvent.click(boxOf("a") as HTMLElement, { detail: 2 });
    fireEvent.doubleClick(boxOf("a") as HTMLElement, { detail: 2 });
    await act(async () => {});
    expect(opened).toEqual(["a"]);
    // a's chain was asked for, and never drawn; c's chain is not laid out again.
    expect(laidOut).toHaveLength(asked + 1);
    expect(boxOf("e")).toBeNull();
    expect(world()).toBe(panned);
    expect(marksOf(["a", "b", "c", "d", "e"])).toBe(
      "a:lit,selected b:lit c:lit,pinned d:hidden e:hidden",
    );
    expect(strip()?.textContent).toContain("Pinned: Card c");
    expect(status().textContent).toBe(
      "3 cards · 2 ties 2 cards are outside the pinned chain and hidden.",
    );
  });

  it("draws a chain pinned again with no new layout", async () => {
    await start(boardFlowState(BRANCH));
    await pinByClicks("b");
    await pinByClicks("a");
    expect(boxOf("e")).not.toBeNull();
    const asked = laidOut.length;
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    await act(async () => {});
    expect(boxOf("e")).toBeNull();
    expect(marksOf(["a", "b", "c", "d", "e"])).toBe(
      "a:lit b:lit,selected,pinned c:lit d:hidden e:hidden",
    );
    expect(laidOut).toHaveLength(asked);
  });

  it("says a pinned box with no ties has none, while other cards have ties", async () => {
    await start();
    await pinByClicks("d");
    expect(status().textContent).toBe(
      "1 card · 0 ties This card has no ties. 3 cards are outside the pinned chain and hidden.",
    );
  });

  it("says in the surface's help that a pin shows only its chain", async () => {
    await start();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const help =
      document.getElementById(surface.getAttribute("aria-describedby") ?? "")
        ?.textContent ?? "";
    expect(help).toContain(
      "While pinned, only the pinned box's chain is shown.",
    );
  });
});

describe("FlowPane's room", () => {
  function Rooming({ flow, room }: { flow: FlowState; room: string | null }) {
    return (
      <div style={{ width: 1200, height: 800 }}>
        <FlowPane
          flow={flow}
          words={BOARD_WORDS}
          label="Board flow"
          direction={DEFAULT_FLOW_DIRECTION}
          onDirectionChange={() => {}}
          onOpen={() => {}}
          room={room}
        />
      </div>
    );
  }

  it("brings the selected box into view when the room opens while a reveal waits for a box the drawing lacks", async () => {
    vi.stubGlobal("ResizeObserver", observerOf(1200));
    const flow = boardFlowState(BOARD);
    const view = render(<Rooming flow={flow} room={null} />);
    await screen.findAllByRole("button", { name: "Card a" });
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    fireEvent.click(boxOf("b") as HTMLElement, { detail: 1 });
    await waitFor(() =>
      expect(boxOf("b")?.hasAttribute("data-pinned")).toBe(true),
    );
    // The drawing goes and comes back with no size yet, so the camera waits.
    const sized: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly callback: ResizeObserverCallback) {}
        observe(target: Element) {
          sized.push(() =>
            this.callback(
              [
                {
                  target,
                  contentRect: { width: 1200, height: 800 },
                } as unknown as ResizeObserverEntry,
              ],
              this as unknown as ResizeObserver,
            ),
          );
        }
        unobserve() {}
        disconnect() {}
      },
    );
    view.rerender(
      <Rooming
        flow={{ state: "empty", words: "No cards match." }}
        room={null}
      />,
    );
    view.rerender(<Rooming flow={flow} room={null} />);
    // Asked while the camera waits; then b leaves the graph before it is set.
    fireEvent.click(
      await screen.findByRole("button", { name: "Show pinned box Card b" }),
    );
    const without = boardFlowState({
      ...BOARD,
      cards: ["a", "c", "d"].map(card),
      edges: [],
    });
    view.rerender(<Rooming flow={without} room={null} />);
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toMatch(/^3 cards/),
    );
    act(() => {
      for (const size of sized) size();
    });
    await waitFor(() => expect(boxOf("c")).not.toBeNull());
    fireEvent.click(boxOf("c") as HTMLElement, { detail: 1 });
    expect(boxOf("c")?.hasAttribute("data-selected")).toBe(true);
    const surface = screen.getByRole("region", { name: "Board flow" });
    for (let i = 0; i < 40; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowRight", shiftKey: true });
    const world = () =>
      document.querySelector<HTMLElement>(".flow-world")?.style.transform ?? "";
    const panned = world();
    view.rerender(<Rooming flow={without} room="side" />);
    expect(world()).not.toBe(panned);
  });
});
