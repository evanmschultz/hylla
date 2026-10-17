/**
 * Back across tabs: the trail of tabs shown, so back returns to the tab on
 * show a moment before, as a browser returns to the page before.
 *
 * It sits below every screen drawn over another, so back closes an open card
 * or file first and only then changes tab. A tab closed since it was shown is
 * passed over.
 */

import { BELOW_EVERY_SCREEN, useBack } from "@/lib/back";
import { useCallback, useEffect, useRef, useState } from "react";

export interface TabTrail {
  /**
   * How to return to the tab on show now, for a screen that is about to
   * take its place: running it later shows this tab again if it is still
   * open, as a step back, and does nothing otherwise.
   */
  returnHere(): () => void;
  /**
   * The next tab shown, if `target` names it, takes the place of the tab on
   * show now, as a card's next file takes the place of the one before:
   * back from it goes where back from this one went. Any other tab shown
   * next is a step as usual, and the wish is dropped.
   */
  inPlace(target: (id: number) => boolean): void;
}

export function useTabTrail(
  activeId: number,
  setActiveId: (id: number) => void,
  isOpen: (id: number) => boolean,
): TabTrail {
  const trail = useRef<number[]>([]);
  const shown = useRef(activeId);
  // The tab a step back is going to, so arriving there is not a new step.
  const returning = useRef<number | null>(null);
  // The tab that may take the place of the one on show, by `inPlace`.
  const replacing = useRef<((id: number) => boolean) | null>(null);
  const [steps, setSteps] = useState(0);
  const open = useRef(isOpen);
  open.current = isOpen;
  const show = useRef(setActiveId);
  show.current = setActiveId;

  useEffect(() => {
    const from = shown.current;
    if (from === activeId) return;
    shown.current = activeId;
    const t = trail.current;
    const replaces = replacing.current?.(activeId) === true;
    if (returning.current === activeId) {
      if (t[t.length - 1] === activeId) t.pop();
    } else if (!replaces && t[t.length - 1] !== from) {
      t.push(from);
    }
    returning.current = null;
    replacing.current = null;
    setSteps(t.length);
  }, [activeId]);

  const stepBackTo = useCallback((id: number): boolean => {
    if (!open.current(id) || id === shown.current) return false;
    returning.current = id;
    show.current(id);
    return true;
  }, []);

  const back = useCallback(() => {
    const t = trail.current;
    while (t.length > 0) {
      const id = t.pop() as number;
      if (stepBackTo(id)) break;
    }
    setSteps(t.length);
  }, [stepBackTo]);

  useBack(back, steps > 0, BELOW_EVERY_SCREEN);

  const returnHere = useCallback(() => {
    const here = shown.current;
    return () => {
      stepBackTo(here);
    };
  }, [stepBackTo]);

  const inPlace = useCallback((target: (id: number) => boolean) => {
    replacing.current = target;
  }, []);

  return { returnHere, inPlace };
}
