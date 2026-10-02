import type { ReactNode } from "react";
import { drawerView } from "./drawerView";
import {
  type HyllaSidebarPanel,
  KIND_OF_VIEW,
  type SidebarPanelContext,
} from "./panels";
import { SidebarDock } from "./SidebarDock";
import type { SidebarViewId } from "./types";

type Group = {
  panels: readonly HyllaSidebarPanel[];
  activeView: SidebarViewId | null;
};

type Props = {
  primary: Group;
  secondary: Group;
  /** Phone-only views listed before the sidebars' own, such as the terminals. */
  lead?: readonly HyllaSidebarPanel[];
  ctx: SidebarPanelContext;
  /**
   * The view last asked for, from the rail or from the phone's bar. Held by
   * the caller: the bar opens the drawer on a view as well as the rail does.
   */
  pick: SidebarViewId | null;
  onPick: (view: SidebarViewId) => void;
  /** What a pick of a sidebar panel does to the docks. */
  onSelectView: (view: SidebarViewId) => void;
  footer?: ReactNode;
};

/**
 * The phone's one drawer, listing both sidebars' panels. The docks each keep
 * a view, and the drawer shows one of them, so the docks alone cannot say
 * which the reader last asked for; the pick does.
 *
 * The board and the graph are left out: on the phone each is a whole screen
 * with its own place in the tab bar, and in the drawer they could only be a
 * second button that opens the same screen one tap later.
 */
export function PhoneDrawer({
  primary,
  secondary,
  lead = [],
  ctx,
  pick,
  onPick,
  onSelectView,
  footer,
}: Props) {
  const isLead = (view: SidebarViewId) => lead.some((p) => p.id === view);
  const panels = [
    ...lead,
    // A lead view stands in for the sidebar panel of the same id, so the
    // drawer never lists one thing twice.
    ...[...primary.panels, ...secondary.panels].filter(
      (p) => !KIND_OF_VIEW.has(p.id) && !isLead(p.id),
    ),
  ];
  return (
    <SidebarDock
      label="Sidebar"
      side="left"
      panels={panels}
      ctx={ctx}
      activeView={drawerView(
        pick,
        panels,
        primary.activeView,
        secondary.activeView,
      )}
      onSelectView={(view) => {
        onPick(view);
        // A lead view is the drawer's own; the docks never hold it.
        if (!isLead(view)) onSelectView(view);
      }}
      footer={footer}
      railFit="wrap"
    />
  );
}
