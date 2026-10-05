import type { MainViews } from "@/modules/workbench/mainViews";

/**
 * Whether the board is on screen now, so a linked question opens there and
 * the board is never brought forward again, or moved, to show it. The phone
 * shows the board as a tab; the desktop as a view, in the main area unless
 * minimized, or live in its sidebar.
 */
export function boardOnScreen(where: {
  compact: boolean;
  /** The kind of the tab in front. */
  activeTabKind: string | undefined;
  main: MainViews;
  /** The board's view id in the main area and the sidebars. */
  view: string;
  /** The board is the view its sidebar shows. */
  inSidebar: boolean;
}): boolean {
  if (where.compact) return where.activeTabKind === "kanban";
  const inMain =
    where.main.order.includes(where.view) &&
    !where.main.minimized.includes(where.view);
  return inMain || where.inSidebar;
}
