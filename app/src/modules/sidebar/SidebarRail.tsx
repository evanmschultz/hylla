import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactNode,
  type RefObject,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { SidebarRailItem, SidebarViewId } from "./types";

export const SIDEBAR_RAIL_HEIGHT = 36;

/**
 * How the rail meets a sidebar too narrow for every label. `collapse` keeps
 * one line and drops the labels, each button still named and a tooltip saying
 * it on hover; `wrap` keeps the words and takes a second row, for a touch
 * drawer where there is no hover to say what an icon means.
 */
export type RailFit = "wrap" | "collapse";

type Props = {
  /** The declaration's panels for THIS sidebar, in its order. */
  panels: readonly SidebarRailItem[];
  activeView: SidebarViewId | null;
  onSelectView: (view: SidebarViewId) => void;
  /** Names the sidebar the rail belongs to, so two rails are distinguishable. */
  label: string;
  fit?: RailFit;
  /** Drawn after the panels, at the rail's end: the notices bell. */
  end?: ReactNode;
};

/**
 * Whether the labels fit on one line. Measured with the labels showing: the
 * row overflowing is the only honest test, since the panels, their names and
 * their badges are declared and the font scales with the zoom. The width they
 * needed is kept, so they come back only once that much room is back, and the
 * rail never flickers between the two at one width.
 *
 * Read from fractional boxes, not `scrollWidth`: that rounds up while
 * `clientWidth` rounds down, so a row that fits reads one pixel over, and
 * WebKit leaves the end padding out of it.
 */
function railWidths(el: HTMLElement): { room: number; need: number } {
  const box = el.getBoundingClientRect();
  const last = el.lastElementChild;
  if (!last) return { room: box.width, need: 0 };
  const pad = Number.parseFloat(getComputedStyle(el).paddingRight) || 0;
  return {
    room: box.width,
    need: last.getBoundingClientRect().right - box.left + pad,
  };
}

function useIconsOnly(
  row: RefObject<HTMLElement | null>,
  enabled: boolean,
  content: string,
): boolean {
  const [iconsOnly, setIconsOnly] = useState(false);
  const need = useRef<number | null>(null);
  useLayoutEffect(() => {
    // New names or badges need a new measure, with the labels showing.
    void content;
    need.current = null;
    setIconsOnly(false);
    const el = row.current;
    if (!enabled || !el) return;
    let live = true;
    const check = () => {
      if (!live) return;
      const { room, need: now } = railWidths(el);
      if (need.current === null) {
        if (now > room + 0.5) {
          need.current = now;
          setIconsOnly(true);
        }
      } else if (room >= need.current) {
        need.current = null;
        setIconsOnly(false);
        // The words are back but the row kept its size, so no resize will
        // say whether they fit: measure once they are drawn.
        requestAnimationFrame(check);
      }
    };
    check();
    // The labels' width changes once the webfont lands, the row's does not.
    void document.fonts?.ready.then(check);
    // A page with no layout engine, such as a unit test's, measures once.
    const ro =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(check);
    ro?.observe(el);
    return () => {
      live = false;
      ro?.disconnect();
    };
  }, [row, enabled, content]);
  return enabled && iconsOnly;
}

export function SidebarRail({
  panels,
  activeView,
  onSelectView,
  label,
  fit = "collapse",
  end,
}: Props) {
  const row = useRef<HTMLDivElement>(null);
  const content = panels
    .map((p) => `${p.id}\u0000${p.label}\u0000${p.badge ?? ""}`)
    .join("\u0001");
  const iconsOnly = useIconsOnly(row, fit === "collapse", content);
  if (panels.length === 0 && end === undefined) return null;
  const rail = (
    <div
      ref={row}
      // A minimum, not a height: in `wrap` at a big zoom in a narrow drawer
      // the labels take a second row instead of running off the edge.
      style={{ minHeight: SIDEBAR_RAIL_HEIGHT }}
      // Toolbar, not tablist: these are toggles carrying aria-pressed. A real
      // tablist with roving tabindex is owed and is its own unit.
      role="toolbar"
      aria-label={label}
      data-sidebar-rail
      data-labels={iconsOnly ? "hidden" : "shown"}
      className={cn(
        "flex shrink-0 items-stretch gap-1 border-t border-border/60 bg-card/85 px-1.5 py-1 backdrop-blur",
        fit === "wrap" ? "flex-wrap" : "flex-nowrap overflow-hidden",
        end === undefined ? "" : "min-w-0 flex-1",
      )}
    >
      {/* Its own, so a rail drawn outside the app's provider still says what
          its icons mean. */}
      <TooltipProvider delayDuration={300}>
        {panels.map((item) => {
          const isActive = item.id === activeView;
          const badge = item.badge;
          const showBadge = badge !== undefined && badge > 0;
          const button = (
            <button
              key={item.id}
              type="button"
              data-panel-id={item.id}
              aria-label={item.label}
              aria-pressed={isActive}
              onClick={() => onSelectView(item.id)}
              className={cn(
                // `wrap` is the touch drawer's fit: a finger needs 44 pt.
                fit === "wrap" ? "min-h-(--touch-target)" : "min-h-7",
                "group relative flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md px-1.5 text-[0.6875rem] font-medium whitespace-nowrap outline-none transition-colors duration-[var(--dur-base)]",
                "focus-visible:ring-2 focus-visible:ring-primary/40",
                iconsOnly && "min-w-7",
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
              {iconsOnly ? null : <span>{item.label}</span>}
              {showBadge ? (
                <span className="inline-flex h-4 min-w-4 items-center justify-center rounded-full border border-border/60 bg-card px-1 text-[0.5625rem] font-semibold leading-none tabular-nums text-muted-foreground/95">
                  {badge > 99 ? "99+" : badge}
                </span>
              ) : null}
            </button>
          );
          if (!iconsOnly) return button;
          return (
            <Tooltip key={item.id}>
              <TooltipTrigger asChild>{button}</TooltipTrigger>
              <TooltipContent side="top">{item.label}</TooltipContent>
            </Tooltip>
          );
        })}
      </TooltipProvider>
    </div>
  );
  if (end === undefined) return rail;
  // Beside the rail, never in it: the rail switches panels, and what stands
  // at its end opens something else.
  return (
    <div className="flex shrink-0 items-stretch">
      {rail}
      <div className="flex shrink-0 items-center border-t border-border/60 bg-card/85 pr-1.5 backdrop-blur">
        {end}
      </div>
    </div>
  );
}
