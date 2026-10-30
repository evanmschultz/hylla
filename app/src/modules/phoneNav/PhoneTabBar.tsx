import { NewDot, newWord } from "@/components/ui/new-dot";
import { cn } from "@/lib/utils";
import { HugeiconsIcon } from "@hugeicons/react";
import { useId, useLayoutEffect, useState } from "react";
import type { PhoneBarItem } from "./bar";
import type { PhoneBarState } from "./route";

type Props = {
  /** The context's items, in the order the bar shows them. */
  items: readonly {
    item: PhoneBarItem;
    state: PhoneBarState;
    /**
     * Something is new at the place the item opens: a dot, never a count
     * (DL-612).
     */
    news?: boolean;
  }[];
  onTap: (item: PhoneBarItem) => void;
};

/**
 * Finds the bar, for what runs on under it and must keep its own foot in
 * sight (`coveredFoot` in the board's composer).
 */
export const PHONE_TAB_BAR = "[data-phone-tab-bar]";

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

/**
 * The phone's way around, at the bottom where a thumb already is, as every
 * iPhone app puts it. Each item is one tap and one plain word; nothing is
 * behind a menu first. What it holds is the context's list, never its own.
 */
export function PhoneTabBar({ items, onTap }: Props) {
  const ref = useSaysItsHeight();
  const boardNewsId = useId();
  return (
    <nav
      ref={ref}
      aria-label="Main"
      data-testid="phone-tab-bar"
      data-phone-tab-bar=""
      // The keyboard covers this bar on every iPhone app; here the page
      // shrinks above the keyboard instead, so the bar steps aside rather than
      // take rows from what is being typed into. It steps aside for the bar
      // above the keyboard too, which can stand with the keyboard down (an
      // answer's Preview): that bar is the bottom row, never under this one.
      //
      // Its colour runs on to the screen's edges, under the home indicator and,
      // sideways, beside the camera (DL-559 item 1): the phone's frame paints
      // those insets in the bar's colour while it stands (`phoneInputs.css`),
      // and its items stay inside them.
      //
      // On its side the phone is short, and a card's file on show keeps the
      // height: the bar steps aside, and the file's own bar holds the way
      // back (`CardFilePager`).
      className="flex shrink-0 border-t border-border/60 bg-card select-none [[data-keyboard=open]_&]:hidden [[data-keyboard-bar]_&]:hidden short:[html:has([data-card-file-shown])_&]:hidden"
    >
      {items.map(({ item, state, news = false }) => {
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
            aria-label={
              item.id === "board" ? item.label : `${item.label}${newWord(news)}`
            }
            aria-describedby={
              item.id === "board" && news ? boardNewsId : undefined
            }
            data-bar-item={item.id}
            className={cn(
              // 49 pt is the iPhone tab bar; 44 pt is the smallest target a
              // finger hits reliably, and the label may wrap under a big zoom.
              // Each item takes an equal share of the bar, so on an iPad the
              // items spread across it rather than bunch in the middle.
              "flex min-h-[49px] min-w-11 flex-1 flex-col items-center justify-center gap-0.5 px-0.5 py-1 text-small leading-tight outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
              lit ? "text-primary" : "text-muted-foreground",
            )}
          >
            <span data-bar-icon="" className="relative">
              <HugeiconsIcon
                icon={item.icon}
                size={22}
                strokeWidth={lit ? 2 : 1.75}
                aria-hidden="true"
              />
              <NewDot show={news} className="absolute -top-1 -right-1.5" />
            </span>
            <span className="text-center break-words">{item.label}</span>
          </button>
        );
      })}
      <span id={boardNewsId} hidden>
        New updates
      </span>
    </nav>
  );
}
