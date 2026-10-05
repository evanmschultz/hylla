import { linkedFile } from "@/modules/editor/lib/linkedFiles";
import type { PhoneBarItem } from "./bar";

type TabLike = { id: number; kind: string; path?: string };

/** What the drawer is showing, or that it is shut. */
export type DrawerShowing = "panels" | "terminals" | null;

/** How one bar item reads right now. */
export type PhoneBarState = {
  /** The open screen belongs to this item. */
  current: boolean;
  /** For an item that opens the drawer: whether the drawer shows its part. */
  expanded: boolean | undefined;
};

/**
 * The kind of screen `tab` belongs to. A file a board card links is opened
 * from the board and read by the card's attachment id (`linkedFiles.ts`), so
 * while it shows the reader is still on the board.
 */
function screenOf(tab: TabLike | undefined): string | undefined {
  if (tab === undefined) return undefined;
  if (
    (tab.kind === "editor" || tab.kind === "markdown") &&
    tab.path !== undefined &&
    linkedFile(tab.path) !== undefined
  )
    return "kanban";
  return tab.kind;
}

/**
 * Where you are and what is open, per item. Kept apart from the drawing so
 * that a context's list is plain data and the bar reads it the same way
 * whatever the list holds.
 */
export function barStateOf(
  item: PhoneBarItem,
  active: TabLike | undefined,
  drawer: DrawerShowing,
): PhoneBarState {
  return {
    current: item.marks !== null && screenOf(active) === item.marks,
    expanded:
      item.action.kind === "drawer" ? drawer === item.action.show : undefined,
  };
}
