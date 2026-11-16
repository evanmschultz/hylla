import type { KanbanBoard } from "@/lib/hylla";
import { useState } from "react";
import { isBoardCard } from "./board";
import type { CardGoneAs } from "./cardGoneWords";
import { type DetailCard, lostThread } from "./KanbanCardDetail";

const NO_READS: ReadonlyMap<string, DetailCard | null> = new Map();

/**
 * What card `id` says of its thread: why its last read failed, and whether
 * it still waits for its latest version. Null `id` says nothing: no card is
 * open, or the link is down or removed, which is said for the whole board.
 */
export function openThreadNotice(
  failures: ReadonlyMap<string, string>,
  waits: ReadonlySet<string>,
  id: string | null,
): { threadFailed: string | null; threadWaiting: boolean } {
  if (id === null) return { threadFailed: null, threadWaiting: false };
  return {
    threadFailed: failures.get(id) ?? null,
    threadWaiting: waits.has(id),
  };
}

/**
 * The card open as `openCardId`, whether it has left the board, and what the
 * read of it off the board (`offBoard`, by id) found: archived, deleted, or
 * not known yet.
 */
export function useOpenCard(
  openCardId: string | null,
  board: KanbanBoard | null,
  offBoard: ReadonlyMap<string, DetailCard | null> = NO_READS,
): {
  openCard: DetailCard | null;
  openCardGone: boolean;
  openCardGoneAs: CardGoneAs;
} {
  const read: DetailCard | null =
    openCardId === null || board === null
      ? null
      : (board.cards.find((c) => c.id === openCardId) ??
        board.free_cards.find((c) => c.id === openCardId) ??
        null);
  // A card the person has open never closes because the board changed under
  // it: archived or deleted by someone else, it leaves the board and stays on
  // screen as it last was, with what was typed into it. Only the person
  // closes it.
  const [lastOpen, setLastOpen] = useState<DetailCard | null>(null);
  // A read that holds the card with less of its thread was taken while the
  // card was being deleted (`lostThread`). Shown, it would take the answer
  // box and its text off the screen, and be the card kept once it is gone.
  const onBoard =
    read !== null && lastOpen?.id === read.id && lostThread(lastOpen, read)
      ? lastOpen
      : read;
  // Off the board the card is still read, so what it shows is what the
  // desktop holds; a read with less of its thread is the card being deleted.
  const off =
    read === null && openCardId !== null ? offBoard.get(openCardId) : undefined;
  const offShown =
    off != null && lastOpen?.id === off.id && !lostThread(lastOpen, off)
      ? off
      : null;
  const latest = onBoard ?? offShown;
  // Kept in step while rendering, so no frame shows the card missing.
  if (openCardId === null) {
    if (lastOpen !== null) setLastOpen(null);
  } else if (latest !== null && latest !== lastOpen) setLastOpen(latest);
  const kept = lastOpen?.id === openCardId ? lastOpen : null;
  const openCard = latest ?? kept;
  const openCardGone = board !== null && onBoard === null && kept !== null;
  // A read with less of its thread may be the card being deleted, so only
  // one shown says archived.
  const openCardGoneAs: CardGoneAs = !openCardGone
    ? "unknown"
    : off === null
      ? "deleted"
      : offShown !== null && isBoardCard(offShown) && offShown.archived === true
        ? "archived"
        : "unknown";
  return { openCard, openCardGone, openCardGoneAs };
}
