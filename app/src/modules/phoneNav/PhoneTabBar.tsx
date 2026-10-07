import { CountBubble } from "@/devOptions/UiOptionParts";
import { cn } from "@/lib/utils";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactNode, useLayoutEffect, useState } from "react";
import type { PhoneBarItem } from "./bar";
import type { PhoneBarState } from "./route";

type Props = {
  /** The context's items, in the order the bar shows them. */
  items: readonly {
    item: PhoneBarItem;
    state: PhoneBarState;
    badge?: number;
  }[];
  onTap: (item: PhoneBarItem) => void;
  /** THROWAWAY (dev options build): drawn before and after the items. */
  lead?: ReactNode;
  trail?: ReactNode;
};

/**
 * The phone's way around, at the bottom where a thumb already is, as every
 * iPhone app puts it. Each item is one tap and one plain word; nothing is
 * behind a menu first. What it holds is the context's list, never its own.
 */
/** The bar's height on the page's root, read by what stands above the bar. */
const HEIGHT_VAR = "--phone-tab-bar-height";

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

export function PhoneTabBar({ items, onTap, lead, trail }: Props) {
  const ref = useSaysItsHeight();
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
      className="flex shrink-0 justify-center border-t border-border/60 bg-card select-none [[data-keyboard=open]_&]:hidden [[data-keyboard-bar]_&]:hidden"
    >
      {lead}
      {items.map(({ item, state, badge = 0 }) => {
        const lit = state.current || state.expanded === true;
        return (
          <button
            key={item.id}
            type="button"
            onClick={() => onTap(item)}
            // A page for a screen; a drawer part is a panel over it, so it
            // says open or shut instead.
            aria-current={state.current ? "page" : undefined}
            aria-expanded={state.expanded}
            className={cn(
              // 49 pt is the iPhone tab bar; 44 pt is the smallest target a
              // finger hits reliably, and the label may wrap under a big zoom.
              // Capped so an iPad's bar keeps its items together in the middle,
              // as its own tab bar does, rather than at the far edges.
              "flex min-h-[49px] max-w-32 min-w-11 flex-1 flex-col items-center justify-center gap-0.5 px-0.5 py-1 text-xs leading-tight font-medium outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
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
              {badge > 0 ? (
                <CountBubble
                  count={badge}
                  className="absolute -top-1.5 -right-2.5"
                />
              ) : null}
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
      {trail}
    </nav>
  );
}
