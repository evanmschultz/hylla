/**
 * Whether the board's finder may stay stuck to the top of the view it
 * scrolls in. A header held in place covers what scrolls under it, so one
 * taller than half that view (Filters open at 200% zoom in a short panel)
 * scrolls away with the board instead of hiding every card.
 */

import { useLayoutEffect, useState } from "react";

/** The most of its view a stuck header may take. */
export const STICKY_SHARE = 0.5;

export function fitsSticky(height: number, view: number): boolean {
  return height <= view * STICKY_SHARE;
}

/** The nearest box `el` scrolls in; `null` when that is the window. */
function scrollport(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p !== null; p = p.parentElement) {
    const y = getComputedStyle(p).overflowY;
    if (y === "auto" || y === "scroll") return p;
  }
  return null;
}

/** Measured whenever the header or its view changes size. */
export function useFitsSticky(header: HTMLElement | null): boolean {
  const [fits, setFits] = useState(true);
  useLayoutEffect(() => {
    if (header === null) return;
    const port = scrollport(header);
    const measure = () =>
      setFits(
        fitsSticky(header.offsetHeight, port?.clientHeight ?? innerHeight),
      );
    measure();
    window.addEventListener("resize", measure);
    const sizes =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(measure);
    sizes?.observe(header);
    if (port !== null) sizes?.observe(port);
    return () => {
      window.removeEventListener("resize", measure);
      sizes?.disconnect();
    };
  }, [header]);
  return fits;
}
