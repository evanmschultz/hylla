/**
 * How the board is laid out, chosen by the person: the columns, or the flow
 * of its cards. Remembered on this device, as the board's sort is.
 */

import type { AppStore } from "@/lib/appStore";
import { type KeptChoice, useKeptChoice } from "./useKeptChoice";

export type BoardLayout = "board" | "flow";

/** Each layout's words, in the order the choice offers them. */
export const LAYOUT_LABEL: Readonly<Record<BoardLayout, string>> = {
  board: "Board",
  flow: "Flow",
};

/** The key the layout is kept under. There is one board. */
export const LAYOUT_KEY = "kanban.layout";

export const isBoardLayout = (value: unknown): value is BoardLayout =>
  value === "board" || value === "flow";

const LAYOUT: KeptChoice<BoardLayout> = {
  key: LAYOUT_KEY,
  fallback: "board",
  isChoice: isBoardLayout,
  label: LAYOUT_LABEL,
  what: "layout",
};

/**
 * @param store where the choice is kept; `null` keeps it for the page only.
 *   Defaults to the app's `settings` store wherever the app runs.
 */
export function useBoardLayout(
  store?: AppStore | null,
): [BoardLayout, (next: BoardLayout) => void] {
  return useKeptChoice(LAYOUT, store);
}
