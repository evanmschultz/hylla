import type { KanbanBoard } from "@/lib/hylla";
import { useState } from "react";
import { type DetailCard, lostThread } from "./KanbanCardDetail";

/** The card open as `openCardId`, and whether it has left the board. */
export function useOpenCard(
  openCardId: string | null,
  board: KanbanBoard | null,
): { openCard: DetailCard | null; openCardGone: boolean } {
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
  // Kept in step while rendering, so no frame shows the card missing.
  if (openCardId === null) {
    if (lastOpen !== null) setLastOpen(null);
  } else if (onBoard !== null && onBoard !== lastOpen) setLastOpen(onBoard);
  const kept = lastOpen?.id === openCardId ? lastOpen : null;
  const openCard = onBoard ?? kept;
  const openCardGone = board !== null && onBoard === null && kept !== null;
  return { openCard, openCardGone };
}
