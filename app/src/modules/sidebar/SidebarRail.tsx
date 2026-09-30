import { cn } from "@/lib/utils";
import { HugeiconsIcon } from "@hugeicons/react";
import type { SidebarRailItem, SidebarViewId } from "./types";

export const SIDEBAR_RAIL_HEIGHT = 36;

type Props = {
  /** The declaration's panels for THIS sidebar, in its order. */
  panels: readonly SidebarRailItem[];
  activeView: SidebarViewId | null;
  onSelectView: (view: SidebarViewId) => void;
  /** Names the sidebar the rail belongs to, so two rails are distinguishable. */
  label: string;
};

export function SidebarRail({
  panels,
  activeView,
  onSelectView,
  label,
}: Props) {
  if (panels.length === 0) return null;
  return (
    <div
      // A minimum, not a height: at a big zoom in a narrow drawer the labels
      // wrap to a second row instead of running off the drawer's edge.
      style={{ minHeight: SIDEBAR_RAIL_HEIGHT }}
      // Toolbar, not tablist: these are toggles carrying aria-pressed. A real
      // tablist with roving tabindex is owed and is its own unit.
      role="toolbar"
      aria-label={label}
      className="flex shrink-0 flex-wrap items-stretch gap-1 border-t border-border/60 bg-card/85 px-1.5 py-1 backdrop-blur"
    >
      {panels.map((item) => {
        const isActive = item.id === activeView;
        const badge = item.badge;
        const showBadge = badge !== undefined && badge > 0;
        return (
          <button
            key={item.id}
            type="button"
            data-panel-id={item.id}
            aria-label={item.label}
            aria-pressed={isActive}
            onClick={() => onSelectView(item.id)}
            className={cn(
              "group relative flex min-h-7 flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md px-1.5 text-[0.6875rem] font-medium whitespace-nowrap outline-none transition-colors duration-[var(--dur-base)]",
              "focus-visible:ring-2 focus-visible:ring-primary/40",
              isActive
                ? "bg-foreground/[0.07] text-foreground dark:bg-foreground/[0.09]"
                : "text-muted-foreground hover:bg-foreground/[0.045] hover:text-foreground",
            )}
          >
            <HugeiconsIcon
              icon={item.icon}
              size={14}
              strokeWidth={isActive ? 2 : 1.75}
              className="shrink-0 transition-[stroke-width] duration-[var(--dur-base)]"
            />
            <span>{item.label}</span>
            {showBadge ? (
              <span className="inline-flex h-4 min-w-4 items-center justify-center rounded-full border border-border/60 bg-card px-1 text-[0.5625rem] font-semibold leading-none tabular-nums text-muted-foreground/95">
                {badge > 99 ? "99+" : badge}
              </span>
            ) : null}
          </button>
        );
      })}
    </div>
  );
}
