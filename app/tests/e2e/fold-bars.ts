/**
 * What is wrong with the fold bars on screen, as drawn (DL-564): words or a
 * control so near the bar's edge that its focus ring would touch them, a
 * control drawn outside the bar, two controls on a bar touching each other
 * or its arrow, or a bar reaching past the edge of a box that cuts off what
 * sticks out of it, so its ring or tint is cut. Empty when nothing is.
 *
 * Measured on every bar shown, wherever it sits, so a bar put somewhere new
 * is judged without a list of places to keep up. Every control is measured,
 * not only the first: a row of them that cannot fit pushes the ones at its
 * far end out, and the first one stays put.
 *
 * Self-contained, so it runs in a page as it is: Playwright's `evaluate`
 * and the real app's WebDriver both send its source.
 */
export function foldBarFaults(): string[] {
  // The ring is 2px wide, drawn 2px inside the bar's edge: anything nearer
  // than this touches it.
  const RING_ROOM = 6;
  // Two things a finger or a pointer tells apart: less than this between
  // them and they read as one, or as touching.
  const CLEAR = 4;
  const near = 0.5;
  const faults: string[] = [];
  const name = (bar: Element) =>
    bar.querySelector("[data-fold-press]")?.getAttribute("aria-label") ??
    (bar.textContent ?? "").trim().slice(0, 40);
  const said = (el: Element) =>
    (
      el.getAttribute("aria-label") ??
      (el.hasAttribute("data-fold-arrow") ? "the arrow" : null) ??
      (el.textContent ?? "").trim()
    ).slice(0, 40);
  // A group's own buttons are one control: a switch's halves may meet.
  const GROUP = "fieldset, [role=group], [role=radiogroup], [role=toolbar]";
  const CONTROL =
    "button, input, select, textarea, a[href], [role=button], [role=link], [data-fold-arrow]";

  const shown = (el: Element): boolean => {
    if (el instanceof HTMLElement && el.hidden) return false;
    const box = el.getBoundingClientRect();
    // Put out of sight, as words heard and not shown are: nothing in it is
    // drawn, whatever size its own boxes say.
    if (box.width <= 1 || box.height <= 1) return false;
    return el.checkVisibility({ visibilityProperty: true });
  };

  /** What is drawn on the bar: each line of words, and each control. */
  const drawn = (bar: Element) => {
    const words: DOMRect[] = [];
    const controls: Element[] = [];
    const range = document.createRange();
    const walk = (el: Element) => {
      if (el.hasAttribute("data-fold-press")) return;
      if (!shown(el)) return;
      if (el.matches(CONTROL) || el.matches(GROUP)) controls.push(el);
      for (const child of el.childNodes) {
        if (child.nodeType === Node.TEXT_NODE) {
          if ((child.textContent ?? "").trim() === "") continue;
          range.selectNodeContents(child);
          for (const r of range.getClientRects())
            if (r.width > 0 && r.height > 0) words.push(r);
        } else if (child instanceof Element) {
          walk(child);
        }
      }
    };
    for (const child of bar.children) walk(child);
    return { words, controls };
  };

  for (const bar of document.querySelectorAll("[data-fold-bar]")) {
    if (!bar.checkVisibility({ visibilityProperty: true })) continue;
    const box = bar.getBoundingClientRect();
    if (box.width === 0 || box.height === 0) continue;
    const { words, controls } = drawn(bar);
    const lefts = [
      ...words.map((r) => r.left),
      ...controls.map((c) => c.getBoundingClientRect().left),
    ];
    if (lefts.length > 0) {
      const room = Math.min(...lefts) - box.left;
      if (room < RING_ROOM - near)
        faults.push(
          `"${name(bar)}": its words or a control start ${room.toFixed(1)}px from its edge, under its focus ring`,
        );
    }
    for (const c of controls) {
      const r = c.getBoundingClientRect();
      const right = box.right - r.right;
      const out = Math.max(
        box.left - r.left,
        r.right - box.right,
        box.top - r.top,
        r.bottom - box.bottom,
      );
      if (out > near)
        faults.push(
          `"${name(bar)}": "${said(c)}" is drawn ${out.toFixed(1)}px outside the bar`,
        );
      else if (right < RING_ROOM - near)
        faults.push(
          `"${name(bar)}": "${said(c)}" ends ${right.toFixed(1)}px from its right edge, under its focus ring`,
        );
    }
    // Each control, a group counted once, clear of every other and of the
    // arrow.
    const units = controls.filter(
      (c) =>
        !controls.some((o) => o !== c && o.contains(c) && o.matches(GROUP)),
    );
    for (let i = 0; i < units.length; i++) {
      for (let j = i + 1; j < units.length; j++) {
        const a = units[i];
        const b = units[j];
        if (a.contains(b) || b.contains(a)) continue;
        const ra = a.getBoundingClientRect();
        const rb = b.getBoundingClientRect();
        const apart = Math.max(
          rb.left - ra.right,
          ra.left - rb.right,
          rb.top - ra.bottom,
          ra.top - rb.bottom,
        );
        if (apart < CLEAR - near)
          faults.push(
            `"${name(bar)}": "${said(a)}" and "${said(b)}" are ${apart.toFixed(1)}px apart, touching`,
          );
      }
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
