import type { SidebarViewId } from "@/modules/sidebar/types";
import { useCallback, useRef, useState } from "react";
import type { DrawerShowing } from "./route";

/** The drawer's view that lists the terminals. Phone only. */
export const TERMINALS_VIEW: SidebarViewId = "phone-terminals";

export type PhoneDrawerControl = {
  /** The view the drawer was last asked for; null before any ask. */
  view: SidebarViewId | null;
  showing: DrawerShowing;
  /** A pick from the drawer's own rail. */
  pick: (view: SidebarViewId) => void;
  /**
   * The bar's ask: open the drawer on this part, or shut it when it already
   * shows it, as a second tap on any iPhone toggle does.
   */
  toggle: (show: "panels" | "terminals") => void;
};

/**
 * Which part of the one drawer shows. The terminal list is one of its views,
 * so Terminals and Sidebar open the same drawer, each on its own part, and
 * Sidebar goes back to the panel last picked rather than to the list.
 */
export function usePhoneDrawer(
  open: boolean,
  setOpen: (open: boolean) => void,
): PhoneDrawerControl {
  const [view, setView] = useState<SidebarViewId | null>(null);
  const lastPanel = useRef<SidebarViewId | null>(null);

  const pick = useCallback((next: SidebarViewId) => {
    if (next !== TERMINALS_VIEW) lastPanel.current = next;
    setView(next);
  }, []);

  const showing: DrawerShowing = open
    ? view === TERMINALS_VIEW
      ? "terminals"
      : "panels"
    : null;

  const toggle = useCallback(
    (show: "panels" | "terminals") => {
      if (showing === show) {
        setOpen(false);
        return;
      }
      setView(show === "terminals" ? TERMINALS_VIEW : lastPanel.current);
      setOpen(true);
    },
    [showing, setOpen],
  );

  return { view, showing, pick, toggle };
}
