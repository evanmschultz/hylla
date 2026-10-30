import type { FeatureKind } from "@/modules/tabs/lib/useTabs";
import ComputerTerminal02Icon from "@hugeicons/core-free-icons/ComputerTerminal02Icon";
import HierarchyCircle01Icon from "@hugeicons/core-free-icons/HierarchyCircle01Icon";
import KanbanIcon from "@hugeicons/core-free-icons/KanbanIcon";
import SidebarLeftIcon from "@hugeicons/core-free-icons/SidebarLeftIcon";
import type { IconSvgElement } from "@hugeicons/react";

/** What a tap on a bar item asks the app for. */
type PhoneBarAction =
  /** Opens the drawer on its panels, or on the terminal list. */
  | { kind: "drawer"; show: "panels" | "terminals" }
  /** Opens a whole-screen feature. */
  | { kind: "feature"; feature: FeatureKind };

export type PhoneBarItem = {
  id: string;
  label: string;
  icon: IconSvgElement;
  action: PhoneBarAction;
  /**
   * The kind of tab that makes this item "where you are", or null for an
   * item that only opens a panel over the screen.
   */
  marks: string | null;
};

/**
 * What the phone is showing, which decides what the bar offers. One context
 * today; projects and applets each add their own list here.
 */
export type PhoneContextId = "workspace";

export const DEFAULT_PHONE_CONTEXT: PhoneContextId = "workspace";

/**
 * OUR SEED ROWS, not a policy: the bar draws whatever list its context names,
 * in that order, left to right. The sidebar sits at the left end, where the
 * drawer slides in from; the board sits at the right end, under the thumb.
 */
export const PHONE_BARS: Record<PhoneContextId, readonly PhoneBarItem[]> = {
  workspace: [
    {
      id: "sidebar",
      label: "Sidebar",
      icon: SidebarLeftIcon,
      action: { kind: "drawer", show: "panels" },
      marks: null,
    },
    {
      id: "terminals",
      label: "Terminals",
      icon: ComputerTerminal02Icon,
      action: { kind: "drawer", show: "terminals" },
      marks: "terminal",
    },
    {
      id: "graph",
      label: "Graph",
      icon: HierarchyCircle01Icon,
      action: { kind: "feature", feature: "graph" },
      marks: "graph",
    },
    {
      id: "board",
      label: "Board",
      icon: KanbanIcon,
      action: { kind: "feature", feature: "kanban" },
      marks: "kanban",
    },
  ],
};
