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

  it("search needs every word, in the title or the text, in any case", () => {
    const card = free("k", {
      created_seq: 1,
      title: "Release name",
      body: "Fjord or Lagom?",
    });
    expect(cardMatches(card, f({ text: "  release  " }))).toBe(true);
    expect(cardMatches(card, f({ text: "LAGOM release" }))).toBe(true);
    expect(cardMatches(card, f({ text: "release Hylla" }))).toBe(false);
    expect(cardMatches(card, f({ text: "   " }))).toBe(true);
  });

  it("a step is searched by its key", () => {
    const card = step("build-docs", { created_seq: 1 });
    expect(cardMatches(card, f({ text: "docs" }))).toBe(true);
    expect(cardMatches(card, f({ text: "release" }))).toBe(false);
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

  it("not yet received means something went to someone who has not said they read it", () => {
    const on = f({ unreceived: true });
    const at = "2026-10-07T12:00:00Z";
    const got = (to: string, stage: "delivered" | "received") => ({
      to,
      stage,
      at,
    });
    // Nothing sent, or sent before recipients were kept: nothing to wait on.
    expect(cardMatches(free("n", { created_seq: 1 }), on)).toBe(false);
    const comment = (receipts: ReturnType<typeof got>[]) =>
      free("c", {
        created_seq: 1,
        comments: [
          { id: "c1", author: "developer", body: "b", to: ["lead"], receipts },
        ],
      });
    expect(cardMatches(comment([]), on)).toBe(true);
    // Delivered is not received: the recipient has not said it read it.
    expect(cardMatches(comment([got("lead", "delivered")]), on)).toBe(true);
    expect(
      cardMatches(
        comment([got("lead", "delivered"), got("lead", "received")]),
        on,
      ),
    ).toBe(false);
    // A receipt from someone else does not count for the one it was sent to.
    expect(cardMatches(comment([got("other", "received")]), on)).toBe(true);
    // The card itself, a question and a reply each count.
    expect(cardMatches(free("k", { created_seq: 1, to: ["lead"] }), on)).toBe(
      true,
    );
    expect(
      cardMatches(
        free("q", {
          created_seq: 1,
          questions: [
            {
              ...OPEN,
              answers: [{ id: "a", author: "d", body: "y", to: ["lead"] }],
            },
          ],
        }),
        on,
      ),
    ).toBe(true);
    expect(filtersOn(on)).toBe(1);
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
    const v = viewBoard(b, "r1", "newest", { ...NO_FILTER, text: "absent" });
    expect([v.shown, v.total]).toEqual([0, 4]);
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
