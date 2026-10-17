/**
 * Which leaves have had a screen reach their grid. A terminal the phone just
 * opened has a live link and an empty grid: only its first bytes make it a
 * terminal to read, so the cover over it waits on these, not on the link.
 */
const came = new Set<number>();
const listeners = new Set<() => void>();

function tell(): void {
  for (const cb of [...listeners]) cb();
}

/** Bytes reached `leafId`'s grid: it has a screen from now on. */
export function markLeafScreen(leafId: number): void {
  if (came.has(leafId)) return;
  came.add(leafId);
  tell();
}

/** `leafId` is gone, or starts again with an empty grid. */
export function forgetLeafScreen(leafId: number): void {
  if (came.delete(leafId)) tell();
}

export function leafHasScreen(leafId: number): boolean {
  return came.has(leafId);
}

export function subscribeLeafScreen(cb: () => void): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}
