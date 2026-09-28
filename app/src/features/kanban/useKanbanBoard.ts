/**
 * Polls the work-graph board DTO. The board is a full read (not a cursor), so
 * each tick replaces it; a rejected poll keeps the last board and surfaces the
 * error, cleared by the next success. `refresh` reads now, for a caller that
 * just changed the graph.
 */

import type { KanbanBoard } from "@/lib/hylla";
import { createHyllaClient, type HyllaClient } from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";
import { POLL_INTERVAL_MS } from "./useWorkflowEvents";

export interface KanbanBoardState {
  board: KanbanBoard | null;
  error: string | null;
  /** Reads finished, landed or not: what a caller waiting on "the next read" counts. */
  reads: number;
  refresh: () => void;
}

export function useKanbanBoard(
  client?: HyllaClient,
  intervalMs: number = POLL_INTERVAL_MS,
): KanbanBoardState {
  const [state, setState] = useState<{
    board: KanbanBoard | null;
    error: string | null;
    reads: number;
  }>({
    board: null,
    error: null,
    reads: 0,
  });
  const clientRef = useRef<HyllaClient | null>(null);
  if (clientRef.current === null)
    clientRef.current = client ?? createHyllaClient();
  const seam = clientRef.current;
  const pollRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    let live = true;
    // One fetch at a time: a slow read must not stack overlapping requests. A
    // request arriving mid-read is kept, since that read may predate the change
    // the caller wants to see.
    let inFlight = false;
    let again = false;
    const poll = async (): Promise<void> => {
      if (inFlight) {
        again = true;
        return;
      }
      inFlight = true;
      try {
        const board = await seam.kanbanBoard();
        if (live)
          setState((prev) => ({ board, error: null, reads: prev.reads + 1 }));
      } catch (err) {
        if (live)
          setState((prev) => ({
            board: prev.board,
            error: err instanceof Error ? err.message : String(err),
            reads: prev.reads + 1,
          }));
      } finally {
        inFlight = false;
        if (again && live) {
          again = false;
          void poll();
        }
      }
    };
    pollRef.current = () => void poll();
    void poll();
    const timer = setInterval(() => void poll(), intervalMs);
    return () => {
      live = false;
      pollRef.current = null;
      clearInterval(timer);
    };
  }, [seam, intervalMs]);

  const refresh = useCallback(() => pollRef.current?.(), []);
  return { ...state, refresh };
}
