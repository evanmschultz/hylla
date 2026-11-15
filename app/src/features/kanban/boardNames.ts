/**
 * The board's names (defaults, everyone known, older names) for the parts of
 * an open card that show who an item went to, so each says an older name by
 * its current one without every component between passing it down; and the
 * board's sessions and columns, shared the same way.
 */

import type { KanbanColumn } from "@/lib/hylla";
import {
  createContext,
  createElement,
  type ReactElement,
  type ReactNode,
  useContext,
} from "react";
import { type BoardNames, boardNamesOf } from "./recipients";

export const BoardNamesContext = createContext<BoardNames>(boardNamesOf(null));

/** The names of the board the card is open on. */
export function useBoardNames(): BoardNames {
  return useContext(BoardNamesContext);
}

/**
 * The board's declared columns, so a part deep in a card names a column by
 * its label. None where no board is open: a column is then named by its id.
 */
const NO_COLUMNS: readonly KanbanColumn[] = [];
export const BoardColumnsContext = createContext(NO_COLUMNS);

/**
 * The sessions every recipient picker lists, and the way to take one off the
 * list: shared by every picker on the board without each passing it down.
 */
export interface BoardSessions {
  /** The sessions listed, by name. */
  sessions: readonly string[];
  /** Takes `name` off the list; rejects with the desktop's refusal. */
  remove: (name: string) => Promise<void>;
}

/** `null` where no board offers removal, as in a picker shown alone. */
export const BoardSessionsContext = createContext<BoardSessions | null>(null);

/** The board's sessions and their removal, or `null` where none is offered. */
export function useBoardSessions(): BoardSessions | null {
  return useContext(BoardSessionsContext);
}

/** The board's sessions and its columns, for everything shown on the board. */
export function BoardContexts({
  sessions,
  columns,
  children,
}: {
  sessions: BoardSessions | null;
  /** Absent until the board is read. */
  columns: readonly KanbanColumn[] | undefined;
  children: ReactNode;
}): ReactElement {
  return createElement(
    BoardSessionsContext.Provider,
    { value: sessions },
    createElement(
      BoardColumnsContext.Provider,
      { value: columns ?? NO_COLUMNS },
      children,
    ),
  );
}
