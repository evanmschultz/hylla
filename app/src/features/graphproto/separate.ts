/**
 * Pushes points apart until no two are closer than `gap`.
 *
 * The force layout's collision keeps points apart only while it runs, and it
 * stops early on a graph that has settled enough. A circle with its name under
 * it needs a hard guarantee, so this runs once on the settled positions.
 */
export function separate(
  positions: Float32Array,
  gap: number,
  rounds = 80,
): Float32Array {
  const out = Float32Array.from(positions);
  const n = out.length / 2;
  for (let round = 0; round < rounds; round += 1) {
    let moved = false;
    for (let i = 0; i < n; i += 1) {
      for (let j = i + 1; j < n; j += 1) {
        let dx = out[j * 2] - out[i * 2];
        let dy = out[j * 2 + 1] - out[i * 2 + 1];
        let d = Math.hypot(dx, dy);
        if (d >= gap) continue;
        if (d === 0) {
          // Two points on one spot: part them along a direction their indices pick.
          dx = Math.cos(i + j);
          dy = Math.sin(i + j);
          d = 1;
        }
        const push = (gap - d) / 2 / d;
        out[i * 2] -= dx * push;
        out[i * 2 + 1] -= dy * push;
        out[j * 2] += dx * push;
        out[j * 2 + 1] += dy * push;
        moved = true;
      }
    }
    if (!moved) break;
  }
  return out;
}

/**
 * Scales a layout about its centre so a typical point's nearest neighbour sits
 * `target` away. The forces decide the shape; this decides the size, so a
 * picture drawn with names on it has room for them whatever scale the forces
 * settled at.
 */
export function spread(positions: Float32Array, target: number): Float32Array {
  const n = positions.length / 2;
  if (n < 2) return Float32Array.from(positions);
  const nearest: number[] = [];
  let cx = 0;
  let cy = 0;
  for (let i = 0; i < n; i += 1) {
    cx += positions[i * 2] / n;
    cy += positions[i * 2 + 1] / n;
    let best = Number.POSITIVE_INFINITY;
    for (let j = 0; j < n; j += 1) {
      if (i === j) continue;
      best = Math.min(
        best,
        Math.hypot(
          positions[j * 2] - positions[i * 2],
          positions[j * 2 + 1] - positions[i * 2 + 1],
        ),
      );
    }
    nearest.push(best);
  }
  nearest.sort((a, b) => a - b);
  const typical = nearest[Math.floor(n / 2)] || 1;
  const k = target / typical;
  const out = new Float32Array(positions.length);
  for (let i = 0; i < n; i += 1) {
    out[i * 2] = cx + (positions[i * 2] - cx) * k;
    out[i * 2 + 1] = cy + (positions[i * 2 + 1] - cy) * k;
  }
  return out;
}

/**
 * Room for a name under every circle. Linked points keep the shape the forces
 * gave them, scaled and pushed apart to `gap`; points linked to nothing would
 * drift to the edge of the space and shrink everything else to fit, so they sit
 * in rows under the rest, as they do in Flow.
 */
export function roomForNames(
  positions: Float32Array,
  linked: readonly boolean[],
  gap: number,
  /** Which way y runs down the screen: 1, or -1 when the space's y grows upward. */
  down: 1 | -1 = 1,
): Float32Array {
  const n = positions.length / 2;
  const on: number[] = [];
  const off: number[] = [];
  for (let i = 0; i < n; i += 1) (linked[i] ? on : off).push(i);
  const pick = Float32Array.from(
    on.flatMap((i) => [positions[i * 2], positions[i * 2 + 1]]),
  );
  const placed = separate(spread(pick, gap * 1.1), gap);
  const out = new Float32Array(positions.length);
  let left = Number.POSITIVE_INFINITY;
  let right = Number.NEGATIVE_INFINITY;
  let bottom = Number.NEGATIVE_INFINITY;
  let cx = 0;
  on.forEach((i, k) => {
    const x = placed[k * 2];
    const y = placed[k * 2 + 1];
    out[i * 2] = x;
    out[i * 2 + 1] = y;
    left = Math.min(left, x);
    right = Math.max(right, x);
    bottom = Math.max(bottom, y * down);
    cx += x / on.length;
  });
  if (on.length === 0) {
    left = 0;
    right = gap * 8;
    bottom = -gap;
    cx = gap * 4;
  }
  const perRow = Math.max(1, Math.floor((right - left) / gap) + 1);
  const rowWidth = (Math.min(perRow, off.length) - 1) * gap;
  off.forEach((i, k) => {
    out[i * 2] = cx - rowWidth / 2 + (k % perRow) * gap;
    out[i * 2 + 1] =
      down * (bottom + gap * (1.5 + Math.floor(k / perRow) * 0.8));
  });
  return out;
}

/** The closest two points come, for tests and checks. */
export function closest(positions: Float32Array): number {
  let best = Number.POSITIVE_INFINITY;
  const n = positions.length / 2;
  for (let i = 0; i < n; i += 1)
    for (let j = i + 1; j < n; j += 1)
      best = Math.min(
        best,
        Math.hypot(
          positions[j * 2] - positions[i * 2],
          positions[j * 2 + 1] - positions[i * 2 + 1],
        ),
      );
  return best;
}
