/**
 * The iOS back swipe: a finger that starts at the screen's left edge and moves
 * right. WKWebView gives a page none of the system's own, so a panel that
 * slides in over a screen answers it here.
 */

/** How near the left edge the finger must land, as UIKit's edge pan does. */
export const EDGE_PX = 24;
/** How far right it must travel before it reads as going back. */
export const TRAVEL_PX = 60;

type Point = { x: number; y: number };

/** A swipe from the left edge, more across than down. */
export function isBackSwipe(start: Point, end: Point): boolean {
  if (start.x > EDGE_PX) return false;
  const dx = end.x - start.x;
  const dy = Math.abs(end.y - start.y);
  return dx >= TRAVEL_PX && dx > dy;
}

/** Calls `onBack` for each back swipe on `target`; returns the unsubscribe. */
export function trackBackSwipe(
  target: EventTarget,
  onBack: () => void,
): () => void {
  let start: Point | null = null;
  // The browser sends the rest of a touch to the node it landed on, even
  // once that node has left the page (an editor redrawing its lines); the
  // end then never reaches `target`, so it is caught on the node itself.
  let landed: EventTarget | null = null;
  const onLanded = (e: Event) => {
    if (!(landed instanceof Node) || landed.isConnected) return;
    if (e.type === "touchend") up(e);
    else cancel();
  };
  const release = () => {
    landed?.removeEventListener("touchend", onLanded);
    landed?.removeEventListener("touchcancel", onLanded);
    landed = null;
  };
  const down = (e: Event) => {
    release();
    const t = (e as TouchEvent).touches;
    start = t.length === 1 ? { x: t[0].clientX, y: t[0].clientY } : null;
    if (start !== null && e.target !== null && e.target !== target) {
      landed = e.target;
      landed.addEventListener("touchend", onLanded, { passive: true });
      landed.addEventListener("touchcancel", onLanded, { passive: true });
    }
  };
  const up = (e: Event) => {
    release();
    const from = start;
    start = null;
    const t = (e as TouchEvent).changedTouches;
    if (!from || t.length !== 1) return;
    if (isBackSwipe(from, { x: t[0].clientX, y: t[0].clientY })) onBack();
  };
  const cancel = () => {
    release();
    start = null;
  };
  const opts = { capture: true, passive: true } as const;
  target.addEventListener("touchstart", down, opts);
  target.addEventListener("touchend", up, opts);
  target.addEventListener("touchcancel", cancel, opts);
  return () => {
    release();
    target.removeEventListener("touchstart", down, opts);
    target.removeEventListener("touchend", up, opts);
    target.removeEventListener("touchcancel", cancel, opts);
  };
}
