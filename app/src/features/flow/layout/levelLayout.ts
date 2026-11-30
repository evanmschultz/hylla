/**
 * Hylla's level layout for the flow views (the board, code and docs): the
 * engine behind the flow seam. Pure TypeScript with no DOM, so it runs on a
 * module worker as well as in a test.
 *
 * Input: boxes with their sizes, optional given levels, sections, order keys
 * and block keys; "level" edges, which set levels and are drawn, and "wait"
 * edges, which move nothing. The engine reads one form, PackedLevelGraph:
 * typed arrays indexed by node and by edge, which a page transfers to the
 * worker with no copy. packLevelGraph builds it from objects (LevelNode,
 * LevelEdge), and levelLayout takes either form.
 *
 * Output: each box's level and corner, each edge's points and how to draw
 * them, the shared trunks, the blocks, and the crossing counts, in typed
 * arrays a worker can transfer. Geometry only: the view takes colour and text
 * from the theme and the data.
 *
 * Guarantees:
 * - The flow runs from level 0 ("up": parents, dependents, the goal) towards
 *   the last level ("down": children, dependencies, execution). RIGHT puts
 *   level 0 at the left; DOWN puts it at the top and is RIGHT with the axes
 *   swapped.
 * - A given level wins; every other node sits below all its level parents. A
 *   cycle is cut at one edge, which is reported in broken and still drawn. An
 *   edge to a missing node is reported in dropped and not drawn.
 * - No two boxes overlap, and no routed edge or trunk passes through a box.
 * - The long edges that leave one node share one trunk: one waypoint per
 *   crossed level, so the waypoints grow with each node's longest edge, not
 *   with the sum of all edge spans. Crossing counts count a shared trunk once.
 * - Each separate chain is a block of its own; blocks and sections stay
 *   contiguous in every level.
 * - The crossings after ordering are never more than before it.
 * - The same input gives the same output: no randomness, and every sort ends
 *   on a tie rank (the ids' order for objects) or an index.
 * - Bad input throws: a repeated node or edge id, a size that is not a finite
 *   number from 0, a given level that is not a whole number from 0 to
 *   MAX_GIVEN_LEVEL, an order or block key that is NaN, or an option that is
 *   NaN, negative or infinite.
 */

/** RIGHT: level 0 at the left (the default on every screen). DOWN: at the top. */
type FlowDirection = "RIGHT" | "DOWN";

/**
 * Where a node with no parent sits. "levelZero": at level 0, the start of the
 * flow. "beforeChild": one level before its nearest child, so its edges are
 * short.
 */
type RootPlacement = "levelZero" | "beforeChild";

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
  /**
   * Block key: blocks rank by the smallest key among their nodes, before every
   * block with no key; those follow by size, then by their smallest id.
   */
  readonly blockKey?: number;
}

export interface LevelEdge {
  readonly id: string;
  /** The end towards level 0. */
  readonly upper: string;
  readonly lower: string;
  /** A "level" edge sets levels and is routed; a "wait" edge moves nothing. */
  readonly kind: "level" | "wait";
}

/** An edge's kind in PackedLevelGraph.kind. */
export const EdgeKind = { level: 0, wait: 1 } as const;

/** "No given level" in PackedLevelGraph.level. */
export const NO_LEVEL = -1;
/** "No section" in PackedLevelGraph.group. */
export const NO_GROUP = -1;

/**
 * The graph as the engine reads it: node i's fields at index i of each node
 * array, edge k's at index k of each edge array. Results come back in the same
 * order, so no id crosses to the worker; the caller keeps its ids and reads
 * the result by index. An optional array left out means "none" for every node.
 *
 * Sent through levelLayoutClient, every array is transferred, not copied: the
 * caller's arrays are empty (detached) once the call returns, unless it passes
 * keep. Two arrays may share a buffer; the whole buffer moves.
 */
export interface PackedLevelGraph {
  /** Box sizes; width.length is the node count. Finite, from 0. */
  readonly width: Float64Array;
  readonly height: Float64Array;
  /** A level the caller fixes, a whole number from 0, or NO_LEVEL. */
  readonly level?: Int32Array;
  /**
   * Section, a number from 0, or NO_GROUP. Sections rank by the smallest
   * order key among their nodes, then by this number.
   */
  readonly group?: Int32Array;
  /** Order key; Infinity is none. NaN throws. */
  readonly order?: Float64Array;
  /** Block key; Infinity is none. NaN throws. */
  readonly blockKey?: Float64Array;
  /**
   * The order that breaks ties between nodes: a permutation of 0 to n - 1
   * (packLevelGraph gives the ids' order). Input order when left out.
   */
  readonly tieRank?: Int32Array;
  /** Each edge's end towards level 0, by node index; out of range drops it. */
  readonly upper: Int32Array;
  readonly lower: Int32Array;
  /** EdgeKind of each edge. */
  readonly kind: Uint8Array;
}

export interface LevelLayoutOptions {
  readonly direction?: FlowDirection;
  /** Where a node with no parent sits; "levelZero" by default. */
  readonly roots?: RootPlacement;
  /** Empty room between two level bands, along the flow. */
  readonly levelGap?: number;
  /** Room between two boxes of one level, across the flow. */
  readonly nodeGap?: number;
  /** Room between a waypoint lane and anything beside it, across the flow. */
  readonly waypointGap?: number;
  /** Empty room between two blocks, across the flow. */
  readonly blockGap?: number;
  /**
   * Room for each block's header, above the block on screen: across the flow
   * for RIGHT, along it for DOWN. 0 by default.
   */
  readonly blockHeader?: number;
  /** The least distance from an end of a gap curve to its control point. */
  readonly bendControl?: number;
  /**
   * The most ordering sweeps (one down pass and one up pass each); see
   * sweepsFor. Sweeping stops when a sweep moves nothing, and, on a graph of
   * more than EARLY_STOP_ITEMS items, when a sweep cuts crossings by less
   * than EARLY_STOP_GAIN.
   */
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

/**
 * How a view draws the points of a routed edge or a trunk. A step between two
 * points at the same place across the flow is a straight line. A step that
 * changes it crosses a gap between level bands and is a cubic curve whose two
 * control points sit along the flow from its ends, at the place across of the
 * end they belong to (an S curve). bendControls gives the control points.
 */
interface EdgeBend {
  readonly shape: "curve";
  /** The least distance from an end to its control point, along the flow. */
  readonly control: number;
}

/** The result of a packed layout: typed arrays and numbers only. */
export interface PackedLevelLayoutResult {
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
  /**
   * The trunk edge i runs on, or -1. A trunk is shared by two or more edges
   * that leave one node; its points are trunk t's in trunkPoints.
   */
  readonly trunkOf: Int32Array;
  /**
   * How many of edge i's first points lie on its trunk (0 with no trunk). A
   * view draws each trunk once, then each edge from its point shared[i] - 1,
   * where it leaves the trunk.
   */
  readonly shared: Uint32Array;
  /** The points of trunk t: pairs from trunkStart[t] to trunkStart[t + 1]. */
  readonly trunkStart: Uint32Array;
  readonly trunkPoints: Float64Array;
  /** The node each trunk leaves, by input index. */
  readonly trunkSource: Int32Array;
  /**
   * Block b's nodes are blockMembers[blockStart[b]] to
   * blockMembers[blockStart[b + 1]], by input index, in input order. Blocks
   * run in their drawing order, across the flow; the lone nodes come last.
   */
  readonly blockStart: Uint32Array;
  readonly blockMembers: Int32Array;
  /** Block b's body: x, y, width and height at 4b to 4b + 3. */
  readonly blockBox: Float64Array;
  /** Block b's header room, the same way; empty when blockHeader is 0. */
  readonly blockHeader: Float64Array;
  readonly bend: EdgeBend;
  readonly width: number;
  readonly height: number;
  readonly levels: number;
  /** Edges cut to break a cycle, by input index. They are still drawn. */
  readonly brokenEdges: Int32Array;
  /** Edges naming a missing node, by input index. They are not drawn. */
  readonly droppedEdges: Int32Array;
  readonly crossingsBefore: number;
  readonly crossingsAfter: number;
  /** The most sweeps the layout could run. */
  readonly sweeps: number;
  /** The sweeps it ran before it stopped. */
  readonly sweepsRun: number;
  readonly waypoints: number;
}

/** The result of a layout of objects: the packed one, plus edges by id. */
export interface LevelLayoutResult extends PackedLevelLayoutResult {
  /** Edges cut to break a cycle, by id. They are still drawn. */
  readonly broken: readonly string[];
  /** Edges naming a missing node, by id. They are not drawn. */
  readonly dropped: readonly string[];
}

const DEFAULT_LEVEL_GAP = 64;
const DEFAULT_NODE_GAP = 16;
const DEFAULT_WAYPOINT_GAP = 8;
const DEFAULT_BLOCK_GAP = 48;
const DEFAULT_BEND_CONTROL = 24;
const DEFAULT_STRAIGHTEN = 8;
/** A waypoint pulls harder than a box, so long edges run straight. */
const WAYPOINT_WEIGHT = 4;
/**
 * The highest level a caller may give. The layout holds a band for every
 * level up to the deepest, so a far higher level would only add empty bands
 * and memory; it also keeps every level inside an Int32Array.
 */
export const MAX_GIVEN_LEVEL = 100_000;

/**
 * Above this many items (boxes plus waypoints), sweeping stops after a sweep
 * that lowers the best crossing count by less than EARLY_STOP_GAIN: there
 * each sweep costs a crossing count over a great many segments, and later
 * sweeps rarely gain more. Smaller graphs run every planned sweep, since
 * their gains come in bursts after flat sweeps.
 */
const EARLY_STOP_ITEMS = 50_000;
const EARLY_STOP_GAIN = 0.005;

/**
 * Ordering sweeps by graph size (boxes plus waypoints): small graphs can
 * afford many, and the extra ones still find fewer crossings; on large graphs
 * the first few sweeps give nearly all of the gain.
 */
function sweepsFor(items: number): number {
  if (items <= 2_000) return 24;
  if (items <= 20_000) return 8;
  return 4;
}

/**
 * The two control points of the curve for one step of an edge, from (ax, ay)
 * to (bx, by), as [c1x, c1y, c2x, c2y]. Each sits along the flow from its end
 * by half the step's length along the flow, at least `control`, and never past
 * the other end, so the curve stays inside the gap it crosses.
 */
export function bendControls(
  ax: number,
  ay: number,
  bx: number,
  by: number,
  direction: FlowDirection,
  control: number,
): [number, number, number, number] {
  if (direction === "RIGHT") {
    const len = bx - ax;
    const d =
      Math.sign(len) *
      Math.min(Math.abs(len), Math.max(control, Math.abs(len) / 2));
    return [ax + d, ay, bx - d, by];
  }
  const len = by - ay;
  const d =
    Math.sign(len) *
    Math.min(Math.abs(len), Math.max(control, Math.abs(len) / 2));
  return [ax, ay + d, bx, by - d];
}

/**
 * The drawing of one point run (an edge's or a trunk's, pairs from pair
 * `from` to pair `to`) as cubic pieces, eight numbers each: start, first
 * control, second control, end. A straight step has its controls on its ends.
 */
export function curvePieces(
  points: ArrayLike<number>,
  from: number,
  to: number,
  direction: FlowDirection,
  control: number,
): Float64Array {
  const count = Math.max(0, to - from - 1);
  const out = new Float64Array(count * 8);
  for (let s = 0; s < count; s += 1) {
    const p = 2 * (from + s);
    const ax = points[p];
    const ay = points[p + 1];
    const bx = points[p + 2];
    const by = points[p + 3];
    const across = direction === "RIGHT" ? ay !== by : ax !== bx;
    const c = across
      ? bendControls(ax, ay, bx, by, direction, control)
      : [ax, ay, bx, by];
    out.set([ax, ay, c[0], c[1], c[2], c[3], bx, by], s * 8);
  }
  return out;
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
        if ((index & 1) === 1) crossings += tree[index + 1];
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
 * non-decreasing sequence nearest to want[from..to-1] in weighted squared
 * distance, written over it.
 */
function isotonic(
  want: Float64Array,
  weight: Float64Array,
  from: number,
  to: number,
  blockSum: Float64Array,
  blockWeight: Float64Array,
  blockLen: Int32Array,
): void {
  let top = -1;
  for (let i = from; i < to; i += 1) {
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
  let i = to;
  for (let b = top; b >= 0; b -= 1) {
    const mean = blockSum[b] / blockWeight[b];
    for (let k = 0; k < blockLen[b]; k += 1) {
      i -= 1;
      want[i] = mean;
    }
  }
}

/** Removes repeated neighbours (parallel edges), so each segment counts once. */
function distinct(count: number, adj: Adjacency): Adjacency {
  const { start, list } = adj;
  const outStart = new Int32Array(count + 1);
  const out = new Int32Array(list.length);
  let o = 0;
  for (let i = 0; i < count; i += 1) {
    const from = start[i];
    const to = start[i + 1];
    if (to - from > 1) list.subarray(from, to).sort();
    for (let j = from; j < to; j += 1) {
      if (j > from && list[j] === list[j - 1]) continue;
      out[o++] = list[j];
    }
    outStart[i + 1] = o;
  }
  return { start: outStart, list: out.slice(0, o) };
}

/** The same segments seen from their other end. */
function reverse(count: number, adj: Adjacency): Adjacency {
  const m = adj.list.length;
  const from = new Int32Array(m);
  for (let i = 0; i < count; i += 1) {
    for (let j = adj.start[i]; j < adj.start[i + 1]; j += 1) from[j] = i;
  }
  return adjacency(count, adj.list, from, m);
}

const DEFAULT_BEND: EdgeBend = {
  shape: "curve",
  control: DEFAULT_BEND_CONTROL,
};

/** With no node, every edge names a missing node. */
function emptyResult(
  direction: FlowDirection,
  m: number,
  bend: EdgeBend,
): PackedLevelLayoutResult {
  return {
    direction,
    x: new Float64Array(0),
    y: new Float64Array(0),
    level: new Int32Array(0),
    pointStart: new Uint32Array(m + 1),
    points: new Float64Array(0),
    route: new Uint8Array(m).fill(EdgeRoute.dropped),
    trunkOf: new Int32Array(m).fill(-1),
    shared: new Uint32Array(m),
    trunkStart: new Uint32Array(1),
    trunkPoints: new Float64Array(0),
    trunkSource: new Int32Array(0),
    blockStart: new Uint32Array(1),
    blockMembers: new Int32Array(0),
    blockBox: new Float64Array(0),
    blockHeader: new Float64Array(0),
    bend,
    width: 0,
    height: 0,
    levels: 0,
    brokenEdges: new Int32Array(0),
    droppedEdges: Int32Array.from({ length: m }, (_, k) => k),
    crossingsBefore: 0,
    crossingsAfter: 0,
    sweeps: 0,
    sweepsRun: 0,
    waypoints: 0,
  };
}

/**
 * Packs objects into the engine's form, for tests and small graphs. Section
 * numbers follow the names' order and the tie rank the ids' order, so the
 * layout is the one the objects describe. An edge to a missing node gets
 * index -1 and is dropped.
 */
export function packLevelGraph(
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
): PackedLevelGraph {
  const n = nodes.length;
  const nodeIndex = new Map<string, number>();
  const width = new Float64Array(n);
  const height = new Float64Array(n);
  let level: Int32Array | undefined;
  let order: Float64Array | undefined;
  let blockKey: Float64Array | undefined;
  const groupNames = new Set<string>();
  nodes.forEach((node, i) => {
    if (nodeIndex.has(node.id)) {
      throw new Error(`The flow layout got the node id ${node.id} twice.`);
    }
    nodeIndex.set(node.id, i);
    width[i] = node.width;
    height[i] = node.height;
    if (node.level !== undefined) {
      // Checked here: an Int32Array would round or wrap a bad level.
      if (
        !(
          Number.isInteger(node.level) &&
          node.level >= 0 &&
          node.level <= MAX_GIVEN_LEVEL
        )
      ) {
        throw new RangeError(
          `The flow layout got level ${node.level} for ${node.id}; a level is a whole number from 0 to ${MAX_GIVEN_LEVEL}.`,
        );
      }
      level ??= new Int32Array(n).fill(NO_LEVEL);
      level[i] = node.level;
    }
    if (node.order !== undefined) {
      order ??= new Float64Array(n).fill(Number.POSITIVE_INFINITY);
      order[i] = node.order;
    }
    if (node.blockKey !== undefined) {
      blockKey ??= new Float64Array(n).fill(Number.POSITIVE_INFINITY);
      blockKey[i] = node.blockKey;
    }
    if (node.group !== undefined) groupNames.add(node.group);
  });
  let group: Int32Array | undefined;
  if (groupNames.size > 0) {
    const number = new Map<string, number>();
    [...groupNames].sort(byString).forEach((name, g) => {
      number.set(name, g);
    });
    group = new Int32Array(n);
    nodes.forEach((node, i) => {
      (group as Int32Array)[i] =
        node.group === undefined ? NO_GROUP : (number.get(node.group) ?? 0);
    });
  }
  const tieRank = new Int32Array(n);
  {
    const sorted = nodes.map((_, i) => i);
    sorted.sort((a, b) => byString(nodes[a].id, nodes[b].id));
    sorted.forEach((node, r) => {
      tieRank[node] = r;
    });
  }
  const m = edges.length;
  const edgeIds = new Set<string>();
  const upper = new Int32Array(m);
  const lower = new Int32Array(m);
  const kind = new Uint8Array(m);
  edges.forEach((e, k) => {
    if (edgeIds.has(e.id)) {
      throw new Error(`The flow layout got the edge id ${e.id} twice.`);
    }
    edgeIds.add(e.id);
    upper[k] = nodeIndex.get(e.upper) ?? -1;
    lower[k] = nodeIndex.get(e.lower) ?? -1;
    kind[k] = e.kind === "wait" ? EdgeKind.wait : EdgeKind.level;
  });
  return {
    width,
    height,
    ...(level ? { level } : {}),
    ...(group ? { group } : {}),
    ...(order ? { order } : {}),
    ...(blockKey ? { blockKey } : {}),
    tieRank,
    upper,
    lower,
    kind,
  };
}

/** Every option that is a length or a count: finite and from 0. */
const MEASURED_OPTIONS = [
  "levelGap",
  "nodeGap",
  "waypointGap",
  "blockGap",
  "blockHeader",
  "bendControl",
  "sweeps",
  "straighten",
] as const;

function checkOptions(options: LevelLayoutOptions): void {
  for (const name of MEASURED_OPTIONS) {
    const value = options[name];
    if (value === undefined) continue;
    if (!(Number.isFinite(value) && value >= 0)) {
      throw new RangeError(
        `The flow layout got ${name} ${value}; it is a finite number from 0.`,
      );
    }
  }
}

/** Throws on input the engine cannot lay out; names a node or edge by index. */
function checkPacked(g: PackedLevelGraph): void {
  const n = g.width.length;
  const m = g.upper.length;
  const lengths: [string, { length: number } | undefined, number][] = [
    ["height", g.height, n],
    ["level", g.level, n],
    ["group", g.group, n],
    ["order", g.order, n],
    ["blockKey", g.blockKey, n],
    ["tieRank", g.tieRank, n],
    ["lower", g.lower, m],
    ["kind", g.kind, m],
  ];
  for (const [name, array, want] of lengths) {
    if (array !== undefined && array.length !== want) {
      throw new RangeError(
        `The flow layout got ${array.length} values in ${name} for ${want} ${name === "lower" || name === "kind" ? "edges" : "nodes"}.`,
      );
    }
  }
  const { width, height, level, group, order, blockKey, tieRank, kind } = g;
  for (let i = 0; i < n; i += 1) {
    for (const size of [width[i], height[i]]) {
      if (!(Number.isFinite(size) && size >= 0)) {
        throw new RangeError(
          `The flow layout got size ${size} for node ${i}; a size is a finite number from 0.`,
        );
      }
    }
    if (
      level !== undefined &&
      level[i] !== NO_LEVEL &&
      !(level[i] >= 0 && level[i] <= MAX_GIVEN_LEVEL)
    ) {
      throw new RangeError(
        `The flow layout got level ${level[i]} for node ${i}; a level is a whole number from 0 to ${MAX_GIVEN_LEVEL}, or NO_LEVEL.`,
      );
    }
    if (group !== undefined && group[i] < NO_GROUP) {
      throw new RangeError(
        `The flow layout got section ${group[i]} for node ${i}; a section is a number from 0, or NO_GROUP.`,
      );
    }
    if (order !== undefined && Number.isNaN(order[i])) {
      throw new RangeError(
        `The flow layout got order NaN for node ${i}; Infinity means none.`,
      );
    }
    if (blockKey !== undefined && Number.isNaN(blockKey[i])) {
      throw new RangeError(
        `The flow layout got blockKey NaN for node ${i}; Infinity means none.`,
      );
    }
  }
  if (tieRank !== undefined) {
    const seen = new Uint8Array(n);
    for (let i = 0; i < n; i += 1) {
      const r = tieRank[i];
      if (!(r >= 0 && r < n) || seen[r] === 1) {
        throw new RangeError(
          `The flow layout got tie rank ${r} for node ${i}; tieRank is a permutation of 0 to ${n - 1}.`,
        );
      }
      seen[r] = 1;
    }
  }
  for (let k = 0; k < m; k += 1) {
    if (kind[k] !== EdgeKind.level && kind[k] !== EdgeKind.wait) {
      throw new RangeError(
        `The flow layout got kind ${kind[k]} for edge ${k}; a kind is EdgeKind.level or EdgeKind.wait.`,
      );
    }
  }
}

/** Lays out objects; the result names broken and dropped edges by id too. */
export function levelLayout(
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
  options?: LevelLayoutOptions,
): LevelLayoutResult;
/** Lays out a packed graph; the result is typed arrays and numbers only. */
export function levelLayout(
  graph: PackedLevelGraph,
  options?: LevelLayoutOptions,
): PackedLevelLayoutResult;
export function levelLayout(
  first: readonly LevelNode[] | PackedLevelGraph,
  second?: readonly LevelEdge[] | LevelLayoutOptions,
  third?: LevelLayoutOptions,
): PackedLevelLayoutResult | LevelLayoutResult {
  if (!Array.isArray(first)) {
    return layoutPacked(
      first as PackedLevelGraph,
      (second as LevelLayoutOptions | undefined) ?? {},
    );
  }
  const nodes = first as readonly LevelNode[];
  const edges = (second as readonly LevelEdge[] | undefined) ?? [];
  const result = layoutPacked(packLevelGraph(nodes, edges), third ?? {});
  return {
    ...result,
    broken: Array.from(result.brokenEdges, (k) => edges[k].id),
    dropped: Array.from(result.droppedEdges, (k) => edges[k].id),
  };
}

function layoutPacked(
  g: PackedLevelGraph,
  options: LevelLayoutOptions,
): PackedLevelLayoutResult {
  checkOptions(options);
  checkPacked(g);
  const direction = options.direction ?? "RIGHT";
  const levelGap = options.levelGap ?? DEFAULT_LEVEL_GAP;
  const nodeGap = options.nodeGap ?? DEFAULT_NODE_GAP;
  const waypointGap = options.waypointGap ?? DEFAULT_WAYPOINT_GAP;
  const straighten = options.straighten ?? DEFAULT_STRAIGHTEN;
  const blockGap = options.blockGap ?? DEFAULT_BLOCK_GAP;
  const header = options.blockHeader ?? 0;
  const bend: EdgeBend =
    options.bendControl === undefined
      ? DEFAULT_BEND
      : { shape: "curve", control: options.bendControl };
  const n = g.width.length;
  const m = g.upper.length;
  const right = direction === "RIGHT";
  const widthOf = g.width;
  const heightOf = g.height;
  const given = g.level;
  /** Node i's given level, or NO_LEVEL. */
  const givenLevel = (i: number) => (given === undefined ? NO_LEVEL : given[i]);
  const groupOf = g.group;
  const orderOf = g.order;
  const blockKeyOf = g.blockKey;
  if (n === 0) return emptyResult(direction, m, bend);

  // Rank of each node in the tie order, the tie-break of every order below.
  const idRank = new Int32Array(n);
  const byId = new Int32Array(n);
  for (let i = 0; i < n; i += 1) {
    const r = g.tieRank === undefined ? i : g.tieRank[i];
    idRank[i] = r;
    byId[r] = i;
  }

  // Edges: their ends, and what each one is.
  const eu = new Int32Array(m).fill(-1);
  const ev = new Int32Array(m).fill(-1);
  const route = new Uint8Array(m);
  const dropped: number[] = [];
  const brokenFlag = new Uint8Array(m);
  for (let k = 0; k < m; k += 1) {
    const u = g.upper[k];
    const v = g.lower[k];
    if (!(u >= 0 && u < n && v >= 0 && v < n)) {
      route[k] = EdgeRoute.dropped;
      dropped.push(k);
      continue;
    }
    eu[k] = u;
    ev[k] = v;
    if (g.kind[k] === EdgeKind.wait) route[k] = EdgeRoute.wait;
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
    if (isLeveling(k) && givenLevel(ev[k]) === NO_LEVEL) constraining.push(k);
  }
  // Out-edges of each node in (target rank, edge index) order, for a stable
  // walk. Parallel edges cut or keep alike, so their order changes nothing.
  constraining.sort(
    (a, b) =>
      idRank[eu[a]] - idRank[eu[b]] || idRank[ev[a]] - idRank[ev[b]] || a - b,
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
      level[i] = Math.max(0, givenLevel(i));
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
  if (options.roots === "beforeChild") {
    // A node with no parent and no given level moves to one level before its
    // nearest child; every child stays below it, so no level changes.
    const hasParent = new Uint8Array(n);
    for (let j = 0; j < cm; j += 1) {
      const k = outEdge[j];
      if (brokenFlag[k] === 0) hasParent[ev[k]] = 1;
    }
    const nearest = new Int32Array(n).fill(-1);
    for (let k = 0; k < m; k += 1) {
      if (!isLeveling(k) || brokenFlag[k] === 1) continue;
      const u = eu[k];
      const below = level[ev[k]];
      if (hasParent[u] === 1 || givenLevel(u) !== NO_LEVEL) continue;
      if (below > level[u] && (nearest[u] < 0 || below < nearest[u])) {
        nearest[u] = below;
      }
    }
    for (let i = 0; i < n; i += 1) {
      if (nearest[i] > 0) level[i] = Math.max(level[i], nearest[i] - 1);
    }
  }
  let levels = 0;
  for (let i = 0; i < n; i += 1) levels = Math.max(levels, level[i] + 1);
  const broken: number[] = [];
  for (let k = 0; k < m; k += 1) {
    if (brokenFlag[k] === 1) broken.push(k);
  }

  // 2. Blocks: the connected parts over level edges, by union-find.
  const blockOf = new Int32Array(n);
  let chainBlocks = 0;
  let blockCount = 0;
  const blockStart = new Uint32Array(n + 1);
  const blockMembers = new Int32Array(n);
  {
    const parent = new Int32Array(n);
    for (let i = 0; i < n; i += 1) parent[i] = i;
    const find = (i: number) => {
      let at = i;
      while (parent[at] !== at) {
        parent[at] = parent[parent[at]];
        at = parent[at];
      }
      return at;
    };
    for (let k = 0; k < m; k += 1) {
      if (eu[k] < 0 || route[k] === EdgeRoute.wait) continue;
      const a = find(eu[k]);
      const b = find(ev[k]);
      if (a < b) parent[b] = a;
      else if (b < a) parent[a] = b;
    }
    const size = new Int32Array(n);
    const keyMin = new Float64Array(n).fill(Number.POSITIVE_INFINITY);
    const firstId = new Int32Array(n).fill(n);
    const heads: number[] = [];
    for (let i = 0; i < n; i += 1) {
      const r = find(i);
      if (r === i) heads.push(i);
      size[r] += 1;
      if (blockKeyOf !== undefined && blockKeyOf[i] < keyMin[r]) {
        keyMin[r] = blockKeyOf[i];
      }
      if (idRank[i] < firstId[r]) firstId[r] = idRank[i];
    }
    // A lone node has no level edge and no given level.
    const lone = (r: number) =>
      size[r] === 1 && givenLevel(r) === NO_LEVEL ? 1 : 0;
    heads.sort((a, b) => {
      const d = lone(a) - lone(b);
      if (d !== 0) return d;
      const ka = keyMin[a];
      const kb = keyMin[b];
      if (ka !== kb) return ka < kb ? -1 : 1;
      return size[b] - size[a] || firstId[a] - firstId[b];
    });
    const rankOf = new Int32Array(n);
    heads.forEach((r, b) => {
      rankOf[r] = b;
      if (lone(r) === 0) chainBlocks = b + 1;
    });
    blockCount = heads.length;
    for (let i = 0; i < n; i += 1) {
      blockOf[i] = rankOf[find(i)];
      blockStart[blockOf[i] + 1] += 1;
    }
    for (let b = 0; b < blockCount; b += 1) blockStart[b + 1] += blockStart[b];
    const fill = blockStart.slice(0, blockCount);
    for (let i = 0; i < n; i += 1) {
      blockMembers[fill[blockOf[i]]] = i;
      fill[blockOf[i]] += 1;
    }
  }
  const isLone = (i: number) => i < n && blockOf[i] >= chainBlocks;

  // 3. Waypoints. A leveling edge runs from its end nearer level 0 (top) to
  // the other (bottom). The long edges that run down from one node share its
  // trunk: one waypoint per level, as deep as its deepest edge needs. An edge
  // against the flow keeps waypoints of its own. A trunk's waypoints are
  // wayPool[trunkFirst[node]] on, an edge's own are wayPool[firstWay[edge]]
  // on, one per level. Waypoints are numbered level by level, so the work on
  // one level stays in one stretch of memory.
  const firstWay = new Int32Array(m).fill(-1);
  const trunkFirst = new Int32Array(n).fill(-1);
  const trunkDeepest = new Int32Array(n).fill(-1);
  const trunkSecond = new Int32Array(n).fill(-1);
  const trunkEdges = new Int32Array(n);
  let waypoints = 0;
  let segments = 0;
  const perLevel = new Int32Array(levels + 1);
  for (let k = 0; k < m; k += 1) {
    if (!isLeveling(k)) continue;
    const a = level[eu[k]];
    const b = level[ev[k]];
    if (a === b) {
      route[k] = EdgeRoute.flat;
      continue;
    }
    segments += 1;
    if (a > b) {
      route[k] = EdgeRoute.reversed;
      firstWay[k] = waypoints;
      waypoints += a - b - 1;
      segments += a - b - 1;
      perLevel[b + 1] += 1;
      perLevel[a] -= 1;
      continue;
    }
    if (b - a < 2) continue;
    const u = eu[k];
    trunkEdges[u] += 1;
    if (b > trunkDeepest[u]) {
      trunkSecond[u] = trunkDeepest[u];
      trunkDeepest[u] = b;
    } else if (b > trunkSecond[u]) trunkSecond[u] = b;
  }
  for (let u = 0; u < n; u += 1) {
    if (trunkDeepest[u] < 0) continue;
    trunkFirst[u] = waypoints;
    const length = trunkDeepest[u] - level[u] - 1;
    waypoints += length;
    segments += length;
    perLevel[level[u] + 1] += 1;
    perLevel[trunkDeepest[u]] -= 1;
  }
  const t = n + waypoints;
  const itemLevel = new Int32Array(t);
  /** The real node whose block, section and order a waypoint takes: its top end. */
  const owner = new Int32Array(t);
  const wayPool = new Int32Array(waypoints);
  for (let i = 0; i < n; i += 1) {
    itemLevel[i] = level[i];
    owner[i] = i;
  }
  {
    // perLevel holds the change in waypoint count at each level; its running
    // sum is the count, and the counts give each level's first number.
    const next = new Int32Array(levels);
    let alive = 0;
    let at = n;
    for (let l = 0; l < levels; l += 1) {
      alive += perLevel[l];
      next[l] = at;
      at += alive;
    }
    const number = (slot: number, top: number, from: number, to: number) => {
      for (let l = from; l < to; l += 1) {
        const w = next[l];
        next[l] += 1;
        wayPool[slot + (l - from)] = w;
        itemLevel[w] = l;
        owner[w] = top;
      }
    };
    for (let u = 0; u < n; u += 1) {
      if (trunkFirst[u] >= 0) {
        number(trunkFirst[u], u, level[u] + 1, trunkDeepest[u]);
      }
    }
    for (let k = 0; k < m; k += 1) {
      if (firstWay[k] >= 0) {
        number(firstWay[k], ev[k], level[ev[k]] + 1, level[eu[k]]);
      }
    }
  }
  /** Edge k's waypoint in level l, which it crosses. */
  const wayAt = (k: number, l: number) =>
    route[k] === EdgeRoute.reversed
      ? wayPool[firstWay[k] + (l - level[ev[k]] - 1)]
      : wayPool[trunkFirst[eu[k]] + (l - level[eu[k]] - 1)];
  let down: Adjacency;
  {
    const segTop = new Int32Array(segments);
    const segBottom = new Int32Array(segments);
    let s = 0;
    for (let u = 0; u < n; u += 1) {
      if (trunkFirst[u] < 0) continue;
      let last = u;
      const end = trunkFirst[u] + trunkDeepest[u] - level[u] - 1;
      for (let j = trunkFirst[u]; j < end; j += 1) {
        segTop[s] = last;
        segBottom[s] = wayPool[j];
        s += 1;
        last = wayPool[j];
      }
    }
    for (let k = 0; k < m; k += 1) {
      const r = route[k];
      if (eu[k] < 0 || (r !== EdgeRoute.routed && r !== EdgeRoute.reversed)) {
        continue;
      }
      const reversed = r === EdgeRoute.reversed;
      const top = reversed ? ev[k] : eu[k];
      const bottom = reversed ? eu[k] : ev[k];
      let last = top;
      if (reversed) {
        for (let l = level[top] + 1; l < level[bottom]; l += 1) {
          const w = wayAt(k, l);
          segTop[s] = last;
          segBottom[s] = w;
          s += 1;
          last = w;
        }
      } else if (level[bottom] - level[top] > 1) {
        last = wayAt(k, level[bottom] - 1);
      }
      segTop[s] = last;
      segBottom[s] = bottom;
      s += 1;
    }
    down = distinct(t, adjacency(t, segTop, segBottom, s));
  }
  const up = reverse(t, down);
  segments = down.list.length;

  // Sections: unsectioned nodes first, then sections by their smallest order
  // key, then by section number. A waypoint goes with its edge's top end. Each item's
  // sort key puts its block first and its section second.
  const sortKey = new Int32Array(t);
  {
    // Rank 0 is "no section"; sections take 1 on.
    const sectionRank = new Int32Array(n);
    let sections = 1;
    if (groupOf !== undefined) {
      const first = new Map<number, number>();
      for (let i = 0; i < n; i += 1) {
        const grp = groupOf[i];
        if (grp === NO_GROUP) continue;
        const k = orderOf === undefined ? Number.POSITIVE_INFINITY : orderOf[i];
        const seen = first.get(grp);
        if (seen === undefined || k < seen) first.set(grp, k);
      }
      const rank = new Map<number, number>();
      [...first.keys()]
        .sort((a, b) => {
          const ka = first.get(a) ?? 0;
          const kb = first.get(b) ?? 0;
          return ka < kb ? -1 : ka > kb ? 1 : a - b;
        })
        .forEach((grp, r) => {
          rank.set(grp, r + 1);
        });
      sections = rank.size + 1;
      for (let i = 0; i < n; i += 1) {
        sectionRank[i] =
          groupOf[i] === NO_GROUP ? 0 : (rank.get(groupOf[i]) ?? 0);
      }
    }
    for (let i = 0; i < t; i += 1) {
      sortKey[i] = blockOf[owner[i]] * sections + sectionRank[owner[i]];
    }
  }

  // 4. Order. Items are held level by level in "order"; pos is each item's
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
    // First order: block and section, order key, owner's id, then index (an
    // owner before its waypoints). Real nodes are ranked once; every item
    // then follows its owner's rank by two counting passes.
    const ord = (i: number) =>
      orderOf === undefined ? Number.POSITIVE_INFINITY : orderOf[i];
    const ranked = Array.from(byId);
    ranked.sort((a, b) => {
      const d = sortKey[a] - sortKey[b];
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
  // The crossings between levels l and l + 1, kept until either level moves.
  const pairCrossings = new Float64Array(levels);
  const moved = new Uint8Array(levels).fill(1);
  /** Whether a level moved since the last count. */
  let anyMoved = false;
  const totalCrossings = (): number => {
    let total = 0;
    for (let l = 0; l + 1 < levels; l += 1) {
      if (moved[l] === 0 && moved[l + 1] === 0) {
        total += pairCrossings[l];
        continue;
      }
      let len = 0;
      const start = down.start;
      const list = down.list;
      for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
        const it = order[p];
        const from = start[it];
        const to = start[it + 1];
        if (to - from === 1) {
          seq[len++] = pos[list[from]];
          continue;
        }
        const first = len;
        if (to - from > 16) {
          // A wide fan-out: copy, then sort natively.
          for (let j = from; j < to; j += 1) seq[len++] = pos[list[j]];
          seq.subarray(first, len).sort();
          continue;
        }
        // A few children each: insertion sort them into place.
        for (let j = from; j < to; j += 1) {
          const value = pos[list[j]];
          let at = len;
          while (at > first && seq[at - 1] > value) {
            seq[at] = seq[at - 1];
            at -= 1;
          }
          seq[at] = value;
          len += 1;
        }
      }
      pairCrossings[l] = counter.count(
        seq,
        len,
        levelStart[l + 2] - levelStart[l + 1],
      );
      total += pairCrossings[l];
    }
    moved.fill(0);
    return total;
  };

  // Sorting one level: blocks and sections keep their runs, and each run is
  // sorted by barycentre, ties in their current order. A run is spread into
  // as many buckets as it has items, by barycentre, then each bucket is
  // sorted, so a level sorts in near linear time.
  let widestLevel = 1;
  for (let l = 0; l < levels; l += 1) {
    widestLevel = Math.max(widestLevel, levelStart[l + 1] - levelStart[l]);
  }
  const bucketStart = new Int32Array(widestLevel + 1);
  const bucketOf = new Int32Array(widestLevel);
  const spread = new Int32Array(widestLevel);
  const byKey = (a: number, b: number) => key[a] - key[b] || pos[a] - pos[b];
  /** Insertion sort of order[from..to) by key; equal keys keep their order. */
  const insertion = (from: number, to: number) => {
    for (let i = from + 1; i < to; i += 1) {
      const it = order[i];
      const value = key[it];
      let at = i;
      while (at > from && key[order[at - 1]] > value) {
        order[at] = order[at - 1];
        at -= 1;
      }
      order[at] = it;
    }
  };
  const sortRun = (from: number, to: number) => {
    const len = to - from;
    if (len <= 32) {
      insertion(from, to);
      return;
    }
    let lo = Number.POSITIVE_INFINITY;
    let hi = Number.NEGATIVE_INFINITY;
    for (let p = from; p < to; p += 1) {
      const v = key[order[p]];
      if (v < lo) lo = v;
      if (v > hi) hi = v;
    }
    if (!(hi > lo)) return;
    const per = len / (hi - lo);
    bucketStart.fill(0, 0, len + 1);
    for (let q = 0; q < len; q += 1) {
      const b = Math.min(
        len - 1,
        Math.floor((key[order[from + q]] - lo) * per),
      );
      bucketOf[q] = b;
      bucketStart[b + 1] += 1;
    }
    for (let b = 0; b < len; b += 1) bucketStart[b + 1] += bucketStart[b];
    for (let q = 0; q < len; q += 1) {
      spread[bucketStart[bucketOf[q]]] = order[from + q];
      bucketStart[bucketOf[q]] += 1;
    }
    order.set(spread.subarray(0, len), from);
    // bucketStart[b] now ends bucket b.
    let begin = 0;
    for (let b = 0; b < len; b += 1) {
      const end = bucketStart[b];
      if (end - begin > 32)
        order.subarray(from + begin, from + end).sort(byKey);
      else if (end - begin > 1) insertion(from + begin, from + end);
      begin = end;
    }
  };
  const sweepLevel = (l: number, adj: Adjacency, refLevel: number) => {
    const s = levelStart[l];
    const len = levelStart[l + 1] - s;
    if (len < 2) return;
    const refLen = Math.max(1, levelStart[refLevel + 1] - levelStart[refLevel]);
    const scale = refLen / len;
    const start = adj.start;
    const list = adj.list;
    for (let q = 0; q < len; q += 1) {
      const it = order[s + q];
      const from = start[it];
      const to = start[it + 1];
      if (from === to) {
        // No neighbour on that side: keep its place, scaled to the other level.
        key[it] = (q + 0.5) * scale - 0.5;
        continue;
      }
      let sum = 0;
      for (let j = from; j < to; j += 1) sum += pos[list[j]];
      key[it] = sum / (to - from);
    }
    let run = s;
    for (let p = s + 1; p <= s + len; p += 1) {
      if (p === s + len || sortKey[order[p]] !== sortKey[order[run]]) {
        if (p - run > 1) sortRun(run, p);
        run = p;
      }
    }
    for (let q = 0; q < len; q += 1) {
      const it = order[s + q];
      if (pos[it] !== q) {
        pos[it] = q;
        moved[l] = 1;
        anyMoved = true;
      }
    }
  };

  const sweeps = options.sweeps ?? sweepsFor(t);
  const crossingsBefore = totalCrossings();
  let best = crossingsBefore;
  const bestOrder = order.slice();
  // Either half of a sweep may give the best order, so both are counted; a
  // half that moved nothing keeps the last count, and only the level pairs
  // that moved are counted again. Returns whether the half moved anything.
  const countHalf = () => {
    if (!anyMoved) return false;
    anyMoved = false;
    const c = totalCrossings();
    if (c < best) {
      best = c;
      bestOrder.set(order);
    }
    return true;
  };
  let sweepsRun = 0;
  while (sweepsRun < sweeps && best > 0) {
    const bestBefore = best;
    for (let l = 1; l < levels; l += 1) sweepLevel(l, up, l - 1);
    const upMoved = countHalf();
    for (let l = levels - 2; l >= 0; l -= 1) sweepLevel(l, down, l + 1);
    const downMoved = countHalf();
    sweepsRun += 1;
    // From an unchanged order every later sweep would repeat this one.
    if (!upMoved && !downMoved) break;
    if (
      t > EARLY_STOP_ITEMS &&
      bestBefore - best < EARLY_STOP_GAIN * bestBefore
    ) {
      break;
    }
  }
  order.set(bestOrder);
  placeAll();

  // 5. Coordinates. "Along" runs with the flow, "across" inside a level.
  const alongSize = (i: number) =>
    i < n ? (right ? widthOf[i] : heightOf[i]) : 0;
  const acrossSize = (i: number) =>
    i < n ? (right ? heightOf[i] : widthOf[i]) : 0;
  // Top to bottom, the headers take one row before the first band.
  const alongShift = !right && header > 0 && chainBlocks > 0 ? header : 0;
  const bandSize = new Float64Array(levels);
  for (let i = 0; i < n; i += 1) {
    if (isLone(i)) continue;
    bandSize[level[i]] = Math.max(bandSize[level[i]], alongSize(i));
  }
  const bandStart = new Float64Array(levels);
  bandStart[0] = alongShift;
  for (let l = 1; l < levels; l += 1) {
    bandStart[l] = bandStart[l - 1] + bandSize[l - 1] + levelGap;
  }
  const bandEnd = (l: number) => bandStart[l] + bandSize[l];
  // Each item's distance from the first of its block in its level when
  // packed tight; every block is packed and pulled on its own.
  const offset = new Float64Array(t);
  const weight = new Float64Array(t);
  const centre = new Float64Array(t);
  const itemBlock = new Int32Array(t);
  for (let i = 0; i < t; i += 1) itemBlock[i] = blockOf[owner[i]];
  const blockOfItem = (i: number) => itemBlock[i];
  for (let l = 0; l < levels; l += 1) {
    let acc = 0;
    for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
      const it = order[p];
      if (p > levelStart[l]) {
        const prev = order[p - 1];
        if (blockOfItem(prev) !== blockOfItem(it)) acc = 0;
        else {
          const gap = prev < n && it < n ? nodeGap : waypointGap;
          acc += acrossSize(prev) / 2 + gap + acrossSize(it) / 2;
        }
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
      const start = adj.start;
      const otherStart = other.start;
      for (let q = 0; q < len; q += 1) {
        const it = order[s + q];
        let from = start[it];
        let to = start[it + 1];
        let list = adj.list;
        if (from === to) {
          from = otherStart[it];
          to = otherStart[it + 1];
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
      let run = 0;
      for (let q = 1; q <= len; q += 1) {
        if (
          q === len ||
          itemBlock[order[s + q]] !== itemBlock[order[s + q - 1]]
        ) {
          isotonic(want, w, run, q, blockSum, blockWeight, blockLen);
          run = q;
        }
      }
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

  // Blocks are stacked across the flow in their rank, each under its header
  // room, with the block gap between them.
  const blockMin = new Float64Array(blockCount).fill(Number.POSITIVE_INFINITY);
  const blockMax = new Float64Array(blockCount).fill(Number.NEGATIVE_INFINITY);
  const blockLo = new Int32Array(blockCount).fill(levels);
  const blockHi = new Int32Array(blockCount).fill(-1);
  for (let i = 0; i < t; i += 1) {
    if (isLone(i)) continue;
    const b = blockOfItem(i);
    blockMin[b] = Math.min(blockMin[b], centre[i] - acrossSize(i) / 2);
    blockMax[b] = Math.max(blockMax[b], centre[i] + acrossSize(i) / 2);
    blockLo[b] = Math.min(blockLo[b], itemLevel[i]);
    blockHi[b] = Math.max(blockHi[b], itemLevel[i]);
  }
  const blockBox = new Float64Array(4 * blockCount);
  const blockHeader = new Float64Array(header > 0 ? 4 * blockCount : 0);
  /** Writes a rectangle given along and across the flow as x, y, width, height. */
  const rect = (
    into: Float64Array,
    b: number,
    along: number,
    across: number,
    alongLen: number,
    acrossLen: number,
  ) => {
    into[4 * b] = right ? along : across;
    into[4 * b + 1] = right ? across : along;
    into[4 * b + 2] = right ? alongLen : acrossLen;
    into[4 * b + 3] = right ? acrossLen : alongLen;
  };
  const shift = new Float64Array(blockCount);
  let stackEnd = 0;
  for (let b = 0; b < chainBlocks; b += 1) {
    const span = blockMax[b] - blockMin[b];
    const along = bandStart[blockLo[b]];
    const alongLen = bandEnd(blockHi[b]) - along;
    const headAcross = right ? header : 0;
    if (header > 0) {
      if (right) rect(blockHeader, b, along, stackEnd, alongLen, header);
      else rect(blockHeader, b, 0, stackEnd, header, span);
    }
    shift[b] = stackEnd + headAcross - blockMin[b];
    rect(blockBox, b, along, stackEnd + headAcross, alongLen, span);
    stackEnd += headAcross + span + blockGap;
  }
  for (let i = 0; i < t; i += 1) {
    if (!isLone(i)) centre[i] += shift[blockOfItem(i)];
  }
  // A box sits in the middle of its level's band.
  const alongAt = new Float64Array(n);
  for (let i = 0; i < n; i += 1) {
    alongAt[i] = bandStart[level[i]] + (bandSize[level[i]] - alongSize(i)) / 2;
  }
  let alongSpan = chainBlocks > 0 ? bandEnd(levels - 1) : 0;
  let acrossSpan = chainBlocks > 0 ? stackEnd - blockGap : 0;

  // Lone nodes: a grid after the chains, as wide as the chains along the
  // flow, each box under its own header room.
  const loneCount = blockCount - chainBlocks;
  if (loneCount > 0) {
    let longest = 0;
    let widest = 0;
    for (let b = chainBlocks; b < blockCount; b += 1) {
      const i = blockMembers[blockStart[b]];
      longest = Math.max(longest, alongSize(i));
      widest = Math.max(widest, acrossSize(i));
    }
    const headAlong = right ? 0 : header;
    const headAcross = right ? header : 0;
    const cellAlong = headAlong + longest + levelGap;
    const cellAcross = headAcross + widest + blockGap / 2;
    const perRow =
      chainBlocks > 0
        ? Math.max(3, Math.floor((alongSpan + levelGap) / cellAlong))
        : Math.max(1, Math.ceil(Math.sqrt(loneCount)));
    const base = chainBlocks > 0 ? stackEnd : 0;
    for (let j = 0; j < loneCount; j += 1) {
      const b = chainBlocks + j;
      const i = blockMembers[blockStart[b]];
      const along = (j % perRow) * cellAlong;
      const across = base + Math.floor(j / perRow) * cellAcross;
      if (header > 0) {
        if (right) rect(blockHeader, b, along, across, alongSize(i), header);
        else rect(blockHeader, b, along, across, header, acrossSize(i));
      }
      alongAt[i] = along + headAlong;
      centre[i] = across + headAcross + acrossSize(i) / 2;
      rect(
        blockBox,
        b,
        alongAt[i],
        across + headAcross,
        alongSize(i),
        acrossSize(i),
      );
    }
    const rows = Math.ceil(loneCount / perRow);
    alongSpan = Math.max(
      alongSpan,
      Math.min(perRow, loneCount) * cellAlong - levelGap,
    );
    acrossSpan = base + rows * cellAcross - blockGap / 2;
  }

  const x = new Float64Array(n);
  const y = new Float64Array(n);
  for (let i = 0; i < n; i += 1) {
    const across = centre[i] - acrossSize(i) / 2;
    x[i] = right ? alongAt[i] : across;
    y[i] = right ? across : alongAt[i];
  }

  // 6. Edge points, written as (along, across) into a buffer sized for the
  // longest case, then swapped to (x, y) for DOWN and cut to length. A trunk
  // runs as far as its second deepest edge; an edge leaves it at the
  // waypoint before its target, or where the trunk ends.
  const trunkIndex = new Int32Array(n).fill(-1);
  const sources: number[] = [];
  let trunkBound = 0;
  for (let u = 0; u < n; u += 1) {
    if (trunkEdges[u] < 2) continue;
    trunkIndex[u] = sources.length;
    sources.push(u);
    trunkBound += 2 + 2 * (trunkSecond[u] - 1 - level[u]);
  }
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
  const trunkOf = new Int32Array(m).fill(-1);
  const shared = new Uint32Array(m);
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
      buffer[o] = alongAt[u] + alongSize(u) / 2;
      buffer[o + 1] = centre[u];
      buffer[o + 2] = alongAt[v] + alongSize(v) / 2;
      buffer[o + 3] = centre[v];
      o += 4;
      continue;
    }
    const reversed = r === EdgeRoute.reversed;
    const top = reversed ? v : u;
    const bottom = reversed ? u : v;
    const a = level[top];
    const b = level[bottom];
    const trunk = reversed || b - a < 2 ? -1 : trunkIndex[top];
    const leave = trunk < 0 ? -1 : Math.min(b - 1, trunkSecond[top] - 1);
    // Out of the box's far side, level with its centre, to its band's edge;
    // then through each waypoint's slot, band edge to band edge.
    add(first, alongAt[top] + alongSize(top), centre[top]);
    add(first, bandEnd(a), centre[top]);
    for (let l = a + 1; l < b; l += 1) {
      const wp = wayAt(k, l);
      add(first, bandStart[l], centre[wp]);
      add(first, bandEnd(l), centre[wp]);
      if (l === leave) shared[k] = (o - first) / 2;
    }
    add(first, bandStart[b], centre[bottom]);
    add(first, alongAt[bottom], centre[bottom]);
    trunkOf[k] = trunk;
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

  // Each trunk's own points: the same steps as its edges, as far as it runs.
  const trunkBuffer = new Float64Array(trunkBound * 2);
  const trunkStart = new Uint32Array(sources.length + 1);
  let tp = 0;
  const addTrunk = (first: number, along: number, across: number) => {
    if (
      tp > first &&
      trunkBuffer[tp - 2] === along &&
      trunkBuffer[tp - 1] === across
    ) {
      return;
    }
    trunkBuffer[tp] = along;
    trunkBuffer[tp + 1] = across;
    tp += 2;
  };
  sources.forEach((u, tr) => {
    const first = tp;
    trunkStart[tr] = tp / 2;
    const a = level[u];
    addTrunk(first, alongAt[u] + alongSize(u), centre[u]);
    addTrunk(first, bandEnd(a), centre[u]);
    for (let l = a + 1; l < trunkSecond[u]; l += 1) {
      const wp = wayPool[trunkFirst[u] + (l - a - 1)];
      addTrunk(first, bandStart[l], centre[wp]);
      addTrunk(first, bandEnd(l), centre[wp]);
    }
  });
  trunkStart[sources.length] = tp / 2;
  const trunkPoints = trunkBuffer.slice(0, tp);
  if (!right) {
    for (const run of [points, trunkPoints]) {
      for (let i = 0; i < run.length; i += 2) {
        const along = run[i];
        run[i] = run[i + 1];
        run[i + 1] = along;
      }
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
    trunkOf,
    shared,
    trunkStart,
    trunkPoints,
    trunkSource: Int32Array.from(sources),
    blockStart: blockStart.slice(0, blockCount + 1),
    blockMembers,
    blockBox,
    blockHeader,
    bend,
    width: right ? alongSpan : acrossSpan,
    height: right ? acrossSpan : alongSpan,
    levels,
    brokenEdges: Int32Array.from(broken),
    droppedEdges: Int32Array.from(dropped),
    crossingsBefore,
    crossingsAfter: best,
    sweeps,
    sweepsRun,
    waypoints,
  };
}
