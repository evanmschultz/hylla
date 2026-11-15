import { useState } from "react";

/**
 * `now`, or what this hook handed back last when `keep` finds the two the
 * same: a view compares what it draws from by identity, so a value made anew
 * each draw would draw everything under it again for nothing. `keep(was,
 * now)` hands back `was` only for content exactly equal to `now`, so nothing
 * kept is ever stale.
 */
export function useKept<T>(now: T, keep: (was: T, now: T) => T): T {
  const [held, setHeld] = useState(now);
  const next = keep(held, now);
  // Held for the next draw; React draws this one again at once, before
  // anything under it.
  if (next !== held) setHeld(next);
  return next;
}
