/**
 * The sideways swipe between a card's files, as Photos turns between
 * pictures (DL-662). A zoomed file is panned by the same finger, so a swipe
 * turns to another file only when the view under the finger was already at
 * its edge as the finger landed: the pan that reaches the edge is a pan, and
 * the next swipe turns the page (DL-575).
 *
 * A swipe that starts at the left edge is the app's back swipe
 * (`backSwipe.ts`), answered once by the app's one listener, so it is left
 * alone here.
 */

import { EDGE_PX, TRAVEL_PX } from "./backSwipe";

type Point = { x: number; y: number };

/** `1` for the next file, `-1` for the previous, `0` for neither. */
export type FileStep = -1 | 0 | 1;

/** A finger moving left turns to the next file, right to the previous. */
export function swipeStep(start: Point, end: Point): FileStep {
  if (start.x <= EDGE_PX) return 0;
  const dx = end.x - start.x;
  const dy = Math.abs(end.y - start.y);
  if (Math.abs(dx) < TRAVEL_PX || Math.abs(dx) <= dy) return 0;
  return dx < 0 ? 1 : -1;
}

/**
 * Whether no view from `from` up to `root` can still pan the way a step of
 * `step` moves the content: the next file's swipe pans content leftwards, so
 * every view must be scrolled to its right end; the previous file's, to its
 * left end. Only views that scroll sideways count.
 */
export function atEdge(from: Element, root: Element, step: 1 | -1): boolean {
  for (let el: Element | null = from; el !== null; el = el.parentElement) {
    if (el instanceof HTMLElement) {
      const room = el.scrollWidth - el.clientWidth;
      const overflow = getComputedStyle(el).overflowX;
      if (room > 1 && (overflow === "auto" || overflow === "scroll")) {
        if (step === 1 && el.scrollLeft < room - 1) return false;
        if (step === -1 && el.scrollLeft > 1) return false;
      }
    }
    if (el === root) break;
  }
  return true;
}

/**
 * Calls `onStep` for each one-finger sideways swipe on `root` that the view
 * under the finger leaves to it; returns the unsubscribe. A second finger
 * makes the touch a pinch, which is the zoom's.
 */
export function trackFileSwipe(
  root: HTMLElement,
  onStep: (step: 1 | -1) => void,
): () => void {
  const opts = { passive: true } as const;
  let start: {
    at: Point;
    next: boolean;
    previous: boolean;
    selected: string;
  } | null = null;
  // A held finger dragged across text selects it: that drag is the
  // selection's, never a turn of the page.
  const selected = () => {
    const s = document.getSelection();
    return s === null || s.isCollapsed ? "" : s.toString();
  };
  // The browser sends the rest of a touch to where it landed, even once that
  // node has left the page (a file's "Loading…" replaced by the file); the
  // end then never bubbles up to `root`, so it is caught on the node itself.
  let landed: Element | null = null;
  const onLanded = (e: Event) => {
    if (landed === null || landed.isConnected) return;
    if (e.type === "touchend") up(e);
    else cancel();
  };
  const release = () => {
    if (landed === null) return;
    landed.removeEventListener("touchend", onLanded);
    landed.removeEventListener("touchcancel", onLanded);
    landed = null;
  };
  const down = (e: Event) => {
    release();
    const t = (e as TouchEvent).touches;
    if (t.length !== 1 || !(e.target instanceof Element)) {
      start = null;
      return;
    }
    start = {
      at: { x: t[0].clientX, y: t[0].clientY },
      next: atEdge(e.target, root, 1),
      previous: atEdge(e.target, root, -1),
      selected: selected(),
    };
    if (e.target !== root) {
      landed = e.target;
      landed.addEventListener("touchend", onLanded, opts);
      landed.addEventListener("touchcancel", onLanded, opts);
    }
  };
  const up = (e: Event) => {
    release();
    const from = start;
    start = null;
    const t = (e as TouchEvent).changedTouches;
    if (from === null || t.length !== 1) return;
    const now = selected();
    if (now !== "" && now !== from.selected) return;
    const step = swipeStep(from.at, { x: t[0].clientX, y: t[0].clientY });
    if (step === 1 && from.next) onStep(1);
    else if (step === -1 && from.previous) onStep(-1);
  };
  const cancel = () => {
    release();
    start = null;
  };
  root.addEventListener("touchstart", down, opts);
  root.addEventListener("touchend", up, opts);
  root.addEventListener("touchcancel", cancel, opts);
  return () => {
    release();
    root.removeEventListener("touchstart", down);
    root.removeEventListener("touchend", up);
    root.removeEventListener("touchcancel", cancel);
  };
}
