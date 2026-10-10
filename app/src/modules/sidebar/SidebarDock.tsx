import { cn } from "@/lib/utils";
import type { ReactNode } from "react";
import type { HyllaSidebarPanel, SidebarPanelContext } from "./panels";
import { type RailFit, SidebarRail } from "./SidebarRail";
import type { SidebarSide, SidebarViewId } from "./types";

type Props = {
  /** Accessible name. Two unnamed complementary landmarks are the same thing. */
  label: string;
  side: SidebarSide;
  panels: readonly HyllaSidebarPanel[];
  ctx: SidebarPanelContext;
  activeView: SidebarViewId | null;
  onSelectView: (view: SidebarViewId) => void;
  /** Phone-only extras, below the panel and above the rail. */
  footer?: ReactNode;
  /** Folded: the sidebar becomes a thin edge you click to bring it back. */
  folded?: boolean;
  onUnfold?: () => void;
  /** How the rail meets a narrow sidebar; see `SidebarRail`. */
  railFit?: RailFit;
  /** Drawn at the rail's end, after the panels. */
  railEnd?: ReactNode;
};

/** One sidebar: the showing panel, then its rail. */
export function SidebarDock({
  label,
  side,
  panels,
  ctx,
  activeView,
  onSelectView,
  footer,
  folded = false,
  onUnfold,
  railFit = "collapse",
  railEnd,
}: Props) {
  const active = panels.find((p) => p.id === activeView) ?? null;
  const edge = side === "left" ? "border-r" : "border-l";

  if (folded) {
    return (
      <aside
        aria-label={label}
        data-sidebar-group={label}
        data-folded="true"
        className={cn(
          "flex h-full min-h-0 flex-col border-border/60 bg-card",
          edge,
        )}
      >
        <button
          type="button"
          aria-label={`Show ${label}`}
          onClick={onUnfold}
          className="flex h-full w-full cursor-pointer items-center justify-center text-[0.625rem] font-medium text-muted-foreground outline-none hover:bg-foreground/[0.045] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
        >
          <span style={{ writingMode: "vertical-rl" }}>{label}</span>
        </button>
      </aside>
    );
  }

  return (
    <aside
      aria-label={label}
      data-sidebar-group={label}
      className={cn(
        "flex h-full min-h-0 flex-col border-border/60 bg-card",
        edge,
      )}
    >
      <div key={active?.id ?? "none"} className="min-h-0 flex-1 hylla-panel-in">
        {active ? active.render(ctx) : null}
      </div>
      {footer}
      <SidebarRail
        label={`${label} panels`}
        panels={panels.map((p) => ({
          id: p.id,
          label: p.label,
          icon: p.icon,
          badge: p.badge?.(ctx),
        }))}
        activeView={activeView}
        onSelectView={onSelectView}
        fit={railFit}
        end={railEnd}
      />
    </aside>
  );
}
