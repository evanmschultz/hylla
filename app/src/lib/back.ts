/**
 * Back: return to the screen you were on a moment before.
 *
 * Every screen drawn over another (a sheet, a dialog, a file viewer) registers
 * how to close itself while it is open. Back closes the one on top, by the
 * same path its own close button takes, so focus and anything the close does
 * happen exactly as they would for a tap on it.
 *
 * Under the screens drawn over others sits the tab trail: with nothing drawn
 * over, back returns to the tab shown a moment before, as a browser returns
 * to the page before.
 *
 * On the phone, a swipe in from the left edge is back, as in a browser.
 */

import { trackBackSwipe } from "@/mobile/backSwipe";
import { useEffect, useRef, useState } from "react";

interface Step {
  order: number;
  run: () => void;
}

const steps: Step[] = [];
let drawn = 0;

/**
 * A place in the stack, taken when a screen is first drawn. React runs a
 * child's effects before its parent's, so registration order can invert what
 * is on screen; the order a screen was drawn in cannot.
 */
export function nextBackOrder(): number {
  drawn += 1;
  return drawn;
}

const watchers = new Set<() => void>();

/** Has back somewhere to go: a screen drawn over another, or a tab before? */
export function canGoBack(): boolean {
  return steps.length > 0;
}

/** Tells `run` whenever a screen is drawn over another or taken away. */
export function watchBack(run: () => void): () => void {
  watchers.add(run);
  return () => watchers.delete(run);
}

function changed(): void {
  for (const w of watchers) w();
}

/** Registers `run` as back for a screen drawn at `order`; returns its removal. */
export function pushBack(order: number, run: () => void): () => void {
  const step: Step = { order, run };
  steps.push(step);
  changed();
  return () => {
    const at = steps.indexOf(step);
    if (at >= 0) steps.splice(at, 1);
    changed();
  };
}

/** Closes the screen on top. `false` when no screen is drawn over another. */
export function goBack(): boolean {
  let top: Step | undefined;
  for (const s of steps) if (top === undefined || s.order > top.order) top = s;
  if (top === undefined) return false;
  top.run();
  return true;
}

/**
 * The place of the tab trail: below every screen drawn over another, which
 * all take places from 1 up.
 */
export const BELOW_EVERY_SCREEN = 0;

/**
 * While `active`, back runs `run`. The latest `run` is used, so a caller may
 * pass a fresh closure every render. `order` is the place in the stack; by
 * default, the place of a screen drawn now.
 */
export function useBack(run: () => void, active = true, order?: number): void {
  const [drawnAt] = useState(() => order ?? nextBackOrder());
  const latest = useRef(run);
  latest.current = run;
  useEffect(() => {
    if (!active) return;
    return pushBack(drawnAt, () => latest.current());
  }, [active, drawnAt]);
}

/**
 * Installs the left-edge back swipe for the life of the calling component.
 * The app's ONE listener: every screen that answers back registers above, so
 * no screen installs a swipe of its own and one swipe is one step back.
 */
export function useBackSwipe(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return;
    return trackBackSwipe(document, () => {
      goBack();
    });
  }, [enabled]);
}
