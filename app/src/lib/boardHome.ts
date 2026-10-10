/**
 * The board's home: the board with no card open, at its top. The board's
 * icon asks for it on every press, the phone's bottom bar and the desktop
 * sidebar's rail alike, whatever the board was showing, and the board answers
 * by closing what is open over it.
 */

import { useEffect, useRef } from "react";

/** One board's answer: whether it had to move to show its home. */
type Listener = () => boolean;

const listeners = new Set<Listener>();

/**
 * Asks the board to show its home.
 *
 * @returns whether a board moved: a card or a new card closed, its search
 *   closed, or its top scrolled back into view. `false` when the board was
 *   already home, or none is mounted.
 */
export function goBoardHome(): boolean {
  let moved = false;
  for (const l of listeners) if (l()) moved = true;
  return moved;
}

/** While mounted, `run` answers every ask for the board's home. */
export function useBoardHome(run: () => boolean): void {
  const latest = useRef(run);
  latest.current = run;
  useEffect(() => {
    const l = () => latest.current();
    listeners.add(l);
    return () => {
      listeners.delete(l);
    };
  }, []);
}
