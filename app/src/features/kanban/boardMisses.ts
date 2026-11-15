/**
 * The board's misses (reads that failed with the link up, `BoardReadState`)
 * as the board page hands them to an open card. While the board cannot be
 * read every poll is a miss, once a second; only a send waiting on the next
 * read needs each one. So the page hands a live count that only a waiting
 * box listens to, and nothing else on the card is drawn again for a miss.
 */

import type { BoardReadState } from "@/lib/boardReader";
import { useLayoutEffect, useRef, useSyncExternalStore } from "react";

/** The board's misses as they come, for the parts that wait on a read. */
export class MissCount {
  private n: number;
  private readonly heard = new Set<() => void>();

  constructor(n: number) {
    this.n = n;
  }

  readonly count = (): number => this.n;

  readonly subscribe = (onChange: () => void): (() => void) => {
    this.heard.add(onChange);
    return () => {
      this.heard.delete(onChange);
    };
  };

  set(n: number): void {
    if (n === this.n) return;
    this.n = n;
    for (const heard of [...this.heard]) heard();
  }
}

/** Misses as a card takes them: a count, or the page's live one. */
export type Misses = number | MissCount;

/** `now` differs from `was` in its misses alone, if at all. */
export function onlyMissesMoved(
  was: BoardReadState,
  now: BoardReadState,
): boolean {
  return (Object.keys(now) as (keyof BoardReadState)[]).every(
    (k) => k === "misses" || Object.is(was[k], now[k]),
  );
}

const NOT_HEARD = () => () => {};

/**
 * The counts a send waits on. A live count reads 0 while not `waiting`, so a
 * miss then draws nothing: nothing compares it until a send waits. `now`
 * gives the counts as they stand when a send gives up, which can be after
 * the render that started it.
 */
export function useWaitCounts(
  reads: number,
  misses: Misses,
  waiting: boolean,
): [number, () => { reads: number; misses: number }] {
  const live = typeof misses === "number" ? null : misses;
  const shown = useSyncExternalStore(live?.subscribe ?? NOT_HEARD, () =>
    live === null ? (misses as number) : waiting ? live.count() : 0,
  );
  const latest = useRef({ reads, misses: shown });
  useLayoutEffect(() => {
    latest.current = { reads, misses: shown };
  });
  const now = () => ({
    reads: latest.current.reads,
    misses: live === null ? latest.current.misses : live.count(),
  });
  return [shown, now];
}
