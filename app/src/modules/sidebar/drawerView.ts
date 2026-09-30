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
  if (pick !== null && panels.some((p) => p.id === pick)) return pick;
  return primary ?? secondary;
}
