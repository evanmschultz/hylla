export type Rect = {
  left: number;
  right: number;
  top: number;
  bottom: number;
};

/** A tall control must not disguise several text lines as one compact row. */
export function compactLayout(
  bounds: Rect,
  controls: readonly Rect[],
  rowHeight: number,
  gap: number,
  padding: number,
  lines = 2,
): { rows: number; overlap: boolean; contained: boolean; bounded: boolean } {
  const visible = controls.filter((r) => r.right > r.left && r.bottom > r.top);
  const bands: { top: number; bottom: number }[] = [];
  for (const r of [...visible].sort((a, b) => a.top - b.top)) {
    const band = bands.find(
      (b) => r.top < b.bottom - 1 && r.bottom > b.top + 1,
    );
    if (band) {
      band.top = Math.max(band.top, r.top);
      band.bottom = Math.min(band.bottom, r.bottom);
    } else bands.push({ top: r.top, bottom: r.bottom });
  }
  return {
    rows: bands.length,
    overlap: visible.some((a, i) =>
      visible
        .slice(i + 1)
        .some(
          (b) =>
            Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
            Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1,
        ),
    ),
    contained:
      visible.length > 0 &&
      visible.every(
        (r) =>
          r.left >= bounds.left &&
          r.right <= bounds.right &&
          r.top >= bounds.top &&
          r.bottom <= bounds.bottom,
      ),
    bounded:
      visible.length > 0 &&
      rowHeight > 0 &&
      visible.every((r) => r.bottom - r.top <= rowHeight + 1) &&
      bounds.bottom - bounds.top <=
        lines * rowHeight + (lines - 1) * gap + padding + 1,
  };
}
