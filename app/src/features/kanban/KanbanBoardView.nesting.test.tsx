// @vitest-environment jsdom

/**
 * Sub-cards on the board's main view (developer, card "Board UI Fixes",
 * 2026-11-12): not drawn on a column, at any width and under any filter. Words
 * in the search box show a matching sub-card at any depth, in its column, with
 * the card it sits under. A card's details say how many sub-cards sit directly
 * under it; the opened card lists them (`KanbanCardDetail.nesting.test.tsx`).
 */

import { judge } from "@/a11y.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import type { BoardMatchReason } from "@/lib/hylla/types";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NO_FILTER, type SearchAnswer, viewBoard } from "./boardView";
import { KanbanBoardView } from "./KanbanBoardView";

beforeEach(stubDraftStorage);
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const card = (
  id: string,
  column: string,
  parent?: string,
  title = `Card ${id}`,
): KanbanFreeCard => ({
  id,
  title,
  column,
  branch: null,
  body: "",
  version: `${id}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(parent === undefined ? {} : { parent }),
});

/** A board; `separate` is the stored view choice, which no longer counts. */
function board(cards: KanbanFreeCard[], separate = false): KanbanBoard {
  return {
    columns: [
      { name: "ready", label: "Ready", position: 0 },
      { name: "doing", label: "Doing", position: 1 },
      { name: "done", label: "Done", position: 2 },
    ],
    runs: [],
    cards: [],
    free_cards: cards,
    sub_cards_separate: separate,
  };
}

/** A parent in Ready, two sub-cards under it, and one under the first of them. */
const FAMILY = (): KanbanFreeCard[] => [
  card("p", "ready"),
  card("c", "done", "p"),
  card("d", "doing", "p"),
  card("g", "doing", "c"),
];

const drawnIds = (): string[] =>
  [...document.querySelectorAll("[data-board-card-id]")].map(
    (e) => e.getAttribute("data-board-card-id") ?? "",
  );

/** The "Sub-cards" value in a card's opened details. */
function subCardsIn(title: string): string | null | undefined {
  fireEvent.click(
    screen.getByRole("button", { name: `Show card data of ${title}` }),
  );
  return document.querySelector("[data-card-data] [data-card-data-sub-cards]")
    ?.textContent;
}

describe("sub-cards on the board's main view", () => {
  it("draws no sub-card on any column, whatever the stored view says", () => {
    for (const separate of [false, true]) {
      const { unmount } = render(
        <KanbanBoardView board={board(FAMILY(), separate)} runId={null} />,
      );
      expect(drawnIds()).toEqual(["p"]);
      expect(document.querySelector("[data-sub-card-row]")).toBeNull();
      expect(screen.queryByRole("list", { name: /Sub-cards of/ })).toBeNull();
      unmount();
    }
  });

  it("counts in each column's header only the cards the column shows", () => {
    render(<KanbanBoardView board={board(FAMILY())} runId={null} />);
    expect(screen.getByTestId("kanban-count-ready").textContent).toBe("1");
    expect(screen.getByTestId("kanban-count-doing").textContent).toBe("0");
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
  });

  it("draws no sub-card while only a filter lets it through, nor when handed one with no search", () => {
    const whole = board(FAMILY());
    // Every card is by this author; with no words, only the parent is drawn.
    const view = viewBoard(whole, null, "board", {
      ...NO_FILTER,
      author: "orchestrator",
    });
    expect(view.shown).toBe(1);
    expect(view.total).toBe(1);
    expect(view.within.size).toBe(0);
    const one = render(
      <KanbanBoardView
        board={whole}
        shown={view.board}
        within={view.within}
        runId={null}
      />,
    );
    expect(drawnIds()).toEqual(["p"]);
    one.unmount();
    render(<KanbanBoardView board={whole} shown={whole} runId={null} />);
    expect(drawnIds()).toEqual(["p"]);
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
  });

  it("says in a card's details how many sub-cards sit directly under it", () => {
    render(<KanbanBoardView board={board(FAMILY())} runId={null} />);
    // "c" and "d" are under "p"; "g" is under "c", not under "p" directly.
    expect(subCardsIn("Card p")).toBe("2");
    const row = document.querySelector("[data-card-data] dl") as HTMLElement;
    expect(row.textContent).toContain("Sub-cards2");
  });

  it("shows no Sub-cards row for a card with none", () => {
    render(
      <KanbanBoardView board={board([card("p", "ready")])} runId={null} />,
    );
    expect(subCardsIn("Card p")).toBeUndefined();
    expect(
      (document.querySelector("[data-card-data] dl") as HTMLElement)
        .textContent,
    ).not.toContain("Sub-cards");
  });

  it("does not count an archived sub-card", () => {
    const b = board([card("p", "ready"), card("c", "done", "p")]);
    b.archived_cards = [{ ...card("old", "done", "p"), archived: true }];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(subCardsIn("Card p")).toBe("1");
  });

  it("draws no sub-card whose parent is archived or not on the board", () => {
    const b = board([card("c", "done", "p"), card("lost", "ready", "gone")]);
    b.archived_cards = [{ ...card("p", "ready"), archived: true }];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(drawnIds()).toEqual([]);
  });

  it("passes axe with sub-cards on the board and a card's details open", async () => {
    const { container } = render(
      <KanbanBoardView
        board={board(FAMILY())}
        runId={null}
        onOpenCard={vi.fn()}
      />,
    );
    await judge(container);
    fireEvent.click(
      screen.getByRole("button", { name: "Show card data of Card p" }),
    );
    await judge(container);
  });
});

/**
 * A parent in Ready; "c" under it (depth 1); "g" under "c" (depth 2); "x"
 * under "g" (depth 3); "d" under the parent, in Doing.
 */
const DEEP = (titles: Record<string, string> = {}): KanbanFreeCard[] =>
  [
    card("p", "ready"),
    card("c", "done", "p"),
    card("g", "doing", "c"),
    card("x", "done", "g"),
    card("d", "doing", "p"),
  ].map((c) => ({ ...c, title: titles[c.id] ?? c.title }));

/** The board search's answer: each id found, best first, by one field. */
function answered(
  found: [string, BoardMatchReason["field"]][],
  word: string,
): SearchAnswer {
  return {
    rank: new Map(found.map(([id], at) => [id, at])),
    reasons: new Map(
      found.map(([id, field]) => [
        id,
        [{ via: "keyword", field, node: `${id}-n`, score: 1, terms: [word] }],
      ]),
    ),
  };
}

/** The view for `text`, drawn as the page draws it. */
function search(
  b: KanbanBoard,
  text: string,
  answer: SearchAnswer | null = null,
  onOpenCard?: () => void,
) {
  const view = viewBoard(b, null, "board", { ...NO_FILTER, text }, answer);
  const drawn = render(
    <KanbanBoardView
      board={b}
      shown={view.board}
      marks={view.marks}
      within={view.within}
      runId={null}
      onOpenCard={onOpenCard}
    />,
  );
  return { view, drawn };
}

/** The "in: …" mark on a card's tile; `null` for none. */
function withinOn(id: string): string | null {
  const tile = document
    .querySelector(`[data-board-card-id="${id}"]`)
    ?.closest("[data-board-card-tile]");
  expect(tile).not.toBeNull();
  return tile?.querySelector("[data-within]")?.textContent ?? null;
}

describe("sub-cards the board's search finds", () => {
  it("draws a sub-card at depth 1 and depth 3 its title matches, in its column, with the card it sits directly under", () => {
    const b = board(DEEP({ c: "Heron nest", x: "Heron chick" }));
    const { view } = search(b, "heron");
    expect(drawnIds().sort()).toEqual(["c", "x"]);
    expect(withinOn("c")).toBe("in: Card p");
    expect(withinOn("x")).toBe("in: Card g");
    // Said in the card's name too, since the mark is drawn only.
    expect(
      screen.getByRole("button", { name: /^Open Heron chick, in: Card g/ }),
    ).toBeTruthy();
    // Both sit in Done; the count says what the column draws.
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("2");
    expect(screen.getByTestId("kanban-count-ready").textContent).toBe("0");
    expect(screen.getByTestId("kanban-count-doing").textContent).toBe("0");
    // The finder's "N of M": every card the search reaches.
    expect(view.shown).toBe(2);
    expect(view.total).toBe(5);
  });

  it("draws a sub-card at depth 1 and depth 3 found in a comment, with both marks", () => {
    const b = board(DEEP());
    const { view } = search(
      b,
      "kingfisher",
      answered(
        [
          ["x", "comment"],
          ["d", "comment"],
        ],
        "kingfisher",
      ),
    );
    expect(drawnIds().sort()).toEqual(["d", "x"]);
    expect(withinOn("d")).toBe("in: Card p");
    expect(withinOn("x")).toBe("in: Card g");
    for (const id of ["d", "x"]) {
      const tile = document
        .querySelector(`[data-board-card-id="${id}"]`)
        ?.closest("[data-board-card-tile]");
      expect(tile?.querySelector('[data-match-mark="comment"]')).not.toBeNull();
    }
    expect(
      screen.getByRole("button", {
        name: /^Open Card x, in: Card g, found in a comment/,
      }),
    ).toBeTruthy();
    expect(view.shown).toBe(2);
    expect(view.total).toBe(5);
  });

  it("finds a sub-card by every field the search reads: question, answer, outcome and file name", () => {
    const b = board(DEEP());
    const fields = ["question", "answer", "outcome", "attachment"] as const;
    const ids = ["c", "g", "x", "d"];
    const { view } = search(
      b,
      "otter",
      answered(
        ids.map((id, i) => [id, fields[i]]),
        "otter",
      ),
    );
    expect(drawnIds().sort()).toEqual(["c", "d", "g", "x"]);
    expect(view.marks.get("c")).toBe("question");
    expect(view.marks.get("g")).toBe("answer");
    expect(view.marks.get("x")).toBe("outcome");
    expect(view.marks.get("d")).toBe("attachment");
    expect(withinOn("g")).toBe("in: Card c");
  });

  it("draws none of it once the words are cleared, and counts only cards under no other", () => {
    const b = board(DEEP({ c: "Heron nest", x: "Heron chick" }));
    const first = search(b, "heron");
    expect(drawnIds()).toHaveLength(2);
    first.drawn.unmount();
    for (const text of ["", "   ", "—"]) {
      const { view, drawn } = search(b, text);
      expect(drawnIds()).toEqual(["p"]);
      expect(document.querySelector("[data-within]")).toBeNull();
      expect(view.within.size).toBe(0);
      expect(view.shown).toBe(1);
      expect(view.total).toBe(1);
      expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
      drawn.unmount();
    }
  });

  it("draws a parent and its sub-card when both match; the parent carries no mark of a place", () => {
    const b = board(DEEP({ p: "Heron colony", c: "Heron nest" }));
    const { view } = search(b, "heron");
    expect(drawnIds().sort()).toEqual(["c", "p"]);
    expect(withinOn("p")).toBeNull();
    expect(withinOn("c")).toBe("in: Heron colony");
    expect(view.shown).toBe(2);
  });

  it("narrows a sub-card by every other filter the same way", () => {
    const b = board(DEEP({ c: "Heron nest", x: "Heron chick" }));
    const view = viewBoard(b, null, "board", {
      ...NO_FILTER,
      text: "heron",
      column: "done",
      author: "someone else",
    });
    expect(view.shown).toBe(0);
    const inDone = viewBoard(b, null, "board", {
      ...NO_FILTER,
      text: "heron",
      column: "done",
    });
    expect(inDone.board.free_cards.map((c) => c.id).sort()).toEqual(["c", "x"]);
  });

  it("keeps an archived sub-card off the columns as it keeps an archived card under no other", () => {
    const b = board(DEEP());
    b.archived_cards = [
      { ...card("old", "done", undefined, "Heron old"), archived: true },
      { ...card("oldsub", "done", "p", "Heron oldsub"), archived: true },
    ];
    b.archived_count = 2;
    // Found by the board search too, as the host's search reaches the lane.
    const { view } = search(
      b,
      "heron",
      answered(
        [
          ["old", "title"],
          ["oldsub", "title"],
        ],
        "heron",
      ),
    );
    expect(drawnIds()).toEqual([]);
    expect(view.shown).toBe(0);
    expect(view.total).toBe(5);
  });

  it("names the card a sub-card sits under when that card is archived, and says so when the read lacks it", () => {
    const b = board([
      card("c", "done", "p", "Heron nest"),
      card("lost", "ready", "gone", "Heron stray"),
    ]);
    b.archived_cards = [
      { ...card("p", "ready", undefined, "Old colony"), archived: true },
    ];
    search(b, "heron");
    expect(withinOn("c")).toBe("in: Old colony");
    expect(withinOn("lost")).toBe("in: another card");
  });

  it("opens a sub-card shown as a result when it is tapped", () => {
    const opened = vi.fn();
    search(board(DEEP({ x: "Heron chick" })), "heron", null, opened);
    fireEvent.click(
      screen.getByRole("button", { name: /^Open Heron chick, in: Card g/ }),
    );
    expect(opened).toHaveBeenCalledWith("x", expect.anything());
  });

  it("keeps the title at the tile's full width and cuts a long place to one line", () => {
    const long = "A parent card with a very long title ".repeat(4);
    search(board(DEEP({ p: long, c: "Heron nest" })), "heron");
    const tile = document
      .querySelector('[data-board-card-id="c"]')
      ?.closest("[data-board-card-tile]") as HTMLElement;
    // The place sits with the face marks, out of the title's button.
    const mark = tile.querySelector("[data-within]") as HTMLElement;
    expect(tile.querySelector("[data-board-card-id]")?.contains(mark)).toBe(
      false,
    );
    expect(mark.className).toMatch(/\bmax-w-full\b/);
    expect(mark.querySelector("span")?.className).toMatch(/\btruncate\b/);
    expect(mark.getAttribute("title")).toBe(`in: ${long}`);
  });

  it("passes axe with sub-cards shown as results", async () => {
    const { drawn } = search(
      board(DEEP({ c: "Heron nest", x: "Heron chick" })),
      "heron",
      answered([["d", "comment"]], "heron"),
      vi.fn(),
    );
    await judge(drawn.container);
  });
});
