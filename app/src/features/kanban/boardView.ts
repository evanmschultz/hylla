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
import { cardUnreceived } from "./recipients";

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

/** What the reader narrowed the board to. `null` and `false` narrow nothing. */
export interface BoardFilter {
  /** Words that must all appear in a card's title or text. */
  text: string;
  /** One declared column, by id. */
  column: string | null;
  /** Cards this person created. */
  author: string | null;
  /** Cards with a question nobody has answered. */
  waiting: boolean;
  /** Cards with a file on them or on their thread. */
  files: boolean;
  /**
   * Cards where something was sent and one of its recipients has not said
   * it was received (DL-439 item 7).
   */
  unreceived: boolean;
}

export const NO_FILTER: Readonly<BoardFilter> = {
  text: "",
  column: null,
  author: null,
  waiting: false,
  files: false,
  unreceived: false,
};

/** How many of the filters under "Filters" are on. The search box is not one. */
export function filtersOn(filter: BoardFilter): number {
  return (
    (filter.column === null ? 0 : 1) +
    (filter.author === null ? 0 : 1) +
    (filter.waiting ? 1 : 0) +
    (filter.files ? 1 : 0) +
    (filter.unreceived ? 1 : 0)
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

function searchWords(text: string): string[] {
  return text.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
}

/** Whether `card` passes every part of `filter`. */
export function cardMatches(card: AnyCard, filter: BoardFilter): boolean {
  if (filter.column !== null && card.column !== filter.column) return false;
  if (filter.author !== null && card.author !== filter.author) return false;
  if (filter.waiting && openQuestions(card) === 0) return false;
  if (filter.files && attachmentCount(card) === 0) return false;
  if (filter.unreceived && !cardUnreceived(card)) return false;
  const words = searchWords(filter.text);
  if (words.length === 0) return true;
  const text = (
    isBoardCard(card) ? `${card.title}\n${card.body}` : card.step_key
  ).toLocaleLowerCase();
  return words.every((w) => text.includes(w));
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

/** The order `sort` puts two cards in. Every sort ends on a total order. */
export function compareCards(
  sort: BoardSort,
): (a: AnyCard, b: AnyCard) => number {
  switch (sort) {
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
 * The cards `filter` lets through, in `sort` order, for the run `runId`
 * (`null` for board cards only). The columns are untouched: which to show is
 * the caller's, and a card in an undeclared column must still be refused from
 * the whole board, never hidden by a filter.
 */
export function viewBoard(
  board: KanbanBoard,
  runId: string | null,
  sort: BoardSort,
  filter: BoardFilter,
): BoardView {
  const order = compareCards(sort);
  const steps = board.cards.filter((c) => c.run_id === runId);
  const cards = steps.filter((c) => cardMatches(c, filter)).sort(order);
  const free_cards = board.free_cards
    .filter((c) => cardMatches(c, filter))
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
