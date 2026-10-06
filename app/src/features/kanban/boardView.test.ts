import type {
  KanbanBoard,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import {
  BOARD_SORTS,
  type BoardFilter,
  cardAuthors,
  cardMatches,
  compareCards,
  filtersOn,
  isBoardSort,
  isFiltered,
  NO_FILTER,
  viewBoard,
} from "./boardView";

function free(
  id: string,
  over: Partial<KanbanFreeCard> & { created_seq: number },
): KanbanFreeCard {
  return {
    id,
    title: id,
    column: "todo",
    branch: null,
    body: "",
    version: `${id}-v`,
    author: "orchestrator",
    topped_seq: over.created_seq,
    updated_seq: over.created_seq,
    comments: [],
    questions: [],
    outcomes: [],
    ...over,
  };
}

function step(
  id: string,
  over: Partial<KanbanCard> & { created_seq: number },
): KanbanCard {
  return {
    id,
    run_id: "r1",
    step_key: id,
    column: "todo",
    author: "runtime",
    topped_seq: over.created_seq,
    updated_seq: over.created_seq,
    comments: [],
    questions: [],
    outcomes: [],
    ...over,
  };
}

const OPEN = {
  id: "q",
  author: "orchestrator",
  title: "Which?",
  body: "",
  caused_by: null,
  answers: [],
};

const FILE = {
  attachment_id: "a",
  file_name: "shot.png",
  size: 1,
  sha256: "0",
  media_type: "image/png",
  author: "orchestrator",
};

function board(
  free_cards: KanbanFreeCard[],
  cards: KanbanCard[] = [],
): KanbanBoard {
  return {
    columns: [
      { name: "todo", position: 0 },
      { name: "done", position: 1 },
    ],
    runs: [],
    cards,
    free_cards,
  };
}

const ids = (cards: { id: string }[]) => cards.map((c) => c.id);

describe("sorts", () => {
  // Id order a < b < c < d; written c, a, d, b; changed last: c, then a.
  const cards = [
    free("a", { created_seq: 20, updated_seq: 50, title: "beta 10" }),
    free("b", { created_seq: 40, title: "Alpha" }),
    free("c", { created_seq: 10, updated_seq: 60, title: "beta 9" }),
    free("d", { created_seq: 30, title: "alpha" }),
  ];

  it("newest first by the write that made each card, never by id", () => {
    expect(ids([...cards].sort(compareCards("newest")))).toEqual([
      "b",
      "d",
      "a",
      "c",
    ]);
  });

  it("oldest first is exactly the reverse", () => {
    expect(ids([...cards].sort(compareCards("oldest")))).toEqual([
      "c",
      "a",
      "d",
      "b",
    ]);
  });

  it("an escalated card is on top under newest first, and where it was created under oldest first", () => {
    const escalated = [
      free("old", { created_seq: 10, topped_seq: 90 }),
      free("mid", { created_seq: 20 }),
      free("new", { created_seq: 30 }),
    ];
    expect(ids([...escalated].sort(compareCards("newest")))).toEqual([
      "old",
      "new",
      "mid",
    ]);
    expect(ids([...escalated].sort(compareCards("oldest")))).toEqual([
      "old",
      "mid",
      "new",
    ]);
  });

  it("recently updated by the latest change, then newest", () => {
    expect(ids([...cards].sort(compareCards("updated")))).toEqual([
      "c",
      "a",
      "b",
      "d",
    ]);
  });

  it("title A–Z ignores case and reads numbers as numbers; equal titles go newest first", () => {
    expect(ids([...cards].sort(compareCards("title")))).toEqual([
      "b",
      "d",
      "c",
      "a",
    ]);
  });

  it("every sort gives one order whatever order the read came in", () => {
    const twins = [
      free("y", { created_seq: 5 }),
      free("x", { created_seq: 5 }),
    ];
    for (const sort of BOARD_SORTS) {
      const once = ids([...twins].sort(compareCards(sort)));
      const again = ids([...twins].reverse().sort(compareCards(sort)));
      expect(again, sort).toEqual(once);
    }
  });

  it("knows its own names and nothing else", () => {
    expect(BOARD_SORTS.every(isBoardSort)).toBe(true);
    for (const v of ["", "Newest", "created", 1, null, undefined])
      expect(isBoardSort(v), String(v)).toBe(false);
  });
});

describe("filters", () => {
  const f = (over: Partial<BoardFilter>): BoardFilter => ({
    ...NO_FILTER,
    ...over,
  });

  it("the search box narrows to what the board search found, by id, and matches no text itself", () => {
    const card = free("k", {
      created_seq: 1,
      title: "Release name",
      body: "Fjord or Lagom?",
    });
    // Words that are on the card match nothing here: only the board search
    // decides what matches.
    expect(cardMatches(card, f({ text: "release" }), new Set())).toBe(false);
    expect(cardMatches(card, f({ text: "absent" }), new Set(["k"]))).toBe(true);
    // No answer yet narrows nothing.
    expect(cardMatches(card, f({ text: "release" }), null)).toBe(true);
  });

  it("a step is narrowed by its id like a board card", () => {
    const card = step("build-docs", { created_seq: 1 });
    expect(
      cardMatches(card, f({ text: "docs" }), new Set(["build-docs"])),
    ).toBe(true);
    expect(cardMatches(card, f({ text: "docs" }), new Set(["other"]))).toBe(
      false,
    );
  });

  it("what the search found still passes every other filter", () => {
    const card = free("k", { created_seq: 1, column: "done" });
    const found = new Set(["k"]);
    expect(cardMatches(card, f({ text: "x", column: "todo" }), found)).toBe(
      false,
    );
    expect(cardMatches(card, f({ text: "x", column: "done" }), found)).toBe(
      true,
    );
  });

  it("waiting on you means a question nobody answered", () => {
    const answered = {
      ...OPEN,
      answers: [{ id: "a", author: "d", body: "y" }],
    };
    const on = f({ waiting: true });
    expect(
      cardMatches(free("o", { created_seq: 1, questions: [OPEN] }), on),
    ).toBe(true);
    expect(
      cardMatches(free("s", { created_seq: 1, questions: [answered] }), on),
    ).toBe(false);
  });

  it("has files counts a file anywhere on the card's thread", () => {
    const on = f({ files: true });
    expect(cardMatches(free("n", { created_seq: 1 }), on)).toBe(false);
    expect(
      cardMatches(
        free("q", {
          created_seq: 1,
          questions: [{ ...OPEN, attachments: [FILE] }],
        }),
        on,
      ),
    ).toBe(true);
  });

  it("column and author match exactly", () => {
    const card = free("k", {
      created_seq: 1,
      column: "done",
      author: "developer",
    });
    expect(cardMatches(card, f({ column: "done" }))).toBe(true);
    expect(cardMatches(card, f({ column: "todo" }))).toBe(false);
    expect(cardMatches(card, f({ author: "developer" }))).toBe(true);
    expect(cardMatches(card, f({ author: "Developer" }))).toBe(false);
  });

  it("counts what is on; the search box is not a filter but does narrow", () => {
    expect(filtersOn(NO_FILTER)).toBe(0);
    expect(isFiltered(NO_FILTER)).toBe(false);
    expect(filtersOn(f({ text: "x" }))).toBe(0);
    expect(isFiltered(f({ text: "x" }))).toBe(true);
    expect(isFiltered(f({ text: "  " }))).toBe(false);
    expect(
      filtersOn(f({ column: "todo", author: "a", waiting: true, files: true })),
    ).toBe(4);
  });
});

describe("viewBoard", () => {
  const b = board(
    [
      free("old", { created_seq: 1, questions: [OPEN] }),
      free("new", { created_seq: 9 }),
    ],
    [
      step("s-old", { created_seq: 2 }),
      step("s-new", { created_seq: 8, questions: [OPEN] }),
      step("other-run", { created_seq: 5, run_id: "r2" }),
    ],
  );

  it("sorts both lists and counts the run's steps and every board card", () => {
    const v = viewBoard(b, "r1", "newest", NO_FILTER);
    expect(ids(v.board.free_cards)).toEqual(["new", "old"]);
    expect(ids(v.board.cards)).toEqual(["s-new", "s-old"]);
    expect([v.shown, v.total]).toEqual([4, 4]);
  });

  it("counts what matches out of what there is", () => {
    const v = viewBoard(b, "r1", "newest", { ...NO_FILTER, waiting: true });
    expect(ids(v.board.free_cards)).toEqual(["old"]);
    expect(ids(v.board.cards)).toEqual(["s-new"]);
    expect([v.shown, v.total]).toEqual([2, 4]);
  });

  it("with no run shows board cards only", () => {
    const v = viewBoard(b, null, "oldest", NO_FILTER);
    expect(v.board.cards).toEqual([]);
    expect([v.shown, v.total]).toEqual([2, 2]);
  });

  it("an empty result says zero, not nothing", () => {
    const v = viewBoard(
      b,
      "r1",
      "newest",
      { ...NO_FILTER, text: "absent" },
      new Set(),
    );
    expect([v.shown, v.total]).toEqual([0, 4]);
  });

  it("best match orders by the board search's rank, and what it did not rank goes last", () => {
    const v = viewBoard(
      b,
      null,
      "best",
      { ...NO_FILTER, text: "words" },
      null,
      new Map([
        ["old", 0],
        ["new", 1],
      ]),
    );
    expect(ids(v.board.free_cards)).toEqual(["old", "new"]);
    const flipped = viewBoard(
      b,
      null,
      "best",
      { ...NO_FILTER, text: "words" },
      null,
      new Map([["new", 0]]),
    );
    expect(ids(flipped.board.free_cards)).toEqual(["new", "old"]);
  });

  it("narrows both lists to what the board search found", () => {
    const v = viewBoard(
      b,
      "r1",
      "newest",
      { ...NO_FILTER, text: "words" },
      new Set(["old", "s-new"]),
    );
    expect(ids(v.board.free_cards)).toEqual(["old"]);
    expect(ids(v.board.cards)).toEqual(["s-new"]);
    expect([v.shown, v.total]).toEqual([2, 4]);
  });

  it("leaves the read untouched", () => {
    viewBoard(b, "r1", "oldest", { ...NO_FILTER, waiting: true });
    expect(ids(b.free_cards)).toEqual(["old", "new"]);
    expect(b.cards).toHaveLength(3);
  });

  it("names the authors there are to see, A–Z, once each", () => {
    const withAuthors = board(
      [
        free("1", { created_seq: 1, author: "orchestrator" }),
        free("2", { created_seq: 2, author: "developer" }),
        free("3", { created_seq: 3, author: "orchestrator" }),
      ],
      [step("s", { created_seq: 4, author: "runtime", run_id: "r2" })],
    );
    expect(cardAuthors(withAuthors, "r1")).toEqual([
      "developer",
      "orchestrator",
    ]);
    expect(cardAuthors(withAuthors, "r2")).toEqual([
      "developer",
      "orchestrator",
      "runtime",
    ]);
  });
});
