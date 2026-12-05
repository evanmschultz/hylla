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
  BoardMatchReason,
  KanbanBoard,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla/types";
import {
  attachmentCount,
  isBoardCard,
  type LaidOutColumn,
  layoutBoard,
  onBoardFace,
} from "./board";
import { cardUnreceived } from "./recipients";

export const BOARD_SORTS = [
  "board",
  "newest",
  "oldest",
  "updated",
  "title",
] as const;
export type BoardSort = (typeof BOARD_SORTS)[number];

/**
 * The board's own order is the default: the latest activity on top, and a
 * card the person dragged where they put it until its next activity. The
 * order is the desktop's, so every
 * screen shows the same one.
 */
export const DEFAULT_SORT: BoardSort = "board";

/** The words each sort is offered by. */
export const SORT_LABEL: Readonly<Record<BoardSort, string>> = {
  board: "Your order",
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
   * What the search box holds. A card whose name or text holds the words
   * shows at once; the board search (the MCP's own) then adds the cards it
   * finds only in a thread or by meaning.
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
  /**
   * Cards where something was sent and one of its recipients has not said
   * it was received.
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

/**
 * The words of `text` as the board search compares them: runs of letters
 * and digits, lowercased, with accents taken off.
 */
export function searchWords(text: string): string[] {
  return text
    .normalize("NFD")
    .replace(/\p{M}+/gu, "")
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
}

/**
 * What the search box asks, by the board search's own rule: a query of one
 * word, while nothing follows it, is the start of a word; every word of a
 * longer query is whole.
 */
export interface AskedWords {
  whole: readonly string[];
  /** The one word asked while it is still being typed; `null` once it ends. */
  prefix: string | null;
}

export function askedWords(text: string): AskedWords {
  const words = searchWords(text);
  const typing =
    words.length === 1 && /[\p{L}\p{N}]$/u.test(text.normalize("NFC"));
  const prefix = typing ? (words.pop() ?? null) : null;
  return { whole: words, prefix };
}

function asksNothing(asked: AskedWords): boolean {
  return asked.whole.length === 0 && asked.prefix === null;
}

/** Whether a card's own name and text hold every word asked. */
export function textMatches(card: AnyCard, asked: AskedWords): boolean {
  const held = new Set(
    searchWords(
      isBoardCard(card) ? `${card.title}\n${card.body}` : card.step_key,
    ),
  );
  const { prefix } = asked;
  return (
    asked.whole.every((w) => held.has(w)) &&
    (prefix === null || [...held].some((w) => w.startsWith(prefix)))
  );
}

/** What the board search answered for the words now in the box. */
export interface SearchAnswer {
  /** Each card it found, by id, at its place in the answer, best first. */
  rank: ReadonlyMap<string, number>;
  /** Why each card it found matched, best reason first. */
  reasons: ReadonlyMap<string, readonly BoardMatchReason[]>;
}

/**
 * Whether `card` passes every part of `filter`. With words in the box, a
 * card passes when its name or text holds them, at once, or when the board
 * search's `answer` found it anywhere else; `null` while there is no answer
 * for these words yet.
 */
export function cardMatches(
  card: AnyCard,
  filter: BoardFilter,
  answer: SearchAnswer | null = null,
  asked: AskedWords = askedWords(filter.text),
): boolean {
  if (filter.column !== null && card.column !== filter.column) return false;
  if (filter.author !== null && card.author !== filter.author) return false;
  if (filter.waiting && openQuestions(card) === 0) return false;
  if (filter.files && attachmentCount(card) === 0) return false;
  if (filter.unreceived && !cardUnreceived(card)) return false;
  if (asksNothing(asked)) return true;
  return textMatches(card, asked) || (answer?.rank.has(card.id) ?? false);
}

/** Where a card the board search added matched: the words it is marked with. */
export const MATCH_MARK = {
  comment: "In a comment",
  question: "In a question",
  answer: "In an answer",
  outcome: "In an outcome",
  attachment: "In a file name",
  meaning: "By meaning",
} as const;
export type MatchMark = keyof typeof MATCH_MARK;

/**
 * The mark for a card shown only because the board search found it: where
 * its best reason outside the card's own text matched. `null` for a card its
 * own text already shows.
 */
export function matchMark(
  card: AnyCard,
  asked: AskedWords,
  reasons: readonly BoardMatchReason[] | undefined,
): MatchMark | null {
  if (reasons === undefined || textMatches(card, asked)) return null;
  for (const reason of reasons) {
    if (reason.via === "vector") return "meaning";
    switch (reason.field) {
      case "comment":
      case "question":
      case "answer":
      case "outcome":
      case "attachment":
        return reason.field;
      case "title":
      case "body":
      case "step_key":
        break;
    }
  }
  return null;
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

/** The latest change first, then the newer, then by id. */
function latestFirst(a: AnyCard, b: AnyCard): number {
  return b.updated_seq - a.updated_seq || newestFirst(a, b);
}

/** A card's place in its column as the desktop keeps it; none goes last. */
function place(card: AnyCard): number {
  return card.position ?? Number.POSITIVE_INFINITY;
}

function isPinned(card: AnyCard): boolean {
  return "pinned" in card && card.pinned === true;
}

/**
 * The order `sort` puts two cards in. Every sort ends on a total order.
 * `rank` is each found card's place in the board search's answer, best
 * first; "best" puts a card it does not hold after every card it does.
 *
 * Pinned cards come first in every sort, the latest change first among them:
 * pinning keeps a card on top and nowhere else.
 */
export function compareCards(
  sort: ShownSort,
  rank: ReadonlyMap<string, number> | null = null,
): (a: AnyCard, b: AnyCard) => number {
  const order = unpinnedOrder(sort, rank);
  return (a, b) => {
    const pinA = isPinned(a);
    const pinB = isPinned(b);
    if (pinA !== pinB) return pinA ? -1 : 1;
    return pinA ? latestFirst(a, b) : order(a, b);
  };
}

function unpinnedOrder(
  sort: ShownSort,
  rank: ReadonlyMap<string, number> | null,
): (a: AnyCard, b: AnyCard) => number {
  switch (sort) {
    case "board":
      return (a, b) => {
        const at = place(a) - place(b);
        // Two cards with no place compare as equal infinities, not NaN.
        return (Number.isNaN(at) ? 0 : at) || latestFirst(a, b);
      };
    case "best": {
      const place = (c: AnyCard) => rank?.get(c.id) ?? Number.POSITIVE_INFINITY;
      return (a, b) => place(a) - place(b) || newestFirst(a, b);
    }
    case "newest":
      return newestFirst;
    case "oldest":
      return oldestFirst;
    case "updated":
      return latestFirst;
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
  /**
   * Cards there are to see: the shown run's steps, and every board card under
   * no other; while words are in the search box, every sub-card too, since
   * the search reaches them.
   */
  total: number;
  /** Each shown card the board search added, by id, with where it matched. */
  marks: ReadonlyMap<string, MatchMark>;
  /**
   * Each sub-card the search shows, by id, with the title of the card it sits
   * directly under; `null` when this read does not hold that card.
   */
  within: ReadonlyMap<string, string | null>;
}

/**
 * The cards `filter` and the board search's `answer` let through, in `sort`
 * order, for the run `runId` (`null` for board cards only). The columns are
 * untouched: which to show is the caller's, and a card in an undeclared
 * column must still be refused from the whole board, never hidden by a filter.
 */
export function viewBoard(
  board: KanbanBoard,
  runId: string | null,
  sort: ShownSort,
  filter: BoardFilter,
  answer: SearchAnswer | null = null,
): BoardView {
  const order = compareCards(sort, answer?.rank ?? null);
  const asked = askedWords(filter.text);
  const passes = (c: AnyCard) => cardMatches(c, filter, answer, asked);
  const steps = board.cards.filter((c) => c.run_id === runId);
  const cards = steps.filter(passes).sort(order);
  // A sub-card is not on the board's face ({@link onBoardFace}) until words
  // are in the search box: then one that matches shows in its column at any
  // depth, under every other filter the same way (developer, card "Board UI
  // Fixes", 2026-11-12). Counted only while the search can show it.
  const searched = !asksNothing(asked);
  const faced = searched
    ? board.free_cards
    : board.free_cards.filter(onBoardFace);
  const free_cards = faced.filter(passes).sort(order);
  const marks = new Map<string, MatchMark>();
  if (answer !== null && searched) {
    for (const c of [...cards, ...free_cards]) {
      const mark = matchMark(c, asked, answer.reasons.get(c.id));
      if (mark !== null) marks.set(c.id, mark);
    }
  }
  const within = new Map<string, string | null>();
  const subs = free_cards.filter((c) => !onBoardFace(c));
  if (subs.length > 0) {
    const titles = new Map(
      [...board.free_cards, ...(board.archived_cards ?? [])].map((c) => [
        c.id,
        c.title,
      ]),
    );
    for (const c of subs) {
      within.set(c.id, titles.get(c.parent as string) ?? null);
    }
  }
  return {
    board: { ...board, cards, free_cards },
    shown: cards.length + free_cards.length,
    total: steps.length + faced.length,
    marks,
    within,
  };
}

/** A column as the board draws it, with how many cards it shows. */
export interface ShownColumn extends LaidOutColumn {
  count: number;
}

/**
 * The columns the board draws, each with the cards it shows: the declared
 * columns not hidden, or only `onlyColumn`, holding the cards of `shown`
 * ({@link viewBoard}) for the run `runId`. A sub-card is drawn on a column
 * only as a search result named in `within`; otherwise it shows only in its
 * parent's opened card ({@link onBoardFace}).
 */
export function columnsShown(
  shown: KanbanBoard,
  runId: string | null,
  onlyColumn: string | null,
  within: ReadonlyMap<string, string | null> | undefined,
): ShownColumn[] {
  return layoutBoard(shown, runId)
    .columns.filter((c) => onlyColumn === null || c.name === onlyColumn)
    .map((c) => {
      const boardCards = c.boardCards.filter(
        (card) => onBoardFace(card) || within?.has(card.id) === true,
      );
      return { ...c, count: c.cards.length + boardCards.length, boardCards };
    });
}

/** The id of every card the columns draw. */
export function shownCardIds(columns: readonly ShownColumn[]): Set<string> {
  const ids = new Set<string>();
  for (const c of columns) {
    for (const card of c.cards) ids.add(card.id);
    for (const card of c.boardCards) ids.add(card.id);
  }
  return ids;
}

/**
 * Everyone who created a card there is to see, A–Z. A sub-card is there to
 * see only while `text`, the search box, holds words, as in {@link viewBoard}.
 */
export function cardAuthors(
  board: KanbanBoard,
  runId: string | null,
  text = "",
): string[] {
  const searched = !asksNothing(askedWords(text));
  const names = new Set<string>();
  for (const c of board.free_cards)
    if (searched || onBoardFace(c)) names.add(c.author);
  for (const c of board.cards) if (c.run_id === runId) names.add(c.author);
  return [...names].sort(byTitle.compare);
}
