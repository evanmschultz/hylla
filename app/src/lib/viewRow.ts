import { createContext } from "react";

/**
 * Whether a view's own header row is crowded now, as the board's is while its
 * search is open in that row (DL-578 item 1). A narrow view then folds the
 * actions the app hands it into their one menu, so the menu stays on the row
 * beside the search instead of its buttons standing alone on a line below.
 */
export const ViewRowCrowded = createContext(false);
