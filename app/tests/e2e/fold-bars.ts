/**
 * What is wrong with the fold bars on screen, as drawn (DL-564): a bar whose
 * words or controls start so near its left edge that its focus ring would
 * touch them, or a bar reaching past the edge of a box that cuts off what
 * sticks out of it, so its ring or tint is cut. Empty when nothing is.
 *
 * Measured on every bar shown, wherever it sits, so a bar put somewhere new
 * is judged without a list of places to keep up.
 *
 * Self-contained, so it runs in a page as it is: Playwright's `evaluate`
 * and the real app's WebDriver both send its source.
 */
export function foldBarFaults(): string[] {
  // The ring is 2px wide, drawn 2px inside the bar's edge: anything nearer
  // than this touches it.
  const RING_ROOM = 6;
  const near = 0.5;
  const faults: string[] = [];
  const name = (bar: Element) =>
    bar.querySelector("[data-fold-press]")?.getAttribute("aria-label") ??
    (bar.textContent ?? "").trim().slice(0, 40);

  /** The left edges of what is drawn on the bar: words, and controls. */
  const drawnLefts = (bar: Element): number[] => {
    const lefts: number[] = [];
    const range = document.createRange();
    const walk = (el: Element) => {
      if (el.hasAttribute("data-fold-press")) return;
      if (el instanceof HTMLElement && el.hidden) return;
      const box = el.getBoundingClientRect();
      // Put out of sight, as words heard and not shown are: nothing in it
      // is drawn, whatever size its own boxes say.
      if (box.width <= 1 || box.height <= 1) return;
      if (!el.checkVisibility({ visibilityProperty: true })) return;
      if (el.matches("button, input, select, textarea, svg, [role]"))
        lefts.push(box.left);
      for (const child of el.childNodes) {
        if (child.nodeType === Node.TEXT_NODE) {
          if ((child.textContent ?? "").trim() === "") continue;
          range.selectNodeContents(child);
          for (const r of range.getClientRects())
            if (r.width > 0 && r.height > 0) lefts.push(r.left);
        } else if (child instanceof Element) {
          walk(child);
        }
      }
    };
    for (const child of bar.children) walk(child);
    return lefts;
  };

  for (const bar of document.querySelectorAll("[data-fold-bar]")) {
    if (!bar.checkVisibility({ visibilityProperty: true })) continue;
    const box = bar.getBoundingClientRect();
    if (box.width === 0 || box.height === 0) continue;
    const lefts = drawnLefts(bar);
    if (lefts.length > 0) {
      const room = Math.min(...lefts) - box.left;
      if (room < RING_ROOM - near)
        faults.push(
          `"${name(bar)}": its words or a control start ${room.toFixed(1)}px from its edge, under its focus ring`,
        );
    }
    // Every box up that cuts off what sticks out of it.
    for (let up = bar.parentElement; up !== null; up = up.parentElement) {
      const s = getComputedStyle(up);
      if (s.overflowX === "visible" && s.clipPath === "none") continue;
      const edge = up.getBoundingClientRect().left + up.clientLeft;
      if (box.left < edge - near)
        faults.push(
          `"${name(bar)}": reaches ${(edge - box.left).toFixed(1)}px past the edge of ${up.tagName.toLowerCase()}${up.id ? `#${up.id}` : ""}.${[...up.classList].slice(0, 3).join(".")}, which cuts it off`,
        );
    }
  }
  return faults;
}
