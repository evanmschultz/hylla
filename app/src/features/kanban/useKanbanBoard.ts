/**
 * The board as the page shows it, from the app's one board reader: it polls
 * the board's mark at the desktop's declared cadence and reads what changed
 * only when the mark moved. A rejected read keeps the last board and surfaces
 * the error, cleared by the next success. `refresh` reads now, for a caller
 * that just changed the graph, and says when that read has landed; `hold`
 * keeps one card's whole thread read while it is open.
 */

import {
  type BoardReadState,
  boardReaderFor,
  sharedBoardReader,
} from "@/lib/boardReader";
import type { HyllaClient } from "@/lib/hylla";
import { useCallback, useEffect, useState } from "react";

export interface KanbanBoardState extends BoardReadState {
  /** Settles once a read begun after the call landed; `true` if it read. */
  refresh: () => Promise<boolean>;
  /** Reads card `id`'s whole thread, and keeps it read; returns the release. */
  hold: (id: string) => () => void;
  /** Reads held card `id`'s whole thread again now, as a person asked. */
  readThread: (id: string) => void;
}

/**
 * @param client a seam of the caller's own (tests); without one, the app's
 *   shared reader, which the desktop's notices read through too.
 * @param intervalMs how often the mark is polled; absent follows the
 *   desktop's `board.sync` declaration.
 */
export function useKanbanBoard(
  client?: HyllaClient,
  intervalMs?: number,
): KanbanBoardState {
  const [reader] = useState(() =>
    client === undefined ? sharedBoardReader() : boardReaderFor(client),
  );
  const [state, setState] = useState<BoardReadState>(() => reader.current);

  useEffect(() => reader.watch(setState, intervalMs), [reader, intervalMs]);

  const refresh = useCallback(() => reader.refresh(), [reader]);
  const hold = useCallback((id: string) => reader.hold(id), [reader]);
  const readThread = useCallback(
    (id: string) => reader.readThread(id),
    [reader],
  );
  return { ...state, refresh, hold, readThread };
}
