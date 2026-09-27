/**
 * What the user sees each Hylla view called. The names are the developer's to
 * rule, so every user-facing label reads from here and a rename is one edit.
 */
export const VIEW_NAME = {
  graph: "Graph",
  kanban: "Board",
} as const satisfies Record<"graph" | "kanban", string>;

/** The main area's tab stack (terminals, editors, previews) when named as a view. */
export const TABS_VIEW_NAME = "Terminal";
