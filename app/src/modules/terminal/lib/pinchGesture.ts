/**
 * Two-finger pinch as a TEMPORARY magnifier. The scale always starts at 1 and
 * the release is reported, so a caller returns to where it was: a gesture that
 * accumulated would leave the terminal zoomed with nothing to undo it, and one
 * that reached the saved font size would move a setting the desktop also reads.
 */
export type PinchHandlers = {
  /** Scale relative to the finger gap when this pinch began; never persisted. */
  onScale: (scale: number) => void;
  /** Fewer than two fingers remain: the view goes back to its base. */
  onRelease: () => void;
  /** Touches this element owns are left alone (a pane that pinches itself). */
  ignore?: (target: EventTarget | null) => boolean;
};

function gap(touches: TouchList): number {
  const a = touches[0];
  const b = touches[1];
  if (!a || !b) return 0;
  return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
}

/** Midpoint in `el`'s own box, so a zoom grows out from between the fingers. */
function midpoint(
  el: HTMLElement,
  touches: TouchList,
): { x: number; y: number } {
  const a = touches[0];
  const b = touches[1];
  const r = el.getBoundingClientRect();
  return {
    x: (a.clientX + b.clientX) / 2 - r.left,
    y: (a.clientY + b.clientY) / 2 - r.top,
  };
}

export type PinchStart = { x: number; y: number };

/**
 * Binds the gesture to `el` and returns its unbind. `touchmove` is non-passive
 * because the page's own zoom would otherwise take the gesture first.
 */
export function trackPinch(
  el: HTMLElement,
  h: PinchHandlers & { onStart?: (at: PinchStart) => void },
): () => void {
  let start = 0;
  const onStart = (e: TouchEvent) => {
    if (e.touches.length !== 2) return;
    if (h.ignore?.(e.target)) return;
    start = gap(e.touches);
    if (start > 0) h.onStart?.(midpoint(el, e.touches));
  };
  const onMove = (e: TouchEvent) => {
    if (start <= 0) return;
    if (e.touches.length !== 2) return;
    e.preventDefault();
    const now = gap(e.touches);
    if (now > 0) h.onScale(now / start);
  };
  const onEnd = (e: TouchEvent) => {
    if (start <= 0 || e.touches.length >= 2) return;
    start = 0;
    h.onRelease();
  };
  const opts = { capture: true, passive: false } as const;
  el.addEventListener("touchstart", onStart, opts);
  el.addEventListener("touchmove", onMove, opts);
  el.addEventListener("touchend", onEnd, opts);
  el.addEventListener("touchcancel", onEnd, opts);
  return () => {
    el.removeEventListener("touchstart", onStart, opts);
    el.removeEventListener("touchmove", onMove, opts);
    el.removeEventListener("touchend", onEnd, opts);
    el.removeEventListener("touchcancel", onEnd, opts);
  };
}

/**
 * A CSS magnifier cannot show more grid: under 1 it paints the same rows
 * smaller inside empty space. Only a pane that re-measures its font from the
 * scale (the mirror) has anything to show there, so it alone floors lower; the
 * size-owning pane shrinks its grid from Settings, never from a gesture.
 */
export const MAGNIFY_MIN = 1;
export const REFIT_MIN = 0.25;
export const PINCH_ZOOM_MAX = 4;

/** One ceiling for both call sites; the floor is the caller's mechanism. */
export function clampZoom(scale: number, min: number): number {
  if (!Number.isFinite(scale)) return min;
  return Math.min(PINCH_ZOOM_MAX, Math.max(min, scale));
}
