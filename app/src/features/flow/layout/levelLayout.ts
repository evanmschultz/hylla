/**
 * Hylla's level layout for the flow views (the board, code and docs): the
 * engine behind the flow seam. Pure TypeScript with no DOM, so it runs on a
 * module worker as well as in a test.
 *
 * The flow runs from level 0 ("up": parents, dependents, the goal) towards the
 * last level ("down": children, dependencies, execution). Direction RIGHT puts
 * level 0 at the left; DOWN puts it at the top and swaps the two axes.
 *
 * Steps, each linear or near linear in the size of the graph:
 * 1. Levels: a given level wins; every other node takes the longest path from
 *    the sources, over "level" edges only. A "wait" edge (blocked-by) never
 *    decides a level. A cycle is broken at the edge that closes it in a
 *    depth-first walk in id order, the edge is reported, and the layout goes on.
 * 2. Waypoints: a leveling edge that spans several levels gets one waypoint in
 *    each level it crosses. A waypoint holds a slot of its own, so the edge
 *    runs between boxes, never through one.
 * 3. Order inside each level: barycentre sweeps down and up. The order with
 *    the fewest crossings seen is kept. Crossings between two neighbouring
 *    levels are counted in O(E log V) with the accumulator tree of Barth,
 *    Jünger and Mutzel. Sections stay contiguous, in the rank of their order
 *    key.
 * 4. Coordinates: along the flow, a grid of level bands, each as wide as the
 *    widest box in it, with the level gap between bands. Across the flow,
 *    items are packed in order, then pulled towards the mean of their
 *    neighbours by weighted isotonic regression (pool adjacent violators),
 *    which never changes the order and never lets two items overlap.
 * 5. Wait edges and edges inside one level get their two end points only and
 *    a flag, for the view to draw in their own style.
 *
 * The output is geometry only, in typed arrays a worker can transfer: no
 * colour, which the view takes from the theme. The same input always gives
 * the same output: no randomness, and every sort ends on an id or an index.
 */

/** RIGHT: level 0 at the left (the default on every screen). DOWN: at the top. */
export type FlowDirection = "RIGHT" | "DOWN";

export interface LevelNode {
  readonly id: string;
  readonly width: number;
  readonly height: number;
  /** A level the caller fixes; the longest path decides every other node. */
  readonly level?: number;
  /** Section key: the nodes of one section stay together in each level. */
  readonly group?: string;
  /**
   * Order key: sections rank by the smallest key among their nodes, and the
   * key orders nodes before the first sweep.
   */
  readonly order?: number;
}

export interface LevelEdge {
  readonly id: string;
  /** The end towards level 0. */
  readonly upper: string;
  readonly lower: string;
  /** A "level" edge sets levels and is routed; a "wait" edge moves nothing. */
  readonly kind: "level" | "wait";
}

export interface LevelLayoutOptions {
  readonly direction?: FlowDirection;
  /** Empty room between two level bands, along the flow. */
  readonly levelGap?: number;
  /** Room between two boxes of one level, across the flow. */
  readonly nodeGap?: number;
  /** Room between a waypoint and anything beside it, across the flow. */
  readonly waypointGap?: number;
  /** Ordering sweeps (one down pass and one up pass each); see sweepsFor. */
  readonly sweeps?: number;
  /** Straightening passes over the levels, alternating down and up. */
  readonly straighten?: number;
}

/** How an edge is drawn; one byte per edge in LevelLayoutResult.route. */
export const EdgeRoute = {
  /** Routed from upper to lower through one waypoint per crossed level. */
  routed: 0,
  /** A wait edge: its two end points only, drawn in its own style. */
  wait: 1,
  /** Routed, but runs against the flow (a broken cycle or given levels). */
  reversed: 2,
  /** Both ends sit in one level: its two end points only. */
  flat: 3,
  /** It names a node that is not in the input: no points. */
  dropped: 4,
} as const;

export interface LevelLayoutResult {
  readonly direction: FlowDirection;
  /** Top-left corner of each node's box, in the order of the input nodes. */
  readonly x: Float64Array;
  readonly y: Float64Array;
  readonly level: Int32Array;
  /**
   * The points of edge i are pairs (x, y) in points, from pair pointStart[i]
   * to pair pointStart[i + 1]; they run from the edge's upper end to its lower
   * end. A routed edge starts and ends on the facing sides of its two boxes;
   * a wait or flat edge joins the two box centres.
   */
  readonly pointStart: Uint32Array;
  readonly points: Float64Array;
  readonly route: Uint8Array;
  readonly width: number;
  readonly height: number;
  readonly levels: number;
  /** Edges cut to break a cycle, by id. They are still drawn. */
  readonly broken: readonly string[];
  /** Edges naming a missing node, by id. They are not drawn. */
  readonly dropped: readonly string[];
  readonly crossingsBefore: number;
  readonly crossingsAfter: number;
  readonly sweeps: number;
  readonly waypoints: number;
}

const DEFAULT_LEVEL_GAP = 64;
const DEFAULT_NODE_GAP = 16;
const DEFAULT_WAYPOINT_GAP = 8;
const DEFAULT_STRAIGHTEN = 8;
/** A waypoint pulls harder than a box, so long edges run straight. */
const WAYPOINT_WEIGHT = 4;

/**
 * Ordering sweeps by graph size (boxes plus waypoints): small graphs can
 * afford many, and the extra ones still find fewer crossings; on large graphs
 * the first few sweeps give nearly all of the gain.
 */
export function sweepsFor(items: number): number {
  if (items <= 2_000) return 24;
  if (items <= 20_000) return 8;
  return 4;
}

const byString = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** Counts crossings with an accumulator tree; one buffer is reused. */
class CrossingCounter {
  private tree = new Int32Array(0);

  /** Crossings of a sequence of south positions, already in north-major order. */
  count(south: Int32Array, length: number, southCount: number): number {
    if (length < 2 || southCount < 2) return 0;
    let first = 1;
    while (first < southCount) first *= 2;
    const size = 2 * first - 1;
    if (this.tree.length < size) this.tree = new Int32Array(size);
    const tree = this.tree;
    tree.fill(0, 0, size);
    first -= 1;
    let crossings = 0;
    for (let k = 0; k < length; k += 1) {
      let index = south[k] + first;
      tree[index] += 1;
      while (index > 0) {
        if (index % 2 === 1) crossings += tree[index + 1];
        index = (index - 1) >> 1;
        tree[index] += 1;
      }
    }
    return crossings;
  }
}

/**
 * Crossings between two neighbouring levels: edge k joins north position
 * north[k] to south position south[k]. Edges are sorted by (north, south) with
 * two counting sorts, then counted with the accumulator tree, so the whole
 * count is O(E log V).
 */
export function countBilayerCrossings(
  northCount: number,
  southCount: number,
  north: ArrayLike<number>,
  south: ArrayLike<number>,
): number {
  const m = north.length;
  const bySouth = countingOrder(south, southCount, null, m);
  const lex = countingOrder(north, northCount, bySouth, m);
  const seq = new Int32Array(m);
  for (let k = 0; k < m; k += 1) seq[k] = south[lex[k]];
  return new CrossingCounter().count(seq, m, southCount);
}

/** A stable counting sort, by key, of the indices in "within" (or 0 to m-1). */
function countingOrder(
  key: ArrayLike<number>,
  keyCount: number,
  within: Int32Array | null,
  m: number,
): Int32Array {
  const start = new Int32Array(keyCount + 1);
  for (let k = 0; k < m; k += 1) start[key[k] + 1] += 1;
  for (let i = 0; i < keyCount; i += 1) start[i + 1] += start[i];
  const out = new Int32Array(m);
  for (let k = 0; k < m; k += 1) {
    const e = within === null ? k : within[k];
    out[start[key[e]]] = e;
    start[key[e]] += 1;
  }
  return out;
}

/** Compressed adjacency: the neighbours of i are list[start[i]] to list[start[i + 1]]. */
interface Adjacency {
  readonly start: Int32Array;
  readonly list: Int32Array;
}

function adjacency(
  count: number,
  from: Int32Array,
  to: Int32Array,
  m: number,
): Adjacency {
  const start = new Int32Array(count + 1);
  for (let k = 0; k < m; k += 1) start[from[k] + 1] += 1;
  for (let i = 0; i < count; i += 1) start[i + 1] += start[i];
  const fill = start.slice(0, count);
  const list = new Int32Array(m);
  for (let k = 0; k < m; k += 1) {
    list[fill[from[k]]] = to[k];
    fill[from[k]] += 1;
  }
  return { start, list };
}

/**
 * Weighted isotonic regression by pool adjacent violators: the
 * non-decreasing sequence nearest to want[0..n-1] in weighted squared
 * distance, written over want.
 */
function isotonic(
  want: Float64Array,
  weight: Float64Array,
  n: number,
  blockSum: Float64Array,
  blockWeight: Float64Array,
  blockLen: Int32Array,
): void {
  let top = -1;
  for (let i = 0; i < n; i += 1) {
    top += 1;
    blockSum[top] = want[i] * weight[i];
    blockWeight[top] = weight[i];
    blockLen[top] = 1;
    while (
      top > 0 &&
      blockSum[top - 1] / blockWeight[top - 1] >=
        blockSum[top] / blockWeight[top]
    ) {
      blockSum[top - 1] += blockSum[top];
      blockWeight[top - 1] += blockWeight[top];
      blockLen[top - 1] += blockLen[top];
      top -= 1;
    }
  }
  let i = n;
  for (let b = top; b >= 0; b -= 1) {
    const mean = blockSum[b] / blockWeight[b];
    for (let k = 0; k < blockLen[b]; k += 1) {
      i -= 1;
      want[i] = mean;
    }
  }
}

/** With no node, every edge names a missing node. */
function emptyResult(
  direction: FlowDirection,
  edges: readonly LevelEdge[],
): LevelLayoutResult {
  return {
    direction,
    x: new Float64Array(0),
    y: new Float64Array(0),
    level: new Int32Array(0),
    pointStart: new Uint32Array(edges.length + 1),
    points: new Float64Array(0),
    route: new Uint8Array(edges.length).fill(EdgeRoute.dropped),
    width: 0,
    height: 0,
    levels: 0,
    broken: [],
    dropped: edges.map((e) => e.id),
    crossingsBefore: 0,
    crossingsAfter: 0,
    sweeps: 0,
    waypoints: 0,
  };
}

export function levelLayout(
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
  options: LevelLayoutOptions = {},
): LevelLayoutResult {
  const direction = options.direction ?? "RIGHT";
  const levelGap = options.levelGap ?? DEFAULT_LEVEL_GAP;
  const nodeGap = options.nodeGap ?? DEFAULT_NODE_GAP;
  const waypointGap = options.waypointGap ?? DEFAULT_WAYPOINT_GAP;
  const straighten = options.straighten ?? DEFAULT_STRAIGHTEN;
  const n = nodes.length;
  const right = direction === "RIGHT";

  const nodeIndex = new Map<string, number>();
  nodes.forEach((node, i) => {
    if (nodeIndex.has(node.id)) {
      throw new Error(`The flow layout got the node id ${node.id} twice.`);
    }
    if (
      node.level !== undefined &&
      !(Number.isInteger(node.level) && node.level >= 0)
    ) {
      throw new RangeError(
        `The flow layout got level ${node.level} for ${node.id}; a level is a whole number from 0.`,
      );
    }
    nodeIndex.set(node.id, i);
  });
  if (n === 0) return emptyResult(direction, edges);

  // Rank of each node's id, the tie-break of every order below.
  const idRank = new Int32Array(n);
  const byId = new Int32Array(n);
  {
    const sorted = nodes.map((_, i) => i);
    sorted.sort((a, b) => byString(nodes[a].id, nodes[b].id));
    sorted.forEach((node, r) => {
      idRank[node] = r;
      byId[r] = node;
    });
  }

  // Edges: their ends, and what each one is.
  const m = edges.length;
  const eu = new Int32Array(m).fill(-1);
  const ev = new Int32Array(m).fill(-1);
  const route = new Uint8Array(m);
  const dropped: string[] = [];
  const brokenFlag = new Uint8Array(m);
  for (let k = 0; k < m; k += 1) {
    const e = edges[k];
    const u = nodeIndex.get(e.upper);
    const v = nodeIndex.get(e.lower);
    if (u === undefined || v === undefined) {
      route[k] = EdgeRoute.dropped;
      dropped.push(e.id);
      continue;
    }
    eu[k] = u;
    ev[k] = v;
    if (e.kind === "wait") route[k] = EdgeRoute.wait;
    else if (u === v) {
      // A loop is a cycle of one edge.
      route[k] = EdgeRoute.flat;
      brokenFlag[k] = 1;
    }
  }
  const isLeveling = (k: number) => eu[k] >= 0 && route[k] === EdgeRoute.routed;

  // 1. Levels. An edge into a node with a given level constrains nothing, so
  // only the other leveling edges take part in the cycle walk.
  const constraining: number[] = [];
  for (let k = 0; k < m; k += 1) {
    if (isLeveling(k) && nodes[ev[k]].level === undefined) constraining.push(k);
  }
  // Out-edges of each node in (target id, edge id) order, for a stable walk.
  constraining.sort(
    (a, b) =>
      idRank[eu[a]] - idRank[eu[b]] ||
      idRank[ev[a]] - idRank[ev[b]] ||
      byString(edges[a].id, edges[b].id),
  );
  const cm = constraining.length;
  const outStart = new Int32Array(n + 1);
  const outEdge = new Int32Array(cm);
  {
    for (const k of constraining) outStart[eu[k] + 1] += 1;
    for (let i = 0; i < n; i += 1) outStart[i + 1] += outStart[i];
    const fill = outStart.slice(0, n);
    for (const k of constraining) {
      outEdge[fill[eu[k]]] = k;
      fill[eu[k]] += 1;
    }
  }
  // Depth-first walk from each node in id order; an edge back to a node on
  // the walk's current path closes a cycle and is cut.
  {
    const state = new Uint8Array(n);
    const stackNode = new Int32Array(n);
    const stackNext = new Int32Array(n);
    for (let r = 0; r < n; r += 1) {
      const root = byId[r];
      if (state[root] !== 0) continue;
      let depth = 0;
      stackNode[0] = root;
      stackNext[0] = outStart[root];
      state[root] = 1;
      while (depth >= 0) {
        const at = stackNode[depth];
        if (stackNext[depth] === outStart[at + 1]) {
          state[at] = 2;
          depth -= 1;
          continue;
        }
        const k = outEdge[stackNext[depth]];
        stackNext[depth] += 1;
        const to = ev[k];
        if (state[to] === 1) brokenFlag[k] = 1;
        else if (state[to] === 0) {
          state[to] = 1;
          depth += 1;
          stackNode[depth] = to;
          stackNext[depth] = outStart[to];
        }
      }
    }
  }
  // Longest path over the acyclic rest, in Kahn's order.
  const level = new Int32Array(n);
  {
    const indegree = new Int32Array(n);
    for (let j = 0; j < cm; j += 1) {
      const k = outEdge[j];
      if (brokenFlag[k] === 0) indegree[ev[k]] += 1;
    }
    const queue = new Int32Array(n);
    let head = 0;
    let tail = 0;
    for (let r = 0; r < n; r += 1) {
      const i = byId[r];
      level[i] = nodes[i].level ?? 0;
      if (indegree[i] === 0) queue[tail++] = i;
    }
    while (head < tail) {
      const at = queue[head++];
      for (let j = outStart[at]; j < outStart[at + 1]; j += 1) {
        const k = outEdge[j];
        if (brokenFlag[k] === 1) continue;
        const to = ev[k];
        if (level[at] + 1 > level[to]) level[to] = level[at] + 1;
        indegree[to] -= 1;
        if (indegree[to] === 0) queue[tail++] = to;
      }
    }
  }
  let levels = 0;
  for (let i = 0; i < n; i += 1) levels = Math.max(levels, level[i] + 1);
  const broken: string[] = [];
  for (let k = 0; k < m; k += 1) {
    if (brokenFlag[k] === 1) broken.push(edges[k].id);
  }

  // 2. Waypoints. A leveling edge runs from its end nearer level 0 (top) to
  // the other (bottom); edge k's waypoints are the items from firstWay[k] on.
  const firstWay = new Int32Array(m).fill(-1);
  let waypoints = 0;
  let segments = 0;
  for (let k = 0; k < m; k += 1) {
    if (!isLeveling(k)) continue;
    const a = level[eu[k]];
    const b = level[ev[k]];
    if (a === b) {
      route[k] = EdgeRoute.flat;
      continue;
    }
    if (a > b) route[k] = EdgeRoute.reversed;
    const span = Math.abs(b - a);
    firstWay[k] = n + waypoints;
    waypoints += span - 1;
    segments += span;
  }
  const t = n + waypoints;
  const itemLevel = new Int32Array(t);
  /** The real node whose section and order a waypoint takes: its edge's top end. */
  const owner = new Int32Array(t);
  const segTop = new Int32Array(segments);
  const segBottom = new Int32Array(segments);
  for (let i = 0; i < n; i += 1) {
    itemLevel[i] = level[i];
    owner[i] = i;
  }
  {
    let s = 0;
    for (let k = 0; k < m; k += 1) {
      if (firstWay[k] < 0) continue;
      const reversed = route[k] === EdgeRoute.reversed;
      const top = reversed ? ev[k] : eu[k];
      const bottom = reversed ? eu[k] : ev[k];
      let last = top;
      for (let l = level[top] + 1; l < level[bottom]; l += 1) {
        const w = firstWay[k] + (l - level[top] - 1);
        itemLevel[w] = l;
        owner[w] = top;
        segTop[s] = last;
        segBottom[s] = w;
        s += 1;
        last = w;
      }
      segTop[s] = last;
      segBottom[s] = bottom;
      s += 1;
    }
  }
  const down = adjacency(t, segTop, segBottom, segments);
  const up = adjacency(t, segBottom, segTop, segments);

  // Sections: unsectioned nodes first, then sections by their smallest order
  // key, then by name. A waypoint goes with its edge's top end.
  const block = new Int32Array(t);
  {
    const first = new Map<string, number>();
    for (const node of nodes) {
      if (node.group === undefined) continue;
      const k = node.order ?? Number.POSITIVE_INFINITY;
      const seen = first.get(node.group);
      if (seen === undefined || k < seen) first.set(node.group, k);
    }
    const rank = new Map<string, number>();
    [...first.keys()]
      .sort((a, b) => {
        const ka = first.get(a) ?? 0;
        const kb = first.get(b) ?? 0;
        return ka < kb ? -1 : ka > kb ? 1 : byString(a, b);
      })
      .forEach((g, r) => {
        rank.set(g, r + 1);
      });
    for (let i = 0; i < t; i += 1) {
      const g = nodes[owner[i]].group;
      block[i] = g === undefined ? 0 : (rank.get(g) ?? 0);
    }
  }

  // 3. Order. Items are held level by level in "order"; pos is each item's
  // place inside its level.
  const levelStart = new Int32Array(levels + 1);
  for (let i = 0; i < t; i += 1) levelStart[itemLevel[i] + 1] += 1;
  for (let l = 0; l < levels; l += 1) levelStart[l + 1] += levelStart[l];
  const order = new Int32Array(t);
  const pos = new Int32Array(t);
  const key = new Float64Array(t);
  const placeAll = () => {
    for (let l = 0; l < levels; l += 1) {
      for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
        pos[order[p]] = p - levelStart[l];
      }
    }
  };
  {
    // First order: section, order key, owner's id, then index (an owner
    // before its waypoints). Real nodes are ranked once; every item then
    // follows its owner's rank by two counting passes.
    const ord = (i: number) => nodes[i].order ?? Number.POSITIVE_INFINITY;
    const ranked = Array.from(byId);
    ranked.sort((a, b) => {
      const d = block[a] - block[b];
      if (d !== 0) return d;
      const oa = ord(a);
      const ob = ord(b);
      if (oa !== ob) return oa < ob ? -1 : 1;
      return idRank[a] - idRank[b];
    });
    const ownerRank = new Int32Array(n);
    ranked.forEach((node, r) => {
      ownerRank[node] = r;
    });
    const rankStart = new Int32Array(n + 1);
    for (let i = 0; i < t; i += 1) rankStart[ownerRank[owner[i]] + 1] += 1;
    for (let r = 0; r < n; r += 1) rankStart[r + 1] += rankStart[r];
    const byRank = new Int32Array(t);
    for (let i = 0; i < t; i += 1) {
      byRank[rankStart[ownerRank[owner[i]]]] = i;
      rankStart[ownerRank[owner[i]]] += 1;
    }
    const fill = levelStart.slice(0, levels);
    for (let j = 0; j < t; j += 1) {
      const i = byRank[j];
      order[fill[itemLevel[i]]] = i;
      fill[itemLevel[i]] += 1;
    }
    placeAll();
  }

  const counter = new CrossingCounter();
  const seq = new Int32Array(Math.max(segments, 1));
  const totalCrossings = (): number => {
    let total = 0;
    for (let l = 0; l + 1 < levels; l += 1) {
      let len = 0;
      for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
        const it = order[p];
        const from = down.start[it];
        const to = down.start[it + 1];
        if (to - from === 1) {
          seq[len++] = pos[down.list[from]];
          continue;
        }
        // A few children each: insertion sort them into place.
        const first = len;
        for (let j = from; j < to; j += 1) {
          const value = pos[down.list[j]];
          let at = len;
          while (at > first && seq[at - 1] > value) {
            seq[at] = seq[at - 1];
            at -= 1;
          }
          seq[at] = value;
          len += 1;
        }
      }
      total += counter.count(seq, len, levelStart[l + 2] - levelStart[l + 1]);
    }
    return total;
  };

  // Sorting one level packs (section, barycentre, place) into one whole
  // number below 2^53, so the native numeric sort does the work with no
  // comparator; the place is unique in the level and is read back from the
  // low digits. The barycentre is rounded to a fraction of a place (at most
  // 2^20 steps per place), and two items that close keep their current order.
  let blocks = 1;
  for (let i = 0; i < t; i += 1) blocks = Math.max(blocks, block[i] + 1);
  let widestLevel = 1;
  for (let l = 0; l < levels; l += 1) {
    widestLevel = Math.max(widestLevel, levelStart[l + 1] - levelStart[l]);
  }
  const packed = new Float64Array(widestLevel);
  const before = new Int32Array(widestLevel);
  const sweepLevel = (l: number, adj: Adjacency, refLevel: number) => {
    const s = levelStart[l];
    const len = levelStart[l + 1] - s;
    if (len < 2) return;
    const refLen = Math.max(1, levelStart[refLevel + 1] - levelStart[refLevel]);
    const scale = refLen / len;
    for (let q = 0; q < len; q += 1) {
      const it = order[s + q];
      const from = adj.start[it];
      const to = adj.start[it + 1];
      if (from === to) {
        // No neighbour on that side: keep its place, scaled to the other level.
        key[it] = (q + 0.5) * scale - 0.5;
        continue;
      }
      let sum = 0;
      for (let j = from; j < to; j += 1) sum += pos[adj.list[j]];
      key[it] = sum / (to - from);
    }
    const room = 2 ** 53 / (blocks * len) - 1;
    const steps = 2 ** Math.min(20, Math.floor(Math.log2(room / (refLen + 1))));
    if (steps >= 1) {
      const span = (refLen + 1) * steps + 1;
      for (let q = 0; q < len; q += 1) {
        const it = order[s + q];
        const k = Math.round((key[it] + 0.5) * steps);
        packed[q] = (block[it] * span + k) * len + q;
        before[q] = it;
      }
      packed.subarray(0, len).sort();
      for (let q = 0; q < len; q += 1) order[s + q] = before[packed[q] % len];
    } else {
      order
        .subarray(s, s + len)
        .sort(
          (a, b) =>
            block[a] - block[b] || key[a] - key[b] || pos[a] - pos[b] || a - b,
        );
    }
    for (let q = 0; q < len; q += 1) pos[order[s + q]] = q;
  };

  const sweeps = options.sweeps ?? sweepsFor(t);
  const crossingsBefore = totalCrossings();
  let best = crossingsBefore;
  const bestOrder = order.slice();
  for (let sweep = 0; sweep < sweeps && best > 0; sweep += 1) {
    // Either half of a sweep may give the best order, so both are counted.
    for (let l = 1; l < levels; l += 1) sweepLevel(l, up, l - 1);
    let c = totalCrossings();
    if (c < best) {
      best = c;
      bestOrder.set(order);
    }
    for (let l = levels - 2; l >= 0; l -= 1) sweepLevel(l, down, l + 1);
    c = totalCrossings();
    if (c < best) {
      best = c;
      bestOrder.set(order);
    }
  }
  order.set(bestOrder);
  placeAll();

  // 4. Coordinates. "Along" runs with the flow, "across" inside a level.
  const alongSize = (i: number) =>
    i < n ? (right ? nodes[i].width : nodes[i].height) : 0;
  const acrossSize = (i: number) =>
    i < n ? (right ? nodes[i].height : nodes[i].width) : 0;
  const bandSize = new Float64Array(levels);
  for (let i = 0; i < n; i += 1) {
    bandSize[level[i]] = Math.max(bandSize[level[i]], alongSize(i));
  }
  const bandStart = new Float64Array(levels);
  for (let l = 1; l < levels; l += 1) {
    bandStart[l] = bandStart[l - 1] + bandSize[l - 1] + levelGap;
  }
  // Each item's distance from the first of its level when packed tight.
  const offset = new Float64Array(t);
  const weight = new Float64Array(t);
  const centre = new Float64Array(t);
  for (let l = 0; l < levels; l += 1) {
    let acc = 0;
    for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
      const it = order[p];
      if (p > levelStart[l]) {
        const prev = order[p - 1];
        const gap = prev < n && it < n ? nodeGap : waypointGap;
        acc += acrossSize(prev) / 2 + gap + acrossSize(it) / 2;
      }
      offset[it] = acc;
      centre[it] = acc;
      weight[it] = it < n ? 1 : WAYPOINT_WEIGHT;
    }
  }
  {
    const want = new Float64Array(widestLevel);
    const w = new Float64Array(widestLevel);
    const blockSum = new Float64Array(widestLevel);
    const blockWeight = new Float64Array(widestLevel);
    const blockLen = new Int32Array(widestLevel);
    // Pulls each item of level l towards the mean of its neighbours on one
    // side (the other side when it has none there), keeping the order.
    const pull = (l: number, adj: Adjacency, other: Adjacency) => {
      const s = levelStart[l];
      const len = levelStart[l + 1] - s;
      for (let q = 0; q < len; q += 1) {
        const it = order[s + q];
        let from = adj.start[it];
        let to = adj.start[it + 1];
        let list = adj.list;
        if (from === to) {
          from = other.start[it];
          to = other.start[it + 1];
          list = other.list;
        }
        let target = centre[it];
        if (from < to) {
          let sum = 0;
          for (let j = from; j < to; j += 1) sum += centre[list[j]];
          target = sum / (to - from);
        }
        want[q] = target - offset[it];
        w[q] = weight[it];
      }
      isotonic(want, w, len, blockSum, blockWeight, blockLen);
      for (let q = 0; q < len; q += 1) {
        const it = order[s + q];
        centre[it] = want[q] + offset[it];
      }
    };
    for (let pass = 0; pass < straighten; pass += 1) {
      if (pass % 2 === 0) for (let l = 1; l < levels; l += 1) pull(l, up, down);
      else for (let l = levels - 2; l >= 0; l -= 1) pull(l, down, up);
    }
  }
  let minAcross = Number.POSITIVE_INFINITY;
  let maxAcross = Number.NEGATIVE_INFINITY;
  for (let i = 0; i < t; i += 1) {
    minAcross = Math.min(minAcross, centre[i] - acrossSize(i) / 2);
    maxAcross = Math.max(maxAcross, centre[i] + acrossSize(i) / 2);
  }
  for (let i = 0; i < t; i += 1) centre[i] -= minAcross;
  const acrossSpan = maxAcross - minAcross;
  const alongSpan = bandStart[levels - 1] + bandSize[levels - 1];

  const x = new Float64Array(n);
  const y = new Float64Array(n);
  // A box sits in the middle of its level's band.
  const alongStart = (i: number) =>
    bandStart[level[i]] + (bandSize[level[i]] - alongSize(i)) / 2;
  for (let i = 0; i < n; i += 1) {
    const along = alongStart(i);
    const across = centre[i] - acrossSize(i) / 2;
    x[i] = right ? along : across;
    y[i] = right ? across : along;
  }

  // 5. Edge points, written as (along, across) into a buffer sized for the
  // longest case, then swapped to (x, y) for DOWN and cut to length.
  let bound = 0;
  for (let k = 0; k < m; k += 1) {
    const r = route[k];
    if (r === EdgeRoute.wait || r === EdgeRoute.flat) bound += 2;
    else if (r !== EdgeRoute.dropped) {
      bound += 4 + 2 * Math.abs(level[ev[k]] - level[eu[k]]);
    }
  }
  const buffer = new Float64Array(bound * 2);
  const pointStart = new Uint32Array(m + 1);
  let o = 0;
  const add = (first: number, along: number, across: number) => {
    if (o > first && buffer[o - 2] === along && buffer[o - 1] === across) {
      return;
    }
    buffer[o] = along;
    buffer[o + 1] = across;
    o += 2;
  };
  for (let k = 0; k < m; k += 1) {
    const first = o;
    pointStart[k] = o / 2;
    const r = route[k];
    if (r === EdgeRoute.dropped) continue;
    const u = eu[k];
    const v = ev[k];
    if (r === EdgeRoute.wait || r === EdgeRoute.flat) {
      buffer[o] = alongStart(u) + alongSize(u) / 2;
      buffer[o + 1] = centre[u];
      buffer[o + 2] = alongStart(v) + alongSize(v) / 2;
      buffer[o + 3] = centre[v];
      o += 4;
      continue;
    }
    const reversed = r === EdgeRoute.reversed;
    const top = reversed ? v : u;
    const bottom = reversed ? u : v;
    const a = level[top];
    const b = level[bottom];
    // Out of the box's far side, level with its centre, to its band's edge;
    // then through each waypoint's slot, band edge to band edge.
    add(first, alongStart(top) + alongSize(top), centre[top]);
    add(first, bandStart[a] + bandSize[a], centre[top]);
    for (let l = a + 1; l < b; l += 1) {
      const wp = firstWay[k] + (l - a - 1);
      add(first, bandStart[l], centre[wp]);
      add(first, bandStart[l] + bandSize[l], centre[wp]);
    }
    add(first, bandStart[b], centre[bottom]);
    add(first, alongStart(bottom), centre[bottom]);
    if (reversed) {
      // Points run from the edge's upper end, which here is the bottom one.
      for (let i = first, j = o - 2; i < j; i += 2, j -= 2) {
        const pa = buffer[i];
        const pc = buffer[i + 1];
        buffer[i] = buffer[j];
        buffer[i + 1] = buffer[j + 1];
        buffer[j] = pa;
        buffer[j + 1] = pc;
      }
    }
  }
  pointStart[m] = o / 2;
  const points = buffer.slice(0, o);
  if (!right) {
    for (let i = 0; i < o; i += 2) {
      const along = points[i];
      points[i] = points[i + 1];
      points[i + 1] = along;
    }
  }

  return {
    direction,
    x,
    y,
    level,
    pointStart,
    points,
    route,
    width: right ? alongSpan : acrossSpan,
    height: right ? acrossSpan : alongSpan,
    levels,
    broken,
    dropped,
    crossingsBefore,
    crossingsAfter: best,
    sweeps,
    waypoints,
  };
}
