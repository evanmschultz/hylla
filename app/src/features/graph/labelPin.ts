/**
 * Whether a point's label is pinned: only the selected point is. The pointer
 * passing over a point never pins a name, so no hover argument exists.
 */
export function isPinnedLabel(
  index: number,
  selectedIndex: number | undefined,
): boolean {
  return index === selectedIndex;
}
