/**
 * What lights the dot on the phone's Board item (DL-556 item 3, DL-612): how
 * many cards hold a question or a comment this reader has not seen, as each
 * such card wears a bubble on the board (`seen.ts`). The item shows a dot
 * while this is above zero, never the number.
 *
 * Going to the board clears the dot, and only the dot: each card keeps
 * its own bubble until it is opened, since that bubble says WHICH card is
 * new. What the board showed while the reader was on it stays cleared; a
 * question or comment that arrives later counts again. Held for this session
 * only, so a relaunch shows what is still unseen.
 */

import { sharedBoardReader } from "@/lib/boardReader";
import type { KanbanBoard } from "@/lib/hylla";
import { onPairingEnd } from "@/lib/remote/linkStatus";
import {
  useEffect,
  useLayoutEffect,
  useState,
  useSyncExternalStore,
} from "react";
import { countCommentsOnce, openOn, useSeenQuestions } from "./seen";

let cleared: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function clearedNow(): ReadonlySet<string> {
  return cleared;
}

// The ids cleared were the paired computer's board's; they go with the pairing.
onPairingEnd(() => {
  if (cleared.size === 0) return;
  cleared = new Set();
  for (const fn of listeners) fn();
});

/** The ids on the board that are new to this reader. */
function unseenIds(
  board: KanbanBoard,
  seen: ReadonlySet<string>,
): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const card of [...board.cards, ...board.free_cards]) {
    const ids = openOn(card).filter((id) => !seen.has(id));
    if (ids.length > 0) out.set(card.id, ids);
  }
  return out;
}

/** Cards holding something unseen that the count has not been cleared of. */
export function boardNewsCount(
  board: KanbanBoard | null,
  seen: ReadonlySet<string>,
  clearedIds: ReadonlySet<string>,
): number {
  if (board === null) return 0;
  let count = 0;
  for (const ids of unseenIds(board, seen).values()) {
    if (ids.some((id) => !clearedIds.has(id))) count += 1;
  }
  return count;
}

/** Clears the count of everything on `board` that is new now. */
export function clearBoardNews(
  board: KanbanBoard,
  seen: ReadonlySet<string>,
): void {
  const now = [...unseenIds(board, seen).values()].flat();
  if (now.every((id) => cleared.has(id))) return;
  cleared = new Set([...cleared, ...now]);
  for (const fn of listeners) fn();
}

/**
 * The Board item's count, kept current while `enabled`.
 *
 * @param onBoard the board is the screen shown now: nothing new counts, and
 *   everything it shows is cleared
 */
export function useBoardNews(enabled: boolean, onBoard: boolean): number {
  const [read, setRead] = useState<{
    board: KanbanBoard;
    stale: boolean;
  } | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const reader = sharedBoardReader();
    // At the desktop's declared cadence, the one every board view keeps.
    return reader.watch((s) =>
      setRead((was) => {
        if (s.board === null) return null;
        if (was?.board === s.board && was.stale === s.stale) return was;
        return { board: s.board, stale: s.stale };
      }),
    );
  }, [enabled]);
  const board = read?.board ?? null;
  const seen = useSeenQuestions();
  const clearedIds = useSyncExternalStore(subscribe, clearedNow);
  // Before paint, so the dot never shows for them: the comments and adds on
  // the board before this device first read it are not news, as the board
  // itself counts them (`countCommentsOnce`).
  useLayoutEffect(() => {
    if (read !== null) countCommentsOnce(read.board, !read.stale);
  }, [read]);
  useEffect(() => {
    if (onBoard && board !== null) clearBoardNews(board, seen);
  }, [onBoard, board, seen]);
  return onBoard ? 0 : boardNewsCount(board, seen, clearedIds);
}
