import { type ReactNode, useState } from "react";
import { drawerView } from "./drawerView";
import type { HyllaSidebarPanel, SidebarPanelContext } from "./panels";
import { SidebarDock } from "./SidebarDock";
import type { SidebarViewId } from "./types";

type Group = {
  panels: readonly HyllaSidebarPanel[];
  activeView: SidebarViewId | null;
};

type Props = {
  primary: Group;
  secondary: Group;
  ctx: SidebarPanelContext;
  /** What a pick does to the docks, which the drawer reads before any pick. */
  onSelectView: (view: SidebarViewId) => void;
  footer?: ReactNode;
};

/**
 * The phone's one drawer, listing both sidebars' panels. It remembers its own
 * pick: the docks each keep a view, and the drawer shows one of them, so the
 * docks alone cannot say which the reader last asked for.
 */
export function PhoneDrawer({
  primary,
  secondary,
  ctx,
  onSelectView,
  footer,
}: Props) {
  const [pick, setPick] = useState<SidebarViewId | null>(null);
  const panels = [...primary.panels, ...secondary.panels];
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
        setPick(view);
        onSelectView(view);
      }}
      footer={footer}
    />
  );
}
