/**
 * The board as the page shows it, from the app's one board reader: it polls
 * the board's mark and reads the board again only when the mark moved. A
 * rejected read keeps the last board and surfaces the error, cleared by the
 * next success. `refresh` reads now, for a caller that just changed the graph,
 * and says when that read has landed.
 */

import {
  type BoardReadState,
  boardReaderFor,
  sharedBoardReader,
} from "@/lib/boardReader";
import type { HyllaClient } from "@/lib/hylla";
import { useCallback, useEffect, useState } from "react";
import { POLL_INTERVAL_MS } from "./useWorkflowEvents";

export interface KanbanBoardState extends BoardReadState {
  /** Settles once a read begun after the call landed; `true` if it read. */
  refresh: () => Promise<boolean>;
}

/**
 * @param client a seam of the caller's own (tests); without one, the app's
 *   shared reader, which the desktop's notices read through too.
 * @param intervalMs how often the mark is polled.
 */
export function useKanbanBoard(
  client?: HyllaClient,
  intervalMs: number = POLL_INTERVAL_MS,
): KanbanBoardState {
  const [reader] = useState(() =>
    client === undefined ? sharedBoardReader() : boardReaderFor(client),
  );
  const [state, setState] = useState<BoardReadState>(() => reader.current);

  useEffect(() => reader.watch(setState, intervalMs), [reader, intervalMs]);

  const refresh = useCallback(() => reader.refresh(), [reader]);
  return { ...state, refresh };
}
