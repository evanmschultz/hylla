/**
 * The board's sort, remembered in the app's `settings` store: a settings.db
 * row on the desktop, the app's own file on the phone. A plain browser has
 * neither, so there the choice lasts the page.
 *
 * Every failure is said: a sort that could not be read or saved, and a saved
 * one this build does not know.
 */

import { type AppStore, appStore } from "@/lib/appStore";
import { isTauriRuntime } from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import {
  type BoardSort,
  DEFAULT_SORT,
  isBoardSort,
  SORT_LABEL,
} from "./boardView";

/** The key the sort is kept under. There is one board. */
export const SORT_KEY = "kanban.sort";

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function defaultStore(): AppStore | null {
  return isTauriRuntime() ? appStore("settings") : null;
}

/**
 * @param store where the choice is kept; `null` keeps it for the page only.
 *   Defaults to the app's `settings` store wherever the app runs.
 */
export function useBoardSort(
  store?: AppStore | null,
): [BoardSort, (next: BoardSort) => void] {
  const [held] = useState(() => (store === undefined ? defaultStore() : store));
  const [sort, setSort] = useState<BoardSort>(DEFAULT_SORT);
  // A choice made before the saved one arrives is newer, so it stands.
  const chosen = useRef(false);

  useEffect(() => {
    if (held === null) return;
    let live = true;
    held.get<unknown>(SORT_KEY).then(
      (saved) => {
        if (!live || chosen.current || saved === undefined) return;
        if (isBoardSort(saved)) {
          setSort(saved);
          return;
        }
        toast.error("Saved sort not known", {
          description: `Showing ${SORT_LABEL[DEFAULT_SORT]}. Saved: ${JSON.stringify(saved)}`,
        });
      },
      (e: unknown) => {
        if (!live) return;
        toast.error("Sort not loaded", {
          description: `Showing ${SORT_LABEL[DEFAULT_SORT]}. ${message(e)}`,
        });
      },
    );
    return () => {
      live = false;
    };
  }, [held]);

  const choose = useCallback(
    (next: BoardSort) => {
      chosen.current = true;
      setSort(next);
      if (held === null) return;
      held
        .set(SORT_KEY, next)
        .then(() => held.save())
        .catch((e: unknown) => {
          toast.error("Sort not saved", { description: message(e) });
        });
    },
    [held],
  );

  return [sort, choose];
}
