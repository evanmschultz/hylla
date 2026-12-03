/**
 * The one route from a view that names a file and its lines to the editor.
 * The app sets it while it is mounted; a view reads it and holds no editor
 * of its own. A store, not a prop: the graph's info box sits several layers
 * below the page the app mounts, and a view with no editor sees `null`.
 */

import { create } from "zustand";

/** Opens `path` in the editor and selects lines `startLine` to `endLine`, both 1-based. */
export type OpenSource = (
  path: string,
  startLine: number,
  endLine: number,
) => void;

interface SourceOpenerState {
  open: OpenSource | null;
}

/** The editor's route, or `null` where no editor is mounted. */
export const useSourceOpener = create<SourceOpenerState>(() => ({
  open: null,
}));

/** Sets the route; the app clears it with `null` when it unmounts. */
export function setSourceOpener(open: OpenSource | null): void {
  useSourceOpener.setState({ open });
}
