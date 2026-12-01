/**
 * A spatial index over one flow layout, built once per layout, so a pan or a
 * zoom costs what is in view, not the size of the graph.
 *
 * Boxes: each level is a band along the flow, and the boxes of one level are
 * sorted across it; a view finds its bands, then its boxes in each band, by
 * binary search. Edges and trunks: each drawn run is kept in every slab (a
 * strip about one level wide, along the flow) that its bounds reach. Inside a
 * slab, runs are grouped by how far they reach across, in powers of two, and
 * each group is sorted by its across start. A view reads only its slabs, and
 * in each group only the runs that start at most that group's longest reach
 * before it: so one run that spans the whole flow costs one look, not a scan
 * of its slab. Blocks: sorted across, as one list.
 *
 * "In view" means the item's bounds touch the rectangle, edges included. A
 * run's bounds hold its drawn line too: traceRun keeps every curve between
 * the two ends of its step, and rounds a corner inside it.
 */

import type { Rect } from "./flowView";
import type { PackedLevelLayoutResult } from "./layout/levelLayout";

/** The parts of a layout result the surface reads. */
export type FlowLayout = PackedLevelLayoutResult;

export interface FlowIndex {
  readonly layout: FlowLayout;
  readonly boxWidth: ArrayLike<number>;
  readonly boxHeight: ArrayLike<number>;
  /** Levels by their band's start along the flow. */
  readonly bandOrder: Int32Array;
  readonly bandStart: Float64Array;
  /** The furthest band end so far, in bandOrder. */
  readonly bandReach: Float64Array;
  readonly bandEnd: Float64Array;
  /** Boxes by level (CSR), each level sorted across. */
  readonly levelStart: Int32Array;
  readonly levelNodes: Int32Array;
  readonly nodeAcross0: Float64Array;
  readonly nodeAcrossReach: Float64Array;
  /** Drawn runs: edge k as k, trunk t as -1 - t, with bounds. */
  readonly runIds: Int32Array;
  readonly runAlong0: Float64Array;
  readonly runAlong1: Float64Array;
  readonly runAcross0: Float64Array;
  readonly runAcross1: Float64Array;
  /** Slabs along the flow, each a CSR list of runs, by reach group then across start. */
  readonly slabOrigin: number;
  readonly slabWidth: number;
  readonly slabStart: Int32Array;
  readonly slabRuns: Int32Array;
  /** The across start of each entry in slabRuns. */
  readonly slabKey: Float64Array;
  /** Where group g of slab s starts in slabRuns: at s * groups + g. */
  readonly slabGroupStart: Int32Array;
  /** The longest across reach of any run in each group. */
  readonly groupReach: Float64Array;
  /** Blocks sorted across, with their bounds. */
  readonly blockOrder: Int32Array;
  readonly blockAlong0: Float64Array;
  readonly blockAlong1: Float64Array;
  /** Across starts in blockOrder. */
  readonly blockSortedAcross0: Float64Array;
  readonly blockAcross1: Float64Array;
  readonly blockReach: Float64Array;
  /** One mark per run, so a run seen in two slabs is listed once. */
  readonly seen: Uint32Array;
  query: number;
  /** How many runs the last query looked at, to keep its cost in view. */
  scanned: number;
  /** How many level bands and boxes the last query looked at. */
  visited: number;
}

/**
 * An index without the layout and the box sizes it was built over: what the
 * layout worker sends back beside a layout, so the page never builds it.
 */
export type FlowIndexParts = Omit<
  FlowIndex,
  "layout" | "boxWidth" | "boxHeight"
>;

export function flowIndexParts(index: FlowIndex): FlowIndexParts {
  const { layout: _layout, boxWidth: _w, boxHeight: _h, ...parts } = index;
  return parts;
}

/** The distinct buffers under an index's arrays: a transfer lists each once. */
export function flowIndexBuffers(parts: FlowIndexParts): ArrayBuffer[] {
  const buffers = new Set<ArrayBuffer>();
  for (const value of Object.values(parts)) {
    if (ArrayBuffer.isView(value)) buffers.add(value.buffer as ArrayBuffer);
  }
  return [...buffers];
}

/**
 * The index again, over the layout and the box sizes it was built from. It
 * gets marks and a query count of its own: another index joined from the same
 * parts would leave marks its count meets again, and its queries would skip
 * those runs.
 */
export function joinFlowIndex(
  parts: FlowIndexParts,
  layout: FlowLayout,
  boxWidth: ArrayLike<number>,
  boxHeight: ArrayLike<number>,
): FlowIndex {
  return {
    ...parts,
    seen: new Uint32Array(parts.seen.length),
    query: 0,
    layout,
    boxWidth,
    boxHeight,
  };
}

/** What touches a rectangle: indices into the layout, boxes in level then across order. */
export interface Visible {
  readonly nodes: number[];
  readonly edges: number[];
  readonly trunks: number[];
  readonly blocks: number[];
}

/**
 * The points edge k draws itself, as pair indices [from, to) into
 * layout.points: its own points, from where it leaves its trunk (or its
 * start) to its end. Null for an edge with fewer than two.
 */
export function edgeRun(
  layout: FlowLayout,
  k: number,
): [number, number] | null {
  const from = layout.pointStart[k];
  const end = layout.pointStart[k + 1];
  return end - from >= 2 ? [from, end] : null;
}

/** First index in [from, to) whose value is above v; to when none. */
function firstAbove(
  values: Float64Array,
  from: number,
  to: number,
  v: number,
): number {
  let lo = from;
  let hi = to;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (values[mid] > v) hi = mid;
    else lo = mid + 1;
  }
  return lo;
}

/** First index in [from, to) whose value is at least v; to when none. */
function firstAtLeast(
  values: Float64Array,
  from: number,
  to: number,
  v: number,
): number {
  let lo = from;
  let hi = to;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (values[mid] >= v) hi = mid;
    else lo = mid + 1;
  }
  return lo;
}

/** Sorts the indices in [from, to) of order by key, and fills the running max of end. */
function sortSegment(
  order: Int32Array,
  from: number,
  to: number,
  key: (i: number) => number,
  end: (i: number) => number,
  sortedKey: Float64Array,
  reach: Float64Array,
  tie: (i: number) => number = (i) => i,
): void {
  const part = Array.from(order.subarray(from, to));
  part.sort((a, b) => key(a) - key(b) || tie(a) - tie(b) || a - b);
  let far = Number.NEGATIVE_INFINITY;
  for (let j = 0; j < part.length; j += 1) {
    const i = part[j];
    order[from + j] = i;
    sortedKey[from + j] = key(i);
    far = Math.max(far, end(i));
    reach[from + j] = far;
  }
}

function runBounds(
  points: ArrayLike<number>,
  from: number,
  to: number,
  right: boolean,
): [number, number, number, number] {
  let a0 = Number.POSITIVE_INFINITY;
  let a1 = Number.NEGATIVE_INFINITY;
  let c0 = Number.POSITIVE_INFINITY;
  let c1 = Number.NEGATIVE_INFINITY;
  for (let p = from; p < to; p += 1) {
    const x = points[2 * p];
    const y = points[2 * p + 1];
    const a = right ? x : y;
    const c = right ? y : x;
    if (a < a0) a0 = a;
    if (a > a1) a1 = a;
    if (c < c0) c0 = c;
    if (c > c1) c1 = c;
  }
  return [a0, a1, c0, c1];
}

export function buildFlowIndex(
  layout: FlowLayout,
  boxWidth: ArrayLike<number>,
  boxHeight: ArrayLike<number>,
): FlowIndex {
  const right = layout.direction === "RIGHT";
  const n = layout.x.length;
  const levels = Math.max(0, layout.levels);
  const along0 = (i: number) => (right ? layout.x[i] : layout.y[i]);
  const along1 = (i: number) =>
    along0(i) + (right ? boxWidth[i] : boxHeight[i]);
  const across0 = (i: number) => (right ? layout.y[i] : layout.x[i]);
  const across1 = (i: number) =>
    across0(i) + (right ? boxHeight[i] : boxWidth[i]);

  // Boxes by level.
  const levelStart = new Int32Array(levels + 1);
  for (let i = 0; i < n; i += 1) levelStart[layout.level[i] + 1] += 1;
  for (let l = 0; l < levels; l += 1) levelStart[l + 1] += levelStart[l];
  const fill = levelStart.slice(0, levels);
  const levelNodes = new Int32Array(n);
  for (let i = 0; i < n; i += 1) levelNodes[fill[layout.level[i]]++] = i;
  const nodeAcross0 = new Float64Array(n);
  const nodeAcrossReach = new Float64Array(n);
  const bandFirst = new Float64Array(levels).fill(Number.POSITIVE_INFINITY);
  const bandEnd = new Float64Array(levels).fill(Number.NEGATIVE_INFINITY);
  for (let l = 0; l < levels; l += 1) {
    const from = levelStart[l];
    const to = levelStart[l + 1];
    // The lone boxes of a level share a row: along breaks their tie.
    sortSegment(
      levelNodes,
      from,
      to,
      across0,
      across1,
      nodeAcross0,
      nodeAcrossReach,
      along0,
    );
    for (let j = from; j < to; j += 1) {
      const i = levelNodes[j];
      bandFirst[l] = Math.min(bandFirst[l], along0(i));
      bandEnd[l] = Math.max(bandEnd[l], along1(i));
    }
  }
  const bandOrder = Int32Array.from({ length: levels }, (_, l) => l);
  const bandStart = new Float64Array(levels);
  const bandReach = new Float64Array(levels);
  sortSegment(
    bandOrder,
    0,
    levels,
    (l) => bandFirst[l],
    (l) => bandEnd[l],
    bandStart,
    bandReach,
  );

  // Drawn runs: each edge's own part, then each trunk.
  const m = layout.pointStart.length - 1;
  const trunks = Math.max(0, layout.trunkStart.length - 1);
  const ids: number[] = [];
  const bounds: number[] = [];
  for (let k = 0; k < m; k += 1) {
    const run = edgeRun(layout, k);
    if (run === null) continue;
    ids.push(k);
    bounds.push(...runBounds(layout.points, run[0], run[1], right));
  }
  for (let t = 0; t < trunks; t += 1) {
    const from = layout.trunkStart[t];
    const to = layout.trunkStart[t + 1];
    if (to - from < 2) continue;
    ids.push(-1 - t);
    bounds.push(...runBounds(layout.trunkPoints, from, to, right));
  }
  const runs = ids.length;
  const runIds = Int32Array.from(ids);
  const runAlong0 = new Float64Array(runs);
  const runAlong1 = new Float64Array(runs);
  const runAcross0 = new Float64Array(runs);
  const runAcross1 = new Float64Array(runs);
  let origin = Number.POSITIVE_INFINITY;
  let far = Number.NEGATIVE_INFINITY;
  for (let r = 0; r < runs; r += 1) {
    runAlong0[r] = bounds[4 * r];
    runAlong1[r] = bounds[4 * r + 1];
    runAcross0[r] = bounds[4 * r + 2];
    runAcross1[r] = bounds[4 * r + 3];
    origin = Math.min(origin, runAlong0[r]);
    far = Math.max(far, runAlong1[r]);
  }
  if (runs === 0) {
    origin = 0;
    far = 0;
  }
  const slabWidth = Math.max(64, (far - origin) / Math.max(1, levels));
  const slabs = Math.max(1, Math.floor((far - origin) / slabWidth) + 1);
  const slabOf = (a: number) =>
    Math.min(slabs - 1, Math.max(0, Math.floor((a - origin) / slabWidth)));
  const slabStart = new Int32Array(slabs + 1);
  for (let r = 0; r < runs; r += 1) {
    for (let s = slabOf(runAlong0[r]); s <= slabOf(runAlong1[r]); s += 1) {
      slabStart[s + 1] += 1;
    }
  }
  for (let s = 0; s < slabs; s += 1) slabStart[s + 1] += slabStart[s];
  const slabFill = slabStart.slice(0, slabs);
  const slabRuns = new Int32Array(slabStart[slabs]);
  for (let r = 0; r < runs; r += 1) {
    for (let s = slabOf(runAlong0[r]); s <= slabOf(runAlong1[r]); s += 1) {
      slabRuns[slabFill[s]++] = r;
    }
  }
  // Reach groups: a run reaching across by under 2 is in group 0, by 2^g up
  // to 2^(g + 1) in group g.
  const groupOf = new Int32Array(runs);
  let groups = 1;
  for (let r = 0; r < runs; r += 1) {
    const reach = runAcross1[r] - runAcross0[r];
    groupOf[r] = reach < 2 ? 0 : Math.floor(Math.log2(reach));
    groups = Math.max(groups, groupOf[r] + 1);
  }
  const groupReach = new Float64Array(groups);
  for (let r = 0; r < runs; r += 1) {
    const g = groupOf[r];
    groupReach[g] = Math.max(groupReach[g], runAcross1[r] - runAcross0[r]);
  }
  const slabKey = new Float64Array(slabRuns.length);
  const slabGroupStart = new Int32Array(slabs * groups + 1);
  for (let s = 0; s < slabs; s += 1) {
    const from = slabStart[s];
    const part = Array.from(slabRuns.subarray(from, slabStart[s + 1]));
    part.sort(
      (a, b) =>
        groupOf[a] - groupOf[b] || runAcross0[a] - runAcross0[b] || a - b,
    );
    for (let j = 0; j < part.length; j += 1) {
      const r = part[j];
      slabRuns[from + j] = r;
      slabKey[from + j] = runAcross0[r];
      slabGroupStart[s * groups + groupOf[r] + 1] += 1;
    }
  }
  for (let j = 0; j < slabs * groups; j += 1) {
    slabGroupStart[j + 1] += slabGroupStart[j];
  }

  // Blocks: body and header together.
  const blocks = Math.max(0, layout.blockStart.length - 1);
  const blockAlong0 = new Float64Array(blocks);
  const blockAlong1 = new Float64Array(blocks);
  const blockAcross0 = new Float64Array(blocks);
  const blockAcross1 = new Float64Array(blocks);
  const hasHeader = layout.blockHeader.length >= 4 * blocks;
  for (let b = 0; b < blocks; b += 1) {
    let x0 = layout.blockBox[4 * b];
    let y0 = layout.blockBox[4 * b + 1];
    let x1 = x0 + layout.blockBox[4 * b + 2];
    let y1 = y0 + layout.blockBox[4 * b + 3];
    if (hasHeader && blocks > 0) {
      const hx = layout.blockHeader[4 * b];
      const hy = layout.blockHeader[4 * b + 1];
      x0 = Math.min(x0, hx);
      y0 = Math.min(y0, hy);
      x1 = Math.max(x1, hx + layout.blockHeader[4 * b + 2]);
      y1 = Math.max(y1, hy + layout.blockHeader[4 * b + 3]);
    }
    blockAlong0[b] = right ? x0 : y0;
    blockAlong1[b] = right ? x1 : y1;
    blockAcross0[b] = right ? y0 : x0;
    blockAcross1[b] = right ? y1 : x1;
  }
  const blockOrder = Int32Array.from({ length: blocks }, (_, b) => b);
  const blockKey = new Float64Array(blocks);
  const blockReach = new Float64Array(blocks);
  sortSegment(
    blockOrder,
    0,
    blocks,
    (b) => blockAcross0[b],
    (b) => blockAcross1[b],
    blockKey,
    blockReach,
  );

  return {
    layout,
    boxWidth,
    boxHeight,
    bandOrder,
    bandStart,
    bandReach,
    bandEnd,
    levelStart,
    levelNodes,
    nodeAcross0,
    nodeAcrossReach,
    runIds,
    runAlong0,
    runAlong1,
    runAcross0,
    runAcross1,
    slabOrigin: origin,
    slabWidth,
    slabStart,
    slabRuns,
    slabKey,
    slabGroupStart,
    groupReach,
    blockOrder,
    blockAlong0,
    blockAlong1,
    blockSortedAcross0: blockKey,
    blockAcross1,
    blockReach,
    seen: new Uint32Array(runs),
    query: 0,
    scanned: 0,
    visited: 0,
  };
}

/** The boxes whose bounds touch rect, in level then across order. */
export function queryNodes(index: FlowIndex, rect: Rect): number[] {
  const { layout } = index;
  const right = layout.direction === "RIGHT";
  const qa0 = right ? rect.x0 : rect.y0;
  const qa1 = right ? rect.x1 : rect.y1;
  const qc0 = right ? rect.y0 : rect.x0;
  const qc1 = right ? rect.y1 : rect.x1;
  const nodes: number[] = [];
  let visited = 0;
  const bands = index.bandOrder.length;
  const bandHi = firstAbove(index.bandStart, 0, bands, qa1);
  for (
    let b = firstAtLeast(index.bandReach, 0, bandHi, qa0);
    b < bandHi;
    b += 1
  ) {
    visited += 1;
    const l = index.bandOrder[b];
    if (index.bandEnd[l] < qa0) continue;
    const from = index.levelStart[l];
    const to = index.levelStart[l + 1];
    const hi = firstAbove(index.nodeAcross0, from, to, qc1);
    for (
      let j = firstAtLeast(index.nodeAcrossReach, from, hi, qc0);
      j < hi;
      j += 1
    ) {
      visited += 1;
      const i = index.levelNodes[j];
      const a0 = right ? layout.x[i] : layout.y[i];
      const a1 = a0 + (right ? index.boxWidth[i] : index.boxHeight[i]);
      const c1 =
        (right ? layout.y[i] : layout.x[i]) +
        (right ? index.boxHeight[i] : index.boxWidth[i]);
      if (a0 <= qa1 && a1 >= qa0 && c1 >= qc0) nodes.push(i);
    }
  }
  index.visited = visited;
  return nodes;
}

/** Everything whose bounds touch rect. */
/**
 * The box at a point: the one whose bounds hold it, else the nearest whose
 * bounds lie within `reach`, by distance to its bounds; -1 when none does.
 * Boxes as near as each other go to the one `above` ranks higher, the one
 * drawn on top, else to the first found.
 */
export function nodeAtPoint(
  index: FlowIndex,
  x: number,
  y: number,
  reach: number,
  above: (node: number) => number = () => 0,
): number {
  const { layout } = index;
  let best = -1;
  let bestDistance = Number.POSITIVE_INFINITY;
  let bestRank = Number.NEGATIVE_INFINITY;
  const near = queryNodes(index, {
    x0: x - reach,
    y0: y - reach,
    x1: x + reach,
    y1: y + reach,
  });
  for (const i of near) {
    const x0 = layout.x[i];
    const y0 = layout.y[i];
    const dx = Math.max(x0 - x, 0, x - (x0 + index.boxWidth[i]));
    const dy = Math.max(y0 - y, 0, y - (y0 + index.boxHeight[i]));
    const distance = Math.hypot(dx, dy);
    if (distance > reach || distance > bestDistance) continue;
    const rank = above(i);
    if (distance === bestDistance && rank <= bestRank) continue;
    best = i;
    bestDistance = distance;
    bestRank = rank;
  }
  return best;
}

export function queryVisible(index: FlowIndex, rect: Rect): Visible {
  const { layout } = index;
  const right = layout.direction === "RIGHT";
  const qa0 = right ? rect.x0 : rect.y0;
  const qa1 = right ? rect.x1 : rect.y1;
  const qc0 = right ? rect.y0 : rect.x0;
  const qc1 = right ? rect.y1 : rect.x1;
  const nodes = queryNodes(index, rect);

  const edges: number[] = [];
  const trunks: number[] = [];
  index.query = (index.query + 1) >>> 0 || 1;
  const stamp = index.query;
  const slabs = index.slabStart.length - 1;
  const s0 = Math.max(
    0,
    Math.floor((qa0 - index.slabOrigin) / index.slabWidth),
  );
  const s1 = Math.min(
    slabs - 1,
    Math.floor((qa1 - index.slabOrigin) / index.slabWidth),
  );
  const groups = index.groupReach.length;
  let scanned = 0;
  for (let s = s0; s <= s1; s += 1) {
    for (let g = 0; g < groups; g += 1) {
      const from = index.slabGroupStart[s * groups + g];
      const to = index.slabGroupStart[s * groups + g + 1];
      if (from === to) continue;
      // A run of this group that starts further back than its longest reach
      // ends before qc0; the first one past qc1 ends the scan.
      const lo = firstAtLeast(
        index.slabKey,
        from,
        to,
        qc0 - index.groupReach[g],
      );
      const hi = firstAbove(index.slabKey, lo, to, qc1);
      for (let j = lo; j < hi; j += 1) {
        const r = index.slabRuns[j];
        scanned += 1;
        if (index.seen[r] === stamp) continue;
        if (
          index.runAcross1[r] >= qc0 &&
          index.runAlong0[r] <= qa1 &&
          index.runAlong1[r] >= qa0
        ) {
          index.seen[r] = stamp;
          const id = index.runIds[r];
          if (id >= 0) edges.push(id);
          else trunks.push(-1 - id);
        }
      }
    }
  }

  index.scanned = scanned;

  const blocks: number[] = [];
  const count = index.blockOrder.length;
  const blockHi = firstAbove(index.blockSortedAcross0, 0, count, qc1);
  for (
    let j = firstAtLeast(index.blockReach, 0, blockHi, qc0);
    j < blockHi;
    j += 1
  ) {
    const b = index.blockOrder[j];
    if (
      index.blockAcross1[b] >= qc0 &&
      index.blockAlong0[b] <= qa1 &&
      index.blockAlong1[b] >= qa0
    ) {
      blocks.push(b);
    }
  }
  return { nodes, edges, trunks, blocks };
}
