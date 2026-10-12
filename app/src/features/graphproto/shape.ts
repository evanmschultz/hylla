/**
 * Fits a settled force layout to the shape of the canvas it is drawn on.
 *
 * Forces settle into a round picture, and a fit to a wide (or tall) canvas
 * then leaves the long sides empty. Each group (a section, a crate) is moved
 * whole, so its own shape and every distance inside it stay as the forces left
 * them; only the space between groups grows, along the canvas's long side.
 */

/** The most a gap between groups is widened: past it, lines between groups run long and flat. */
export const MAX_SPREAD = 3;
/** A picture this close to the canvas's shape is left as it is. */
const CLOSE_ENOUGH = 0.05;
const ROUNDS = 40;

/**
 * `positions` with each group moved along the canvas's long side so the
 * picture's bounds take `aspect` (width over height), or as close as
 * `MAX_SPREAD` allows. A point with no group is a group of its own. Points
 * `counts` leaves out neither move nor count toward the bounds.
 */
export function spreadToShape(
  positions: ArrayLike<number>,
  groupOf: (index: number) => number | undefined,
  aspect: number,
  counts: (index: number) => boolean = () => true,
): Float32Array {
  const out = Float32Array.from(positions);
  const n = out.length / 2;
  if (n < 2 || !(aspect > 0) || !Number.isFinite(aspect)) return out;

  const finite = (i: number) =>
    counts(i) && Number.isFinite(out[i * 2]) && Number.isFinite(out[i * 2 + 1]);
  const key = (i: number) => {
    const g = groupOf(i);
    return g === undefined ? `p${i}` : `g${g}`;
  };
  const sum = new Map<string, { x: number; y: number; count: number }>();
  const keys: string[] = [];
  for (let i = 0; i < n; i += 1) {
    keys.push(key(i));
    if (!finite(i)) continue;
    const s = sum.get(keys[i]) ?? { x: 0, y: 0, count: 0 };
    s.x += out[i * 2];
    s.y += out[i * 2 + 1];
    s.count += 1;
    sum.set(keys[i], s);
  }
  // Each point's group centre, and the middle of all the centres.
  const centreOf = new Float64Array(n * 2).fill(Number.NaN);
  for (let i = 0; i < n; i += 1) {
    const s = sum.get(keys[i]);
    if (s === undefined || !finite(i)) continue;
    centreOf[i * 2] = s.x / s.count;
    centreOf[i * 2 + 1] = s.y / s.count;
  }
  const mids = [0, 0];
  for (const s of sum.values()) {
    mids[0] += s.x / s.count / sum.size;
    mids[1] += s.y / s.count / sum.size;
  }

  const extent = (axis: 0 | 1, spread: number) => {
    let lo = Number.POSITIVE_INFINITY;
    let hi = Number.NEGATIVE_INFINITY;
    const mid = mids[axis];
    for (let i = 0; i < n; i += 1) {
      const cv = centreOf[i * 2 + axis];
      if (Number.isNaN(cv)) continue;
      const moved = mid + (cv - mid) * spread + (out[i * 2 + axis] - cv);
      lo = Math.min(lo, moved);
      hi = Math.max(hi, moved);
    }
    return { size: hi - lo, mid };
  };
  const width = extent(0, 1).size;
  const height = extent(1, 1).size;
  if (!(width > 0) || !(height > 0)) return out;
  const now = width / height;
  if (Math.abs(now / aspect - 1) <= CLOSE_ENOUGH) return out;

  // Widen the narrow side of the picture: the long side of the canvas.
  const axis: 0 | 1 = now < aspect ? 0 : 1;
  const other = axis === 0 ? height : width;
  const want = axis === 0 ? aspect * other : other / aspect;
  let lo = 1;
  let hi = MAX_SPREAD;
  if (extent(axis, hi).size > want)
    for (let r = 0; r < ROUNDS; r += 1) {
      const m = (lo + hi) / 2;
      if (extent(axis, m).size < want) lo = m;
      else hi = m;
    }
  const spread = hi;
  const mid = mids[axis];
  for (let i = 0; i < n; i += 1) {
    const cv = centreOf[i * 2 + axis];
    if (Number.isNaN(cv)) continue;
    out[i * 2 + axis] += (cv - mid) * (spread - 1);
  }
  return out;
}

/**
 * `positions` with the points `aside` names (in that order) set in rows
 * `spacing` apart under the rest, as wide as the rest. `down` is the sign of
 * a step down the screen in these positions. Returns where the block starts:
 * its first point, to name it above.
 */
export function setAside(
  positions: ArrayLike<number>,
  aside: readonly number[],
  spacing: number,
  down: 1 | -1,
): { positions: Float32Array; first: [number, number] | null } {
  const out = Float32Array.from(positions);
  const n = out.length / 2;
  const away = new Set(aside);
  let left = Number.POSITIVE_INFINITY;
  let right = Number.NEGATIVE_INFINITY;
  let low = Number.NEGATIVE_INFINITY;
  for (let i = 0; i < n; i += 1) {
    const x = out[i * 2];
    const y = out[i * 2 + 1] * down;
    if (away.has(i) || !Number.isFinite(x) || !Number.isFinite(y)) continue;
    left = Math.min(left, x);
    right = Math.max(right, x);
    low = Math.max(low, y);
  }
  if (aside.length === 0 || !Number.isFinite(low) || !(spacing > 0))
    return { positions: out, first: null };
  const perRow = Math.max(1, Math.floor((right - left) / spacing) + 1);
  // A row of the block is centred under the rest; a short last row too.
  aside.forEach((i, k) => {
    const row = Math.floor(k / perRow);
    const inRow = Math.min(perRow, aside.length - row * perRow);
    const start = (left + right) / 2 - ((inRow - 1) * spacing) / 2;
    out[i * 2] = start + (k % perRow) * spacing;
    // Three rows down: room for the last names above and the block's own name.
    out[i * 2 + 1] = (low + spacing * (3 + row)) * down;
  });
  return { positions: out, first: [out[aside[0] * 2], out[aside[0] * 2 + 1]] };
}
