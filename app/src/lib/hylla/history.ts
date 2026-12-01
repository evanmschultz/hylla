/**
 * One shape for a card's history wherever the card comes from. A desktop
 * built before the history was kept apart sends its board-change lines in
 * `comments`, and a board copy saved on the phone before then keeps them
 * there too. Every card that reaches the app passes through
 * {@link historyApart}, so no reader of `comments` ever meets one: the thread,
 * its counts, the unread marks and the recipients changes all read the same
 * shape whatever the age of the sender or of the saved copy.
 */

import type {
  KanbanArchivedPage,
  KanbanBoard,
  KanbanBoardChanges,
  KanbanCard,
  KanbanCardRead,
  KanbanEntry,
  KanbanFreeCard,
} from "./types";

/**
 * Whether `entry` is a line the board wrote for a change to its card. A
 * desktop that sends no kind still sends the change it records.
 */
export function isBoardChange(entry: KanbanEntry): boolean {
  return (
    entry.kind === "board_change" ||
    (entry.kind === undefined && entry.change != null)
  );
}

/**
 * `card` with every board-change line in its comments moved to its history,
 * in the order written, none twice. The same object when there is none, so a
 * card that did not change is not drawn again. A card sent with no comment
 * list holds no line to move: this runs on what a sender gave, before any
 * reader has checked it.
 */
export function historyApart<T extends KanbanCard | KanbanFreeCard>(
  card: T,
): T {
  const sent: KanbanEntry[] | undefined = card.comments;
  if (!Array.isArray(sent) || !sent.some(isBoardChange)) return card;
  const comments: KanbanEntry[] = [];
  const moved: KanbanEntry[] = [];
  for (const entry of card.comments)
    (isBoardChange(entry) ? moved : comments).push(entry);
  const held = card.history ?? [];
  const known = new Set(held.map((e) => e.id));
  const added = moved.filter((e) => !known.has(e.id));
  return { ...card, comments, history: inOrder([...held, ...added]) };
}

/**
 * `lines` oldest first by when each was written, when every one says so;
 * otherwise as given. A stable sort keeps lines written at the same moment
 * in the order they came.
 */
function inOrder(lines: KanbanEntry[]): KanbanEntry[] {
  const at = lines.map((e) =>
    e.sent_at == null ? Number.NaN : Date.parse(e.sent_at),
  );
  if (at.some(Number.isNaN)) return lines;
  return lines
    .map((line, i) => ({ line, at: at[i] }))
    .sort((a, b) => a.at - b.at)
    .map(({ line }) => line);
}

function cardsApart<T extends KanbanCard | KanbanFreeCard>(cards: T[]): T[] {
  return cards.map(historyApart);
}

/** A whole board read with every card's history apart. */
export function boardApart(board: KanbanBoard): KanbanBoard {
  return {
    ...board,
    cards: cardsApart(board.cards),
    free_cards: cardsApart(board.free_cards),
    ...(board.archived_cards === undefined
      ? {}
      : { archived_cards: cardsApart(board.archived_cards) }),
  };
}

/** A whole card read with its history apart. */
export function cardReadApart(read: KanbanCardRead): KanbanCardRead {
  return {
    ...read,
    card: read.card === null ? null : historyApart(read.card),
    free_card: read.free_card === null ? null : historyApart(read.free_card),
  };
}

/** The board's changes with every card's history apart. */
export function changesApart(changes: KanbanBoardChanges): KanbanBoardChanges {
  return {
    ...changes,
    cards: cardsApart(changes.cards),
    free_cards: cardsApart(changes.free_cards),
  };
}

/** A page of the Archived lane with every card's history apart. */
export function archivedApart(page: KanbanArchivedPage): KanbanArchivedPage {
  return { ...page, cards: cardsApart(page.cards) };
}
