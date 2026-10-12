/**
 * The board's names (defaults, everyone known, older names) for the parts of
 * an open card that show who an item went to, so each says an older name by
 * its current one without every component between passing it down.
 */

import { createContext, useContext } from "react";
import { type BoardNames, boardNamesOf } from "./recipients";

export const BoardNamesContext = createContext<BoardNames>(boardNamesOf(null));

/** The names of the board the card is open on. */
export function useBoardNames(): BoardNames {
  return useContext(BoardNamesContext);
}
