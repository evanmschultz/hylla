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

/** Pins `root` to the visual viewport via CSS vars; returns the unsubscribe. */
export function trackVisualViewport(root: HTMLElement): () => void {
  const vv = window.visualViewport;
  if (!vv) return () => {};
  const apply = () => {
    const box = viewportBox(window.innerHeight, vv.height, vv.offsetTop);
    root.style.setProperty("--vv-top", `${box.top}px`);
    root.style.setProperty("--vv-height", `${box.height}px`);
    root.dataset.keyboard = box.keyboard ? "open" : "closed";
  };
  apply();
  vv.addEventListener("resize", apply);
  vv.addEventListener("scroll", apply);
  return () => {
    vv.removeEventListener("resize", apply);
    vv.removeEventListener("scroll", apply);
  };
}
