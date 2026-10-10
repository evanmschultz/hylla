/**
 * The board's home: the board with no card open, at its top. The phone's
 * board icon asks for it on every tap, whatever the board was showing, and
 * the board answers by closing what is open over it.
 */

import { useEffect, useRef } from "react";

const listeners = new Set<() => void>();

/** Asks the board to show its home. */
export function goBoardHome(): void {
  for (const l of listeners) l();
}

/** While mounted, `run` answers every ask for the board's home. */
export function useBoardHome(run: () => void): void {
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
