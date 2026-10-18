/**
 * The single tap that shows or hides an open file's controls, as in Photos
 * (DL-677 item 1).
 *
 * Only a plain tap counts: not a swipe or a pan (the finger moved), not a
 * hold (it stayed down), not a pinch (two fingers), not a press on a control
 * or a link, and not either half of a double tap, which zooms. A tap is
 * therefore answered only once the time for a second tap has passed.
 */

/** A finger that moves further than this is panning, not tapping. */
export const TAP_MOVE_PX = 10;
/** A finger held longer than this is holding, not tapping. */
export const TAP_HOLD_MS = 350;
/** A second tap within this long makes a double tap. */
export const DOUBLE_TAP_MS = 300;

/** What a tap on is the control's, never the file's. */
const CONTROL =
  'a[href], button, input, textarea, select, summary, label, [role="button"], [role="link"], [role="checkbox"], [role="switch"], [role="tab"], [role="menuitem"], [role="slider"]';

/**
 * Calls `onTap` for each single tap on `root`; returns the unsubscribe.
 * `setTimeout` is the clock that waits out a double tap; a test passes its
 * own.
 */
export function trackTap(
  root: HTMLElement,
  onTap: () => void,
  clock: Pick<typeof globalThis, "setTimeout" | "clearTimeout"> = globalThis,
): () => void {
  const down = new Set<number>();
  let start: { x: number; y: number; t: number; on: Element | null } | null =
    null;
  let many = false;
  let waiting: ReturnType<typeof setTimeout> | null = null;

  const onDown = (e: PointerEvent) => {
    down.add(e.pointerId);
    if (down.size > 1) {
      many = true;
      start = null;
      return;
    }
    many = false;
    start = {
      x: e.clientX,
      y: e.clientY,
      t: e.timeStamp,
      on: e.target instanceof Element ? e.target : null,
    };
  };
  const onMove = (e: PointerEvent) => {
    if (start === null || !down.has(e.pointerId)) return;
    if (Math.hypot(e.clientX - start.x, e.clientY - start.y) > TAP_MOVE_PX) {
      start = null;
    }
  };
  const onUp = (e: PointerEvent) => {
    down.delete(e.pointerId);
    const from = start;
    start = null;
    if (many || from === null) {
      if (down.size === 0) many = false;
      return;
    }
    const moved = Math.hypot(e.clientX - from.x, e.clientY - from.y);
    if (moved > TAP_MOVE_PX || e.timeStamp - from.t > TAP_HOLD_MS) return;
    if (from.on?.closest(CONTROL)) return;
    if (waiting !== null) {
      // The second tap of a double tap: that zooms, and shows nothing.
      clock.clearTimeout(waiting);
      waiting = null;
      return;
    }
    waiting = clock.setTimeout(() => {
      waiting = null;
      onTap();
    }, DOUBLE_TAP_MS);
  };
  const onCancel = (e: PointerEvent) => {
    down.delete(e.pointerId);
    start = null;
    if (down.size === 0) many = false;
  };
  // Capture: a view inside that keeps a pointer to itself still lets the tap
  // be seen here.
  const opts = { capture: true, passive: true } as const;
  root.addEventListener("pointerdown", onDown, opts);
  root.addEventListener("pointermove", onMove, opts);
  root.addEventListener("pointerup", onUp, opts);
  root.addEventListener("pointercancel", onCancel, opts);
  return () => {
    if (waiting !== null) clock.clearTimeout(waiting);
    root.removeEventListener("pointerdown", onDown, opts);
    root.removeEventListener("pointermove", onMove, opts);
    root.removeEventListener("pointerup", onUp, opts);
    root.removeEventListener("pointercancel", onCancel, opts);
  };
}
