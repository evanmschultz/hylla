/**
 * iOS keeps the layout viewport full-height when the soft keyboard opens and
 * shrinks only the visual viewport, shifting it by `offsetTop`. The app shell
 * is pinned to the visual viewport so the key bar lands on the keyboard's top
 * edge instead of behind it.
 */
export type ViewportBox = { top: number; height: number; keyboard: boolean };

/** A shrink smaller than this is browser chrome settling, not a keyboard. */
const KEYBOARD_MIN = 120;

export function viewportBox(
  layoutHeight: number,
  visualHeight: number,
  visualOffsetTop: number,
): ViewportBox {
  const height = Math.max(0, Math.round(visualHeight));
  return {
    top: Math.max(0, Math.round(visualOffsetTop)),
    height,
    keyboard: layoutHeight - height > KEYBOARD_MIN,
  };
}

/**
 * True once `trackVisualViewport` owns the document root: the shell then ends
 * at the keyboard's top edge, so nothing inside it needs to float onto it.
 */
export function shellPinnedToVisualViewport(): boolean {
  return document.documentElement.dataset.keyboard !== undefined;
}

/**
 * WebKit scrolls the LAYOUT viewport to bring a focused field above the
 * keyboard, and does it even where the document has nothing to scroll. The
 * shell is fixed to the layout viewport, so that scroll drags the whole app —
 * header, terminal and key bar — out from under the visual viewport that
 * `--vv-top` pinned it to. Returning to zero is what keeps the two agreeing.
 */
function pinLayoutViewport(): () => void {
  const home = () => {
    if (window.scrollX !== 0 || window.scrollY !== 0) window.scrollTo(0, 0);
  };
  home();
  window.addEventListener("scroll", home, true);
  return () => window.removeEventListener("scroll", home, true);
}

/**
 * Pins `root` to the visual viewport via CSS vars; returns the unsubscribe.
 * iOS fires resize and scroll together for one keyboard animation, so the
 * write is coalesced to one per frame and skipped when the box is unchanged:
 * two writes for one movement race each other through every observer below.
 */
export function trackVisualViewport(root: HTMLElement): () => void {
  const unpin = pinLayoutViewport();
  const vv = window.visualViewport;
  if (!vv) return unpin;
  let frame = 0;
  let last = "";
  const write = () => {
    frame = 0;
    const box = viewportBox(window.innerHeight, vv.height, vv.offsetTop);
    const next = `${box.top}/${box.height}/${box.keyboard}`;
    if (next === last) return;
    last = next;
    root.style.setProperty("--vv-top", `${box.top}px`);
    root.style.setProperty("--vv-height", `${box.height}px`);
    root.dataset.keyboard = box.keyboard ? "open" : "closed";
  };
  const schedule = () => {
    if (frame === 0) frame = requestAnimationFrame(write);
  };
  write();
  vv.addEventListener("resize", schedule);
  vv.addEventListener("scroll", schedule);
  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    unpin();
    vv.removeEventListener("resize", schedule);
    vv.removeEventListener("scroll", schedule);
  };
}
