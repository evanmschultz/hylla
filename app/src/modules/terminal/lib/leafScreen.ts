/**
 * Which leaves have had a screen drawn on their grid. A terminal the phone
 * just opened has a live link and an empty grid: only its first bytes, drawn,
 * make it a terminal to read, so the cover over it waits on these, not on the
 * link, and not on bytes that arrived but are not on screen yet.
 */

/** What of a grid {@link whenPainted} needs. */
export type Paintable = {
  write(data: Uint8Array, callback?: () => void): void;
  onRender(listener: () => void): { dispose(): void };
};

const NOTHING = new Uint8Array(0);

/**
 * Calls `painted` once `term` has drawn everything written to it before this
 * call: parsing is not drawing, and xterm paints a frame after it parses.
 * Returns a cancel.
 */
export function whenPainted(term: Paintable, painted: () => void): () => void {
  let live = true;
  let render: { dispose(): void } | null = null;
  // Rides the write queue, so it runs after what was written before it.
  term.write(NOTHING, () => {
    if (!live) return;
    render = term.onRender(() => {
      render?.dispose();
      render = null;
      if (!live) return;
      live = false;
      painted();
    });
  });
  return () => {
    live = false;
    render?.dispose();
    render = null;
  };
}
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
