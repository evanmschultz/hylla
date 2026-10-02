import type { SidebarViewId } from "./types";

/**
 * The view the phone's one drawer shows: the panel last picked in it, while
 * that panel is still declared. Before any pick, the docks' own choice.
 *
 * Read from the docks alone, the drawer stayed on the primary's view forever,
 * so a pick from the secondary group (Graph, Board) changed nothing on screen.
 */
export function drawerView(
  pick: SidebarViewId | null,
  panels: readonly { id: SidebarViewId }[],
  primary: SidebarViewId | null,
  secondary: SidebarViewId | null,
): SidebarViewId | null {
  const listed = (view: SidebarViewId | null): view is SidebarViewId =>
    view !== null && panels.some((p) => p.id === view);
  if (listed(pick)) return pick;
  // A dock may be showing a view the drawer does not list, such as the board,
  // which the phone opens from its tab bar instead.
  if (listed(primary)) return primary;
  if (listed(secondary)) return secondary;
  return null;
}
