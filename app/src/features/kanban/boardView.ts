/**
 * The board as the reader asked to see it: one sort for every column, and a
 * filter over what the board read carries. Pure, so the order and the counts
 * are tested without a screen.
 *
 * Age is the `work.db` write that made a card (`created_seq`); "newest first"
 * goes by the write that last put it on top (`topped_seq`), its creation or
 * the latest escalation on it. Card ids are random, so the read's own id
 * order says nothing about age.
 */

import type {
  KanbanBoard,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla/types";
import { attachmentCount, isBoardCard } from "./board";

export const BOARD_SORTS = ["newest", "oldest", "updated", "title"] as const;
export type BoardSort = (typeof BOARD_SORTS)[number];

export const DEFAULT_SORT: BoardSort = "newest";

/** The words each sort is offered by. */
export const SORT_LABEL: Readonly<Record<BoardSort, string>> = {
  newest: "Newest first",
  oldest: "Oldest first",
  updated: "Recently updated",
  title: "Title A–Z",
};

export function isBoardSort(value: unknown): value is BoardSort {
  return (
    typeof value === "string" &&
    (BOARD_SORTS as readonly string[]).includes(value)
  );
}

/**
 * A sort the board can show: a saved one, or "best", which orders by how
 * well each card matched the search. "Best" is offered only while a search
 * is on and is never saved, because it means nothing without one.
 */
export type ShownSort = BoardSort | "best";

/** The words "best" is offered by. */
export const BEST_LABEL = "Best match";

export function sortLabel(sort: ShownSort): string {
  return sort === "best" ? BEST_LABEL : SORT_LABEL[sort];
}

/** What the reader narrowed the board to. `null` and `false` narrow nothing. */
export interface BoardFilter {
  /**
   * What the search box holds. The board search (the MCP's own) finds the
   * cards that match it; the board shows only those.
   */
  text: string;
  /** One declared column, by id. */
  column: string | null;
  /** Cards this person created. */
  author: string | null;
  /** Cards with a question nobody has answered. */
  waiting: boolean;
  /** Cards with a file on them or on their thread. */
  files: boolean;
}

export const NO_FILTER: Readonly<BoardFilter> = {
  text: "",
  column: null,
  author: null,
  waiting: false,
  files: false,
};

/** How many of the filters under "Filters" are on. The search box is not one. */
export function filtersOn(filter: BoardFilter): number {
  return (
    (filter.column === null ? 0 : 1) +
    (filter.author === null ? 0 : 1) +
    (filter.waiting ? 1 : 0) +
    (filter.files ? 1 : 0)
  );
}

/** True when anything narrows the board, the search box included. */
export function isFiltered(filter: BoardFilter): boolean {
  return filter.text.trim() !== "" || filtersOn(filter) > 0;
}

type AnyCard = KanbanCard | KanbanFreeCard;

/** The words a card is known by: a board card's title, a step's key. */
export function cardName(card: AnyCard): string {
  return isBoardCard(card) ? card.title : card.step_key;
}

export function openQuestions(card: AnyCard): number {
  return card.questions.filter((q) => q.answers.length === 0).length;
}

/**
 * Whether `card` passes every part of `filter`. `found` is the ids the board
 * search answered for `filter.text`; `null` while there is no answer to
 * narrow by, so the search box never matches text on its own.
 */
export function cardMatches(
  card: AnyCard,
  filter: BoardFilter,
  found: ReadonlySet<string> | null = null,
): boolean {
  if (filter.column !== null && card.column !== filter.column) return false;
  if (filter.author !== null && card.author !== filter.author) return false;
  if (filter.waiting && openQuestions(card) === 0) return false;
  if (filter.files && attachmentCount(card) === 0) return false;
  return found === null || found.has(card.id);
}

const byTitle = new Intl.Collator(undefined, {
  sensitivity: "base",
  numeric: true,
});

/** By id, so equal cards keep one order across reads. */
function byId(a: AnyCard, b: AnyCard): number {
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/** Created first, then by id. */
function oldestFirst(a: AnyCard, b: AnyCard): number {
  return a.created_seq - b.created_seq || byId(a, b);
}

/** The one put on top last first, then the newer, then by id. */
function newestFirst(a: AnyCard, b: AnyCard): number {
  return (
    b.topped_seq - a.topped_seq || b.created_seq - a.created_seq || byId(a, b)
  );
}

/**
 * The order `sort` puts two cards in. Every sort ends on a total order.
 * `rank` is each found card's place in the board search's answer, best
 * first; "best" puts a card it does not hold after every card it does.
 */
export function compareCards(
  sort: ShownSort,
  rank: ReadonlyMap<string, number> | null = null,
): (a: AnyCard, b: AnyCard) => number {
  switch (sort) {
    case "best": {
      const place = (c: AnyCard) => rank?.get(c.id) ?? Number.POSITIVE_INFINITY;
      return (a, b) => place(a) - place(b) || newestFirst(a, b);
    }
    case "newest":
      return newestFirst;
    case "oldest":
      return oldestFirst;
    case "updated":
      return (a, b) => b.updated_seq - a.updated_seq || newestFirst(a, b);
    case "title":
      return (a, b) =>
        byTitle.compare(cardName(a), cardName(b)) || newestFirst(a, b);
  }
}

/** {@link viewBoard}'s result. */
export interface BoardView {
  /** The board with only the matching cards, each list in sort order. */
  board: KanbanBoard;
  /** Cards that match. */
  shown: number;
  /** Cards there are to see: every board card, and the shown run's steps. */
  total: number;
}

/**
 * The cards `filter` and the board search's `found` let through, in `sort`
 * order, for the run `runId` (`null` for board cards only). The columns are
 * untouched: which to show is the caller's, and a card in an undeclared
 * column must still be refused from the whole board, never hidden by a filter.
 */
export function viewBoard(
  board: KanbanBoard,
  runId: string | null,
  sort: ShownSort,
  filter: BoardFilter,
  found: ReadonlySet<string> | null = null,
  rank: ReadonlyMap<string, number> | null = null,
): BoardView {
  const order = compareCards(sort, rank);
  const steps = board.cards.filter((c) => c.run_id === runId);
  const cards = steps.filter((c) => cardMatches(c, filter, found)).sort(order);
  const free_cards = board.free_cards
    .filter((c) => cardMatches(c, filter, found))
    .sort(order);
  return {
    board: { ...board, cards, free_cards },
    shown: cards.length + free_cards.length,
    total: steps.length + board.free_cards.length,
  };
}

/** Everyone who created a card there is to see, A–Z. */
export function cardAuthors(
  board: KanbanBoard,
  runId: string | null,
): string[] {
  const names = new Set<string>();
  for (const c of board.free_cards) names.add(c.author);
  for (const c of board.cards) if (c.run_id === runId) names.add(c.author);
  return [...names].sort(byTitle.compare);
}
