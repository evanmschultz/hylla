// @vitest-environment jsdom
/**
 * A column draws only the cards in or near view, and more as the reader
 * scrolls (card speed-1-window-the-board-2026-11-12). The real board holds
 * about 3,500 cards; drawing every one made the board slow. The bound is a
 * count of what is drawn, never a time.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NO_FILTER, viewBoard } from "./boardView";
import { KanbanBoardView } from "./KanbanBoardView";

/** Cards per column, uneven, one column of 800: 3,500 in all. */
const SPREAD: [string, number][] = [
  ["backlog", 800],
  ["ready", 600],
  ["running", 500],
  ["blocked", 400],
  ["done", 700],
  ["waiting", 300],
  ["deferred", 200],
];

/** The most card tiles the first draw of the whole board may hold. */
const TILE_BUDGET = 300;
/** The tiles a column draws at first. */
const PAGE = 30;
/** The most tiles a reveal, a planned key move or a followed move may add. */
const BOUND = 60;

function card(i: number, column: string): KanbanFreeCard {
  const id = `k${i}`;
  return {
    id,
    title: `Title ${id}`,
    column,
    branch: null,
    body: "",
    version: `${id}-v1`,
    author: "orch",
    created_seq: i + 1,
    topped_seq: i + 1,
    updated_seq: i + 1,
    comments: [],
    questions: [],
    outcomes: [],
  };
}

function bigBoard(): KanbanBoard {
  const cards: KanbanFreeCard[] = [];
  for (const [column, n] of SPREAD) {
    for (let j = 0; j < n; j++) cards.push(card(cards.length, column));
  }
  return {
    columns: SPREAD.map(([name], position) => ({
      name,
      position,
      order: cards.filter((c) => c.column === name).map((c) => c.id),
    })),
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/** An IntersectionObserver the test drives: each one watched is kept. */
class Watch {
  static all: Watch[] = [];
  targets: Element[] = [];
  constructor(
    readonly callback: IntersectionObserverCallback,
    readonly options?: IntersectionObserverInit,
  ) {
    Watch.all.push(this);
  }
  observe(el: Element): void {
    this.targets.push(el);
  }
  unobserve(): void {}
  disconnect(): void {
    this.targets = [];
  }
  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }
}

/** A box at `top` and `bottom`, as an engine reports one. */
function box(top: number, bottom: number): DOMRect {
  return {
    left: 0,
    right: 200,
    width: 200,
    top,
    bottom,
    height: bottom - top,
    x: 0,
    y: top,
    toJSON: () => ({}),
  } as DOMRect;
}

/**
 * Says part of the column's watched region came into view: its band
 * (`data-window-more`, the last drawn tiles) or its room (`data-window-room`,
 * the blank space below the drawn end), seen down to `seen`.
 */
function nearEnd(
  column: Element,
  part: "more" | "room" = "more",
  seen: DOMRect = box(0, 0),
): void {
  const mark = column.querySelector(`[data-window-${part}]`);
  expect(mark).not.toBeNull();
  const watch = Watch.all.find((w) => w.targets.includes(mark as Element));
  expect(watch).toBeDefined();
  act(() =>
    watch?.callback(
      [
        {
          target: mark as Element,
          isIntersecting: true,
          intersectionRect: seen,
        } as IntersectionObserverEntry,
      ],
      watch as unknown as IntersectionObserver,
    ),
  );
}

const tiles = (root: ParentNode) =>
  root.querySelectorAll("[data-board-card-id]").length;

function column(name: string): Element {
  return document.querySelector(`section[data-column="${name}"]`) as Element;
}

beforeEach(() => {
  Watch.all = [];
  vi.stubGlobal("IntersectionObserver", Watch);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("KanbanBoardView draws a window of each column", () => {
  it("draws a bounded number of tiles for a board of 3,500 cards", () => {
    const view = render(
      <KanbanBoardView
        board={bigBoard()}
        runId={null}
        onOpenCard={() => {}}
        onMoveCard={async () => "moved" as const}
      />,
    );
    const elements = view.container.querySelectorAll("*").length;
    console.info(
      `window: ${tiles(view.container)} tiles, ${elements} elements for 3,500 cards`,
    );
    expect(tiles(view.container)).toBeLessThan(TILE_BUDGET);
    // Each column still counts every card it holds.
    for (const [name, n] of SPREAD) {
      expect(view.getByTestId(`kanban-count-${name}`).textContent).toBe(
        String(n),
      );
    }
  });

  it("draws more of a column as its end comes near", () => {
    render(<KanbanBoardView board={bigBoard()} runId={null} />);
    const before = tiles(column("backlog"));
    nearEnd(column("backlog"));
    const after = tiles(column("backlog"));
    expect(after).toBeGreaterThan(before);
    // Only that column grows.
    expect(tiles(column("ready"))).toBe(before);
    // And again, from the new end.
    nearEnd(column("backlog"));
    expect(tiles(column("backlog"))).toBeGreaterThan(after);
  });

  it("watches a band from the lead before the drawn end to the drawn end, and none in a column drawn whole", () => {
    render(<KanbanBoardView board={cutBoard()} runId={null} />);
    const band = column("intake").querySelector("[data-window-more]");
    expect(band).not.toBeNull();
    // The band starts at the first of the last ten drawn tiles.
    const after = band?.parentElement?.nextElementSibling;
    const first = after?.matches("[data-board-card-id]")
      ? after
      : after?.querySelector("[data-board-card-id]");
    expect(first?.getAttribute("data-board-card-id")).toBe(
      idsOf("intake")[PAGE - 10],
    );
    // Out of the flow, so it moves nothing; hidden from assistive tech.
    expect(band?.className).toMatch(/\babsolute\b/);
    expect(band?.className).toMatch(/\bpointer-events-none\b/);
    expect(band?.parentElement?.getAttribute("aria-hidden")).toBe("true");
    // Watched as it is cut by whatever scrolls: no margin on the root.
    const watch = Watch.all.find((w) => w.targets.includes(band as Element));
    expect(watch?.options?.rootMargin).toBeUndefined();
    // A column with every card drawn watches nothing.
    expect(column("triage").querySelector("[data-window-more]")).toBeNull();
  });

  it("each time the band is seen draws one page more and watches the new band, until the column is drawn whole", () => {
    render(<KanbanBoardView board={cutBoard()} runId={null} />);
    let band = column("intake").querySelector("[data-window-more]");
    for (const n of [60, 90, 120, 150, 180, 203]) {
      const was = Watch.all.find((w) => w.targets.includes(band as Element));
      nearEnd(column("intake"));
      expect(tiles(column("intake"))).toBe(n);
      // The old watch stops; a band still in view is seen again by a new one.
      expect(was?.targets).toEqual([]);
      const next = column("intake").querySelector("[data-window-more]");
      if (n < 203) {
        expect(next).not.toBe(band);
        expect(Watch.all.some((w) => w.targets.includes(next as Element))).toBe(
          true,
        );
      } else expect(next).toBeNull();
      band = next;
    }
  });

  it("watches the blank space below a cut column's drawn end with a room that moves nothing, and none in a column drawn whole", () => {
    render(<KanbanBoardView board={cutBoard()} runId={null} />);
    const band = column("intake").querySelector("[data-window-more]");
    const room = column("intake").querySelector("[data-window-room]");
    expect(room).not.toBeNull();
    // Last in the list, after every drawn tile, and hidden from assistive tech.
    expect(room?.parentElement?.lastElementChild).toBe(room);
    expect(room?.previousElementSibling?.textContent).toContain(
      `Title ${idsOf("intake")[PAGE - 1]}`,
    );
    expect(room?.getAttribute("aria-hidden")).toBe("true");
    // It grows only into free space, and its margin takes back the gap, so
    // it makes no column taller.
    expect(room?.className).toMatch(/(^|\s)flex-1(\s|$)/);
    expect(room?.className).toMatch(/(^|\s)-mt-2(\s|$)/);
    // Neither is a scroll anchor: anchored to the room, the browser holds the
    // page end in place as the column grows, and the column draws all.
    for (const el of [room, band])
      expect(el?.className).toMatch(/(^|\s)\[overflow-anchor:none\](\s|$)/);
    // One watch sees the band and the room.
    const watch = Watch.all.find((w) => w.targets.includes(band as Element));
    expect(watch?.targets).toEqual([band, room]);
    expect(column("triage").querySelector("[data-window-room]")).toBeNull();
  });

  it("each time the blank space below the drawn end is seen draws more, until the column is drawn whole", () => {
    render(<KanbanBoardView board={cutBoard()} runId={null} />);
    for (const n of [60, 90, 120, 150, 180, 203]) {
      nearEnd(column("intake"), "room");
      expect(tiles(column("intake"))).toBe(n);
      const room = column("intake").querySelector("[data-window-room]");
      if (n < 203)
        expect(Watch.all[Watch.all.length - 1]?.targets).toContain(
          room as Element,
        );
      else expect(room).toBeNull();
    }
  });

  it("pages only the cards a column shows: sub-cards first in its order never leave it empty", () => {
    // 45 cards under no other, then 60 sub-cards, newer, which lead the
    // column's order.
    const cards: KanbanFreeCard[] = [{ ...card(0, "triage"), id: "top" }];
    for (let i = 1; i <= 45; i++) cards.push(card(i, "intake"));
    for (let i = 46; i <= 105; i++)
      cards.push({ ...card(i, "intake"), parent: "top" });
    const b: KanbanBoard = {
      columns: ["intake", "triage"].map((name, position) => ({
        name,
        position,
        order: cards.filter((c) => c.column === name).map((c) => c.id),
      })),
      runs: [],
      cards: [],
      free_cards: cards,
    };
    // Unfiltered, the column's first page would be sub-cards alone.
    const newest = cards
      .filter((c) => c.column === "intake")
      .sort((x, y) => y.topped_seq - x.topped_seq);
    expect(newest.slice(0, 2 * PAGE).every((c) => c.parent === "top")).toBe(
      true,
    );
    render(<KanbanBoardView board={b} runId={null} />);
    // Newest first: the column's own cards, k45 down to k1.
    const shown = cards
      .slice(1, 46)
      .map((c) => c.id)
      .reverse();
    expect(screen.getByTestId("kanban-count-intake").textContent).toBe("45");
    expect(idsOf("intake")).toEqual(shown.slice(0, PAGE));
    nearEnd(column("intake"));
    expect(idsOf("intake")).toEqual(shown);
    // Drawn whole: nothing more is asked for.
    expect(column("intake").querySelector("[data-window-more]")).toBeNull();
    expect(idsOf("triage")).toEqual(["top"]);
  });

  it("pages a search's results after they are found, sub-cards among them", () => {
    // 45 cards under no other and 60 sub-cards, all in Intake. The words
    // match every third card of each kind: 15 and 20.
    const cards: KanbanFreeCard[] = [{ ...card(0, "triage"), id: "top" }];
    for (let i = 1; i <= 45; i++) cards.push(card(i, "intake"));
    for (let i = 46; i <= 105; i++)
      cards.push({ ...card(i, "intake"), parent: "top" });
    for (const c of cards)
      if (Number(c.id.slice(1)) % 3 === 0) c.title = `Heron ${c.id}`;
    const b: KanbanBoard = {
      columns: ["intake", "triage"].map((name, position) => ({
        name,
        position,
        order: cards.filter((c) => c.column === name).map((c) => c.id),
      })),
      runs: [],
      cards: [],
      free_cards: cards,
    };
    const view = viewBoard(b, null, "newest", { ...NO_FILTER, text: "heron" });
    const found = view.board.free_cards.map((c) => c.id);
    expect(found).toHaveLength(35);
    expect(view.shown).toBe(35);
    expect(view.total).toBe(106);
    render(
      <KanbanBoardView
        board={b}
        shown={view.board}
        within={view.within}
        marks={view.marks}
        runId={null}
      />,
    );
    expect(screen.getByTestId("kanban-count-intake").textContent).toBe("35");
    // The first page is of the results, newest first: sub-cards lead.
    expect(idsOf("intake")).toEqual(found.slice(0, PAGE));
    nearEnd(column("intake"));
    expect(idsOf("intake")).toEqual(found);
    expect(column("intake").querySelector("[data-window-more]")).toBeNull();
    expect(idsOf("triage")).toEqual([]);
  });

  it("draws nothing while neither part is in view, and asks once for each drawn end", () => {
    render(<KanbanBoardView board={cutBoard()} runId={null} />);
    const band = column("intake").querySelector("[data-window-more]");
    const room = column("intake").querySelector("[data-window-room]");
    const watch = Watch.all.find((w) => w.targets.includes(band as Element));
    const entry = (target: Element | null, isIntersecting: boolean) =>
      ({
        target,
        isIntersecting,
        intersectionRect: box(0, 0),
      }) as IntersectionObserverEntry;
    const call = (entries: IntersectionObserverEntry[]) =>
      act(() =>
        watch?.callback(entries, watch as unknown as IntersectionObserver),
      );
    call([entry(band, false), entry(room, false)]);
    expect(tiles(column("intake"))).toBe(PAGE);
    // The room comes into view, and a second report before the draw lands
    // asks nothing more.
    call([entry(room, true)]);
    call([entry(band, true)]);
    expect(tiles(column("intake"))).toBe(2 * PAGE);
  });

  it("a view far below the drawn end draws enough to pass it, in steps of at most two pages", () => {
    render(<KanbanBoardView board={cutBoard(800)} runId={null} />);
    // Tiles 100px tall from the list's top; the view ends `below` px under
    // the drawn end.
    const seenBelowEnd = (below: number) => {
      const room =
        column("intake").querySelector<HTMLElement>("[data-window-room]");
      const list = room?.parentElement;
      if (room == null || list == null) throw new Error("no room drawn");
      const end = tiles(column("intake")) * 100;
      list.getBoundingClientRect = () => box(0, 100_000);
      room.getBoundingClientRect = () => box(end, 100_000);
      nearEnd(column("intake"), "room", box(end, end + below));
    };
    // Ten tiles short: those, and a page more.
    seenBelowEnd(1000);
    expect(tiles(column("intake"))).toBe(PAGE + 10 + PAGE);
    // Hundreds short: two pages a step, and again from the new end.
    seenBelowEnd(50_000);
    expect(tiles(column("intake"))).toBe(70 + 2 * PAGE);
    seenBelowEnd(50_000);
    expect(tiles(column("intake"))).toBe(130 + 2 * PAGE);
    // The drawn end itself in view: a page.
    seenBelowEnd(0);
    expect(tiles(column("intake"))).toBe(190 + PAGE);
  });

  it("keeps the cards in the board's order as it draws more", () => {
    const idsIn = () =>
      [
        ...column("ready").querySelectorAll<HTMLElement>(
          "[data-board-card-id]",
        ),
      ].map((el) => el.dataset.boardCardId);
    // The whole column, as an engine that cannot window draws it. Shown
    // alone: the other 2,900 tiles would cost jsdom most of the test.
    vi.stubGlobal("IntersectionObserver", undefined);
    const whole = render(
      <KanbanBoardView board={bigBoard()} runId={null} onlyColumn="ready" />,
    );
    const order = idsIn();
    expect(order.length).toBe(600);
    whole.unmount();

    vi.stubGlobal("IntersectionObserver", Watch);
    render(<KanbanBoardView board={bigBoard()} runId={null} />);
    nearEnd(column("ready"));
    const ids = idsIn();
    expect(ids.length).toBeLessThan(order.length);
    expect(ids).toEqual(order.slice(0, ids.length));
    // A drop below the drawn cards lands above the first one not drawn.
    expect(column("ready").getAttribute("data-next-card-id")).toBe(
      order[ids.length],
    );
  });

  /**
   * The backlog's cards in the order the board shows them, all drawn. Shown
   * alone: the other columns' tiles would cost jsdom most of the test.
   */
  function backlogOrder(board: KanbanBoard): string[] {
    vi.stubGlobal("IntersectionObserver", undefined);
    const whole = render(
      <KanbanBoardView board={board} runId={null} onlyColumn="backlog" />,
    );
    const order = idsOf("backlog");
    whole.unmount();
    vi.stubGlobal("IntersectionObserver", Watch);
    return order;
  }

  it("draws up to a card it must reach within two pages of the drawn end", () => {
    const board = bigBoard();
    const near = backlogOrder(board)[45];
    render(<KanbanBoardView board={board} runId={null} reveal={near} />);
    expect(
      column("backlog").querySelector(`[data-board-card-id="${near}"]`),
    ).not.toBeNull();
    expect(tiles(column("backlog"))).toBeLessThanOrEqual(PAGE + BOUND);
    // The other columns stay a window.
    expect(tiles(column("ready"))).toBe(PAGE);
  });

  it("does not draw to a card it must reach farther down; the column names it as far", () => {
    const board = bigBoard();
    const order = backlogOrder(board);
    for (const far of [order[799], order[700], order[90]]) {
      const view = render(
        <KanbanBoardView board={board} runId={null} reveal={far} />,
      );
      expect(
        column("backlog").querySelector(`[data-board-card-id="${far}"]`),
      ).toBeNull();
      expect(tiles(column("backlog"))).toBe(PAGE);
      expect(column("backlog").getAttribute("data-far-cards")).toBe(far);
      view.unmount();
    }
  });

  it("a card focused near the drawn end draws more after it", () => {
    render(<KanbanBoardView board={bigBoard()} runId={null} />);
    const shown = [
      ...column("backlog").querySelectorAll<HTMLElement>(
        "[data-board-card-id]",
      ),
    ];
    const before = shown.length;
    act(() => shown[before - 1].focus());
    expect(tiles(column("backlog"))).toBeGreaterThan(before);
    // Focus stays on the card it was on.
    expect(document.activeElement).toBe(shown[before - 1]);
  });

  it("draws the place a drag would drop, below the drawn cards of a cut column", () => {
    const board = cutBoard();
    // The control: every card drawn.
    vi.stubGlobal("IntersectionObserver", undefined);
    const whole = render(
      <KanbanBoardView board={board} runId={null} onMoveCard={vi.fn()} />,
    );
    const order = idsOf("intake");
    whole.unmount();

    vi.stubGlobal("IntersectionObserver", Watch);
    const onMoveCard = vi.fn();
    render(
      <KanbanBoardView board={board} runId={null} onMoveCard={onMoveCard} />,
    );
    layOut();
    const drawn = idsOf("intake");
    expect(drawn.length).toBeLessThan(order.length);
    const dragged = tileOf(drawn[5]);
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    // Just below the last drawn tile: where the next card would be.
    const below = 40 + drawn.length * 50 + 5;
    fireEvent.pointerDown(dragged, {
      ...at,
      clientX: 50,
      clientY: 40 + 5 * 50,
    });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: below - 20 });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: below });
    // The line shows after the last drawn card.
    const line = document.querySelector("[data-drop-line]");
    expect(line).not.toBeNull();
    expect(
      line?.previousElementSibling
        ?.querySelector("[data-board-card-id]")
        ?.getAttribute("data-board-card-id"),
    ).toBe(drawn[drawn.length - 1]);
    fireEvent.pointerUp(window, { ...at, clientX: 60, clientY: below });
    // It lands there: above the first card not drawn, as with all drawn.
    expect(onMoveCard).toHaveBeenCalledTimes(1);
    expect(onMoveCard.mock.calls[0][1]).toEqual({
      column: "intake",
      before: order[drawn.length],
    });
  });

  it("a card dropped below the drawn cards of a cut column is drawn where it lands", async () => {
    const board = cutBoard();
    let settle: (o: "moved") => void = () => {};
    const onMoveCard = vi.fn(
      () =>
        new Promise<"moved">((resolve) => {
          settle = resolve;
        }),
    );
    const view = render(
      <KanbanBoardView board={board} runId={null} onMoveCard={onMoveCard} />,
    );
    layOut();
    const drawn = idsOf("intake");
    const from = "k203";
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    const below = 40 + drawn.length * 50 + 5;
    fireEvent.pointerDown(tileOf(from), { ...at, clientX: 230, clientY: 45 });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: below - 20 });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: below });
    fireEvent.pointerUp(window, { ...at, clientX: 60, clientY: below });
    const next = column("intake").getAttribute("data-next-card-id");
    expect(onMoveCard.mock.calls[0]).toEqual([
      expect.objectContaining({ id: from }),
      { column: "intake", before: next },
    ]);
    // The read after the move: the card sits at the first place not drawn,
    // just above that next card in the column's shown order.
    const above = board.free_cards.find((c) => c.id === next);
    const seq = (above?.topped_seq ?? 0) + 0.5;
    const moved: KanbanBoard = {
      ...board,
      free_cards: board.free_cards.map((c) =>
        c.id === from
          ? { ...c, column: "intake", topped_seq: seq, updated_seq: seq }
          : c,
      ),
    };
    view.rerender(
      <KanbanBoardView board={moved} runId={null} onMoveCard={onMoveCard} />,
    );
    await act(async () => settle("moved"));
    expect(idsOf("intake").indexOf(from)).toBe(drawn.length);
    // Drawn to the card and a lead after it, not to the column's end.
    expect(idsOf("intake").length).toBeLessThan(drawn.length + 20);
  });

  it("a key move landing past the bound names the card as far in a drawn frame, even when its read and its settling come together", async () => {
    vi.useFakeTimers();
    try {
      const board = cutBoard();
      let settle: (o: "moved") => void = () => {};
      const onMoveCard = vi.fn(
        () =>
          new Promise<"moved">((resolve) => {
            settle = resolve;
          }),
      );
      const view = render(
        <KanbanBoardView board={board} runId={null} onMoveCard={onMoveCard} />,
      );
      const from = idsOf("intake")[5];
      // Place 86: the card and its lead are 66 tiles past the 30 drawn.
      for (let i = 0; i < 80; i++) {
        fireEvent.keyDown(tileOf(from), { key: "ArrowDown", altKey: true });
        act(() => vi.advanceTimersByTime(100));
      }
      act(() => vi.advanceTimersByTime(1000));
      expect(onMoveCard).toHaveBeenCalledTimes(1);
      const before = (onMoveCard.mock.calls[0] as unknown[])[1] as {
        before: string;
      };
      const above = board.free_cards.find((c) => c.id === before.before);
      const seq = (above?.topped_seq ?? 0) + 0.5;
      const moved: KanbanBoard = {
        ...board,
        free_cards: board.free_cards.map((c) =>
          c.id === from ? { ...c, topped_seq: seq, updated_seq: seq } : c,
        ),
      };
      const marks: (string | null)[] = [];
      const watch = new MutationObserver((records) => {
        for (const r of records)
          marks.push(
            r.oldValue,
            (r.target as Element).getAttribute("data-far-cards"),
          );
      });
      watch.observe(column("intake"), {
        attributes: true,
        attributeOldValue: true,
        attributeFilter: ["data-far-cards"],
      });
      // The move's read and its settling, in one draw.
      await act(async () => {
        view.rerender(
          <KanbanBoardView
            board={moved}
            runId={null}
            onMoveCard={onMoveCard}
          />,
        );
        settle("moved");
      });
      marks.push(...watch.takeRecords().map((r) => r.oldValue));
      watch.disconnect();
      expect(tileOf(from)).toBeNull();
      expect(marks).toContain(from);
      expect(tiles(column("intake"))).toBe(PAGE);
    } finally {
      vi.useRealTimers();
    }
  });

  it("draws every card where nothing can say what is near", () => {
    vi.unstubAllGlobals();
    vi.stubGlobal("IntersectionObserver", undefined);
    const board = bigBoard();
    const few: KanbanBoard = {
      ...board,
      free_cards: board.free_cards.filter((c) => c.column === "deferred"),
    };
    render(<KanbanBoardView board={few} runId={null} />);
    expect(tiles(column("deferred"))).toBe(200);
  });

  it("keeps each drawn tile and its details button through growth, a new read and a reveal", () => {
    // A control a person is using is never torn away and drawn again.
    const props = {
      runId: null,
      onOpenCard: () => {},
      onMoveCard: async () => "moved" as const,
    };
    const board = cutBoard();
    const read = structuredClone(board);
    const topped = card(999, "intake");
    read.free_cards.push(topped);
    read.columns[0].order = [topped.id, ...(read.columns[0].order ?? [])];
    // The order the next read shows, every card drawn.
    vi.stubGlobal("IntersectionObserver", undefined);
    const whole = render(<KanbanBoardView board={read} runId={null} />);
    const readOrder = idsOf("intake");
    whole.unmount();
    vi.stubGlobal("IntersectionObserver", Watch);

    const view = render(<KanbanBoardView board={board} {...props} />);
    const ids = idsOf("intake");
    // The first tile, the one the band starts at, and the last drawn.
    const kept = [ids[0], ids[PAGE - 10], ids[PAGE - 1]];
    const nodes = () =>
      kept.flatMap((id) => [
        column("intake").querySelector(`[data-board-card-id="${id}"]`),
        column("intake").querySelector(
          `button[aria-controls][aria-label$="card data of Title ${id}"]`,
        ),
      ]);
    // Details a person opened stay open while the board reads again.
    fireEvent.click(
      column("intake").querySelector(
        `button[aria-label="Show card data of Title ${kept[0]}"]`,
      ) as HTMLElement,
    );
    const before = nodes();
    expect(before.every((n) => n !== null)).toBe(true);
    const same = () => {
      for (const [i, n] of nodes().entries()) expect(n).toBe(before[i]);
      expect(before[1]?.getAttribute("aria-expanded")).toBe("true");
    };

    nearEnd(column("intake"));
    expect(tiles(column("intake"))).toBe(2 * PAGE);
    same();

    // The next read: a new object, with a card an agent put on top.
    view.rerender(<KanbanBoardView board={read} {...props} />);
    expect(idsOf("intake")[0]).toBe(topped.id);
    same();

    // A card past the drawn end, within reach: drawn, as one a link opened.
    const revealed = readOrder[80];
    expect(idsOf("intake")).not.toContain(revealed);
    view.rerender(
      <KanbanBoardView board={read} {...props} reveal={revealed} />,
    );
    expect(
      column("intake").querySelector(`[data-board-card-id="${revealed}"]`),
    ).not.toBeNull();
    same();
  });
});

/** One column of `size` cards, cut by the window, and a short one beside it. */
function cutBoard(size = 203): KanbanBoard {
  const cards: KanbanFreeCard[] = [];
  for (let i = 0; i < size; i++) cards.push(card(i, "intake"));
  for (let i = size; i < size + 3; i++) cards.push(card(i, "triage"));
  return {
    columns: ["intake", "triage"].map((name, position) => ({
      name,
      position,
      order: cards.filter((c) => c.column === name).map((c) => c.id),
    })),
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/**
 * An 800-card column, and a short one holding pinned card `p0` on the side
 * `side` of it: a pinned card moved across lands at the long column's end.
 */
function pinnedBeside(side: "before" | "after"): KanbanBoard {
  const cards: KanbanFreeCard[] = [];
  for (let i = 0; i < 800; i++) cards.push(card(i, "intake"));
  cards.push({ ...card(800, "shelf"), id: "p0", pinned: true });
  const names = side === "before" ? ["shelf", "intake"] : ["intake", "shelf"];
  return {
    columns: names.map((name, position) => ({
      name,
      position,
      order: cards.filter((c) => c.column === name).map((c) => c.id),
    })),
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/** The ids of a column's drawn tiles, top to bottom. */
function idsOf(name: string): string[] {
  return [
    ...column(name).querySelectorAll<HTMLElement>("[data-board-card-id]"),
  ].map((el) => el.dataset.boardCardId ?? "");
}

function tileOf(id: string): HTMLElement {
  return document.querySelector(`[data-board-card-id="${id}"]`) as HTMLElement;
}

/** Columns 200px wide side by side, tiles 40px tall every 50px. */
function layOut(): void {
  const rect = (left: number, top: number, w: number, h: number) =>
    ({
      left,
      top,
      right: left + w,
      bottom: top + h,
      width: w,
      height: h,
      x: left,
      y: top,
      toJSON: () => ({}),
    }) as DOMRect;
  const strip = document.querySelector<HTMLElement>("[data-column-strip]");
  if (strip !== null)
    strip.getBoundingClientRect = () => rect(0, 0, 1000, 20000);
  document.querySelectorAll("section[data-column]").forEach((s, i) => {
    (s as HTMLElement).getBoundingClientRect = () =>
      rect(i * 220, 0, 200, 20000);
    s.querySelectorAll("[data-board-card-id]").forEach((c, j) => {
      (c as HTMLElement).getBoundingClientRect = () =>
        rect(i * 220, 40 + j * 50, 200, 40);
    });
  });
}

/** What a run of Alt presses did: the move sent, and where its line showed. */
interface KeyRun {
  moves: unknown[][];
  /** The card the planned line showed above, "end" below all, none: `null`. */
  line: string | null;
}

/** The most tiles the last {@link pressRun} drew at once, in any column. */
let mostDrawn = 0;

/** The most tiles any one column draws now. */
function mostInAColumn(): number {
  return Math.max(
    ...[...document.querySelectorAll("section[data-column]")].map(tiles),
  );
}

/**
 * Presses Alt with `key` `n` times on card `id`, each within one burst, and
 * lets the keys rest. `windowed` false is the control: every card drawn.
 * `scrolled` names the card's column, which the reader scrolls down to it
 * first. `counted` keeps {@link mostDrawn} for the windowed run.
 *
 * A selector query over the whole board costs jsdom milliseconds, more than
 * the board's own work for a press, so the tile is found once and the drawn
 * tiles are counted only where a test reads the count. The tile stays the
 * same element through the burst; were it drawn anew, the presses would reach
 * a detached node and no move would be sent.
 */
function pressRun(
  board: KanbanBoard,
  windowed: boolean,
  id: string,
  key: string,
  n: number,
  scrolled: string | null = null,
  counted = false,
): KeyRun {
  vi.stubGlobal("IntersectionObserver", windowed ? Watch : undefined);
  const onMoveCard = vi.fn();
  const view = render(
    <KanbanBoardView board={board} runId={null} onMoveCard={onMoveCard} />,
  );
  if (windowed && scrolled !== null) {
    while (tileOf(id) === null) nearEnd(column(scrolled));
  }
  // Counted on the windowed run only: the control draws every card.
  const count = () => {
    if (windowed && counted) mostDrawn = Math.max(mostDrawn, mostInAColumn());
  };
  mostDrawn = 0;
  count();
  const tile = tileOf(id);
  for (let i = 0; i < n; i++) {
    fireEvent.keyDown(tile, { key, altKey: true });
    count();
    act(() => vi.advanceTimersByTime(100));
  }
  const drop = document.querySelector("[data-drop-line]");
  const line =
    drop === null
      ? null
      : (drop.nextElementSibling
          ?.querySelector("[data-board-card-id]")
          ?.getAttribute("data-board-card-id") ?? "end");
  act(() => vi.advanceTimersByTime(1000));
  // The move, once sent, draws where it lands: counted too.
  count();
  const moves = onMoveCard.mock.calls.map((c) => c[1]);
  view.unmount();
  return { moves, line };
}

describe("a key move at a cut column goes where it goes with every card drawn", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  /** The column's whole order, as the control draws it. */
  function wholeOrder(board: KanbanBoard): string[] {
    vi.stubGlobal("IntersectionObserver", undefined);
    const view = render(<KanbanBoardView board={board} runId={null} />);
    const order = idsOf("intake");
    view.unmount();
    return order;
  }

  for (const n of [1, 5, 13, 20, 30]) {
    // From the 6th card, and from the 21st, which 13 presses take past the
    // 30 drawn at first.
    for (const start of [5, 20]) {
      it(`${n} Alt+ArrowDown from card ${start} near the top`, () => {
        const board = cutBoard();
        const id = wholeOrder(board)[start];
        const control = pressRun(board, false, id, "ArrowDown", n);
        const windowed = pressRun(board, true, id, "ArrowDown", n);
        expect(control.moves).toHaveLength(1);
        expect(windowed).toEqual(control);
      });
    }

    it(`${n} Alt+ArrowUp from far down`, () => {
      const board = cutBoard();
      const id = wholeOrder(board)[150];
      const control = pressRun(board, false, id, "ArrowUp", n, "intake");
      const windowed = pressRun(board, true, id, "ArrowUp", n, "intake");
      expect(control.moves).toHaveLength(1);
      expect(windowed).toEqual(control);
    });
  }

  it("a burst to the column's true end sends the same move and draws at most a bound more", () => {
    // From the 26th card, the end is 95 places down: past the bound. One
    // press more shows the end holds.
    const board = cutBoard(121);
    const id = wholeOrder(board)[25];
    const control = pressRun(board, false, id, "ArrowDown", 96);
    const windowed = pressRun(board, true, id, "ArrowDown", 96, null, true);
    expect(control.moves).toEqual([{ column: "intake", before: null }]);
    expect(windowed.moves).toEqual(control.moves);
    expect(mostDrawn).toBeLessThanOrEqual(PAGE + BOUND);
  });

  for (const key of ["ArrowLeft", "ArrowRight"]) {
    it(`a pinned card moved by Alt+${key} into a long column sends the same move and draws at most a bound more`, () => {
      const board = pinnedBeside(key === "ArrowLeft" ? "after" : "before");
      const control = pressRun(board, false, "p0", key, 1);
      const windowed = pressRun(board, true, "p0", key, 1, null, true);
      expect(control.moves).toEqual([{ column: "intake", before: null }]);
      expect(windowed.moves).toEqual(control.moves);
      expect(mostDrawn).toBeLessThanOrEqual(PAGE + BOUND);
    });
  }

  it("one Alt+ArrowDown on the last drawn card", () => {
    const board = cutBoard();
    vi.stubGlobal("IntersectionObserver", Watch);
    const view = render(<KanbanBoardView board={board} runId={null} />);
    const drawn = idsOf("intake");
    view.unmount();
    expect(drawn.length).toBeLessThan(203);
    const id = drawn[drawn.length - 1];
    const control = pressRun(board, false, id, "ArrowDown", 1);
    const windowed = pressRun(board, true, id, "ArrowDown", 1);
    expect(control.moves).toHaveLength(1);
    expect(windowed).toEqual(control);
  });
});
