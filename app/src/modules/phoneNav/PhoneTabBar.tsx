import { CountBubble } from "@/components/ui/count-bubble";
import { cn } from "@/lib/utils";
import { HugeiconsIcon } from "@hugeicons/react";
import { useLayoutEffect, useRef, useState } from "react";
import type { PhoneBarItem } from "./bar";
import type { PhoneBarState } from "./route";

type Props = {
  /** The context's items, in the order the bar shows them. */
  items: readonly {
    item: PhoneBarItem;
    state: PhoneBarState;
    /** A count on the item's icon: what is new at that place. */
    badge?: number;
  }[];
  onTap: (item: PhoneBarItem, button: HTMLButtonElement) => void;
  /** THROWAWAY (dev options build): a held press, which opens the picker. */
  onHold?: (item: PhoneBarItem) => void;
};

/**
 * The phone's way around, at the bottom where a thumb already is, as every
 * iPhone app puts it. Each item is one tap and one plain word; nothing is
 * behind a menu first. What it holds is the context's list, never its own.
 */
/** The bar's height on the page's root, read by what stands above the bar. */
const HEIGHT_VAR = "--phone-tab-bar-height";

/** How long a press is held before it counts as held rather than a tap. */
const HOLD_MS = 600;

/**
 * Says the bar's height on the page's root as it changes, 0 while the bar is
 * hidden, so a strip along the bottom edge (the folded keys sheet,
 * `phoneInputs.css`) stands above it instead of over it.
 */
function useSaysItsHeight(): (el: HTMLElement | null) => void {
  const [bar, setBar] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (bar === null) return;
    const root = document.documentElement;
    const say = () =>
      root.style.setProperty(HEIGHT_VAR, `${bar.offsetHeight}px`);
    say();
    const watch =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(say);
    watch?.observe(bar);
    return () => {
      watch?.disconnect();
      root.style.removeProperty(HEIGHT_VAR);
    };
  }, [bar]);
  return setBar;
}

export function PhoneTabBar({ items, onTap, onHold }: Props) {
  const ref = useSaysItsHeight();
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The click that ends a held press is not a tap.
  const held = useRef(false);
  const stopHold = () => {
    if (holdTimer.current !== null) clearTimeout(holdTimer.current);
    holdTimer.current = null;
  };
  return (
    <nav
      ref={ref}
      aria-label="Main"
      data-testid="phone-tab-bar"
      // The keyboard covers this bar on every iPhone app; here the page
      // shrinks above the keyboard instead, so the bar steps aside rather than
      // take rows from what is being typed into. It steps aside for the bar
      // above the keyboard too, which can stand with the keyboard down (an
      // answer's Preview): that bar is the bottom row, never under this one.
      //
      // Its colour runs on under the home indicator to the screen's edge
      // (DL-559 item 1): while the bar stands, the frame leaves the home
      // indicator's strip to it (`MobileShell`), and the bar pads its items
      // above it, so no band of the page's colour shows under the bar.
      className="flex shrink-0 justify-center border-t border-border/60 bg-card pb-[var(--safe-bottom)] select-none [[data-keyboard=open]_&]:hidden [[data-keyboard-bar]_&]:hidden"
    >
      {items.map(({ item, state, badge = 0 }) => {
        const lit = state.current || state.expanded === true;
        return (
          <button
            key={item.id}
            type="button"
            onPointerDown={
              onHold
                ? () => {
                    held.current = false;
                    stopHold();
                    holdTimer.current = setTimeout(() => {
                      held.current = true;
                      onHold(item);
                    }, HOLD_MS);
                  }
                : undefined
            }
            onPointerUp={onHold ? stopHold : undefined}
            onPointerCancel={onHold ? stopHold : undefined}
            onClick={(e) => {
              if (held.current) {
                held.current = false;
                return;
              }
              onTap(item, e.currentTarget);
            }}
            // A page for a screen; a drawer part is a panel over it, so it
            // says open or shut instead.
            aria-current={state.current ? "page" : undefined}
            aria-expanded={state.expanded}
            data-bar-item={item.id}
            className={cn(
              // 49 pt is the iPhone tab bar; 44 pt is the smallest target a
              // finger hits reliably, and the label may wrap under a big zoom.
              // Capped so an iPad's bar keeps its items together in the middle,
              // as its own tab bar does, rather than at the far edges.
              "flex min-h-[49px] max-w-32 min-w-11 flex-1 flex-col items-center justify-center gap-0.5 px-0.5 py-1 text-xs leading-tight font-medium outline-none [-webkit-touch-callout:none] focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
              lit ? "text-primary" : "text-muted-foreground",
            )}
          >
            <span className="relative">
              <HugeiconsIcon
                icon={item.icon}
                size={22}
                strokeWidth={lit ? 2 : 1.75}
                aria-hidden="true"
              />
              <CountBubble
                count={badge}
                className="absolute -top-1.5 -right-2.5"
              />
            </span>
            <span className="text-center break-words">
              {item.label}
              {badge > 0 ? (
                <span className="sr-only">, {badge} new</span>
              ) : null}
            </span>
          </button>
        );
      })}
    </nav>
  );
}
