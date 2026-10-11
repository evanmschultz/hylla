import type { Terminal } from "@xterm/xterm";

/**
 * xterm 6.0.0 binds no touch event, so a finger on a phone terminal scrolled
 * nothing of the terminal's own: not its scrollback, and not a full-screen
 * program's history, which only a wheel reaches. A drag here becomes what a
 * desktop wheel is, one row per row of travel.
 */

/**
 * Marks an element whose drags are its own. The page's selection keeper
 * (`mobile/selectionDrag.ts`) stops moves before they reach their target, and
 * must leave these alone.
 */
export const OWN_DRAG_ATTR = "data-own-drag";

/** A finger drifting less than this is a tap or a long-press, not a drag. */
const SLOP_PX = 10;
/** Slower than this at lift-off, the view stops where the finger left it. */
const FLING_MIN = 0.3;
/** Speed kept per 16 ms of glide; lower stops sooner. */
const FLING_KEEP = 0.95;
const FLING_STOP = 0.02;
/** A scroll left over that is under a pixel is rounding, not travel. */
const ROUNDING_PX = 1;

/** Whole rows in `carry + px` of travel, and the part of a row left over. */
export function takeRows(
  carry: number,
  px: number,
  rowHeight: number,
): { rows: number; carry: number } {
  if (!(rowHeight > 0)) return { rows: 0, carry: 0 };
  const total = carry + px;
  const rows = Math.trunc(total / rowHeight);
  return { rows, carry: total - rows * rowHeight };
}

/**
 * Moves the terminal's history by `rows`; positive is back in time. On the
 * normal screen that is xterm's own scrollback. On the alternate screen there
 * is none: the program holds its history, so it is sent what a wheel sends —
 * a mouse report where the program asked for the wheel, else arrow keys —
 * through xterm's own wheel handling, which knows the encoding in force.
 */
export function scrollHistory(
  term: Terminal,
  rows: number,
  at: { x: number; y: number },
): void {
  if (rows === 0) return;
  if (term.buffer.active.type === "normal") {
    term.scrollLines(-rows);
    return;
  }
  const el = term.element;
  if (!el) return;
  // A report names a cell, so the point must lie on the grid.
  const grid = (
    el.querySelector(".xterm-screen") ?? el
  ).getBoundingClientRect();
  const clientX = Math.min(grid.right - 1, Math.max(grid.left + 1, at.x));
  const clientY = Math.min(grid.bottom - 1, Math.max(grid.top + 1, at.y));
  // One event is one step to the program, however far it says it moved.
  const steps = Math.min(Math.abs(rows), term.rows);
  for (let i = 0; i < steps; i++) {
    el.dispatchEvent(
      new WheelEvent("wheel", {
        deltaY: rows > 0 ? -1 : 1,
        deltaMode: WheelEvent.DOM_DELTA_LINE,
        clientX,
        clientY,
        bubbles: true,
        cancelable: true,
      }),
    );
  }
}

export type TouchScrollTarget = {
  /** The pane the grid overflows inside, when it does; it scrolls first. */
  scroller?: () => HTMLElement | null;
  /**
   * The furthest down the pane goes, in CSS px: the grid's last row at the
   * pane's bottom edge. The pane's own scroll height is not that: what the
   * terminal keeps beside its grid can reach far below it, and a drag would
   * spend itself on the empty space there and never reach the history.
   */
  reach?: () => number;
  term: () => Terminal | null | undefined;
  /** Height of one row as drawn, in CSS px. */
  rowHeight: () => number;
  /**
   * True from the moment a touch becomes a drag until the view stops moving,
   * its glide included: a cover over the grid gives way to the rows while
   * they are being read (DL-526).
   */
  onDrag?: (dragging: boolean) => void;
  /**
   * True where a finger belongs to something else: the handle of selected
   * text, which a drag widens. Asked as the finger lands and again as it
   * starts to move, since a long-press selects while the finger is down.
   */
  yields?: (at: { x: number; y: number }) => boolean;
};

/**
 * One-finger drags on `el` scroll the pane the grid sits in until it reaches
 * its end, and the terminal's history from there on. Returns the unbind.
 */
export function trackTouchScroll(
  el: HTMLElement,
  target: TouchScrollTarget,
): () => void {
  let last: { x: number; y: number; t: number } | null = null;
  let start: { x: number; y: number } | null = null;
  let dragging = false;
  let carry = 0;
  let speed = 0;
  let glide = 0;
  let moving = false;

  const report = (next: boolean) => {
    if (next === moving) return;
    moving = next;
    target.onDrag?.(next);
  };

  const move = (dx: number, dy: number, at: { x: number; y: number }) => {
    const pane = target.scroller?.() ?? null;
    let toHistory = dy;
    if (pane) {
      if (dx !== 0) pane.scrollLeft -= dx;
      const before = pane.scrollTop;
      // Never pulled back by this: a pane already past its reach stays put.
      const reach = Math.max(target.reach?.() ?? Infinity, before);
      pane.scrollTop = Math.min(before - dy, reach);
      const left = dy - (before - pane.scrollTop);
      toHistory = Math.abs(left) < ROUNDING_PX ? 0 : left;
    }
    if (toHistory === 0) return;
    const term = target.term();
    if (!term) return;
    const taken = takeRows(carry, toHistory, target.rowHeight());
    carry = taken.carry;
    scrollHistory(term, taken.rows, at);
  };

  const stopGlide = () => {
    if (glide !== 0) cancelAnimationFrame(glide);
    glide = 0;
  };

  const onStart = (e: TouchEvent) => {
    stopGlide();
    report(false);
    if (e.touches.length !== 1) {
      // A second finger is a pinch, which has its own handler.
      last = null;
      start = null;
      dragging = false;
      return;
    }
    const t = e.touches[0];
    dragging = false;
    carry = 0;
    speed = 0;
    if (target.yields?.({ x: t.clientX, y: t.clientY })) {
      last = null;
      start = null;
      return;
    }
    start = { x: t.clientX, y: t.clientY };
    last = { x: t.clientX, y: t.clientY, t: e.timeStamp };
  };

  const onMove = (e: TouchEvent) => {
    if (!last || !start || e.touches.length !== 1) return;
    const t = e.touches[0];
    if (!dragging) {
      if (Math.hypot(t.clientX - start.x, t.clientY - start.y) < SLOP_PX) {
        return;
      }
      if (target.yields?.({ x: t.clientX, y: t.clientY })) {
        last = null;
        start = null;
        return;
      }
      dragging = true;
      report(true);
    }
    if (e.cancelable) e.preventDefault();
    const dx = t.clientX - last.x;
    const dy = t.clientY - last.y;
    const dt = Math.max(1, e.timeStamp - last.t);
    // Eased, so one jittery sample at lift-off does not set the glide.
    speed = speed * 0.6 + (dy / dt) * 0.4;
    last = { x: t.clientX, y: t.clientY, t: e.timeStamp };
    move(dx, dy, { x: t.clientX, y: t.clientY });
  };

  const onEnd = (e: TouchEvent) => {
    const from = last;
    const was = dragging;
    last = null;
    start = null;
    dragging = false;
    // A drag is not a tap: left alone, the browser makes a click of its lift,
    // and a click on the "has control" cover takes the terminal.
    if (was && e.cancelable) e.preventDefault();
    if (
      !was ||
      !from ||
      e.touches.length !== 0 ||
      Math.abs(speed) < FLING_MIN
    ) {
      report(false);
      return;
    }
    let v = speed;
    let then = performance.now();
    const at = { x: from.x, y: from.y };
    const step = (now: number) => {
      const dt = Math.min(48, now - then);
      then = now;
      move(0, v * dt, at);
      v *= FLING_KEEP ** (dt / 16);
      glide = Math.abs(v) < FLING_STOP ? 0 : requestAnimationFrame(step);
      if (glide === 0) report(false);
    };
    glide = requestAnimationFrame(step);
  };

  const opts = { passive: false } as const;
  el.setAttribute(OWN_DRAG_ATTR, "");
  el.addEventListener("touchstart", onStart, opts);
  el.addEventListener("touchmove", onMove, opts);
  el.addEventListener("touchend", onEnd, opts);
  el.addEventListener("touchcancel", onEnd, opts);
  return () => {
    stopGlide();
    report(false);
    el.removeAttribute(OWN_DRAG_ATTR);
    el.removeEventListener("touchstart", onStart);
    el.removeEventListener("touchmove", onMove);
    el.removeEventListener("touchend", onEnd);
    el.removeEventListener("touchcancel", onEnd);
  };
}
