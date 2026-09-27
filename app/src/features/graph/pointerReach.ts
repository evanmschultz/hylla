/**
 * True iff a pointer at client `(x, y)` lands inside `host`. A point the
 * renderer drew under a pointer-events overlay (the HUD disclosure) is drawn
 * but unreachable: the mouse event goes to the overlay and Cosmos never picks.
 */
export function pointerReachesHost(
  host: Element,
  x: number,
  y: number,
  elementAt: (x: number, y: number) => Element | null = (px, py) =>
    host.ownerDocument.elementFromPoint(px, py),
): boolean {
  const hit = elementAt(x, y);
  return hit !== null && host.contains(hit);
}
