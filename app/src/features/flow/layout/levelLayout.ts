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
 * - No two boxes overlap, and no routed edge, trunk or routed wait edge
 *   passes through a box.
 * - The long edges that leave one node share one trunk: one waypoint per
 *   crossed level, so the waypoints grow with each node's longest edge, not
 *   with the sum of all edge spans. Crossing counts count a shared trunk once.
 *   An edge on a trunk keeps only its own points, from where it leaves the
 *   trunk (edgePath gives its whole line).
 * - The waypoints are at most waypointLimit: past it, the level edges that
 *   cross the most levels are drawn as their two end points, marked
 *   EdgeRoute.unrouted and counted in unrouted.
 * - A wait edge moves nothing: every level, order and coordinate is the same
 *   without it. After them, it is routed through the free lanes: out of its
 *   upper end's box into the gap after it, across the flow in that gap, along
 *   the flow between two rows of boxes or a block's edge, across the gap
 *   before its lower end, and into that box. It never crosses a block's
 *   header label (the first blockLabel of the header) and may cross the rest
 *   of a header row. Where its lane would cross a label it tries at most
 *   LABEL_LANE_TRIES places on each side of it in the same gap, halfway
 *   between two lanes and none taken by another box's lane, then the other
 *   rows, past a block's end among them. It tries at most WAIT_CANDIDATES
 *   rows, each checked level by level; with none free it is drawn as its two
 *   end points, marked EdgeRoute.waitDirect and counted in waitsDirect.
 * - Each separate chain is a block of its own; blocks and sections stay
 *   contiguous in every level.
 * - The crossings after ordering are never more than before it.
 * - The same input gives the same output: no randomness, and every sort ends
 *   on a tie rank (the ids' order for objects) or an index.
 * - Bad input throws: a repeated node or edge id, a missing array, a size that
 *   is not a finite number from 0, a given level that is not a whole number
 *   from 0 to MAX_GIVEN_LEVEL, an order or block key that is NaN, an option
 *   that is NaN, negative or infinite, or a direction or root placement it
 *   does not know.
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
  /**
   * How far a block's header label reaches from the header's start, in the
   * same units: the widest label's text plus its padding, at the largest
   * size the view draws it. A wait edge never crosses this part of a header;
   * it may cross the rest of the row. The result carries it, so the view cuts
   * each label there. DEFAULT_BLOCK_LABEL by default.
   */
  readonly blockLabel?: number;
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
  /**
   * A wait edge, routed through the free lanes between the boxes and drawn
   * in its own style; it moved nothing.
   */
  wait: 1,
  /** Routed, but runs against the flow (a broken cycle or given levels). */
  reversed: 2,
  /** Both ends sit in one level: its two end points only. */
  flat: 3,
  /** It names a node that is not in the input: no points. */
  dropped: 4,
  /** A wait edge with no free route within the bound: its two end points only. */
  waitDirect: 5,
  /** A level edge past the waypoint bound: its two end points only. */
  unrouted: 6,
  /** A level edge from a box to itself: two equal points, the box's centre. */
  loop: 7,
} as const;

/**
 * How a view draws a run of points, an edge's or a trunk's; traceRun draws
 * it, so every view draws the same line. A step that keeps its place across
 * the flow, or its place along it, is straight, and the corner between two
 * such steps at a right angle is rounded with the radius `corner`. A step
 * that changes both crosses a gap between level bands: as an S curve, a cubic
 * whose control points sit along the flow from its ends (see bendControls),
 * when it goes no further across than along; else as a rounded elbow that
 * turns near its start, runs straight across in the middle of the gap and
 * turns back into its end, so it never runs along the boxes. Either way the
 * line stays between the step's two ends along the flow.
 */
export interface EdgeBend {
  readonly shape: "curve";
  /** The least distance from an end to its control point, along the flow. */
  readonly control: number;
  /** The radius of a rounded corner between two straight steps. */
  readonly corner: number;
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
   * to pair pointStart[i + 1]; they run towards the edge's lower end. A
   * routed edge starts on its top box's far side, or where it leaves its
   * trunk, and ends on the facing side of its other box; a routed wait edge
   * leaves its upper box's far side and enters its lower box's near side; a
   * flat, unrouted or waitDirect edge joins the two box centres, and a loop
   * is its box's centre twice.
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
   * How many of edge i's line's first points lie on its trunk (0 with no
   * trunk): its line is trunk point 0 to trunk point shared[i] - 2, then its
   * own points, which start at trunk point shared[i] - 1, where it leaves.
   * A view draws each trunk once and each edge's own points.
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
  /**
   * How far a header label reaches from its header's start: the room no wait
   * edge crosses. A view cuts each label there.
   */
  readonly blockLabel: number;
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
  /** Level edges drawn as their two end points to keep within waypointLimit. */
  readonly unrouted: number;
  /** Wait edges with no free route within the bound, drawn as two end points. */
  readonly waitsDirect: number;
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
/**
 * A header label's reach when the caller gives none: about 14 characters of
 * the largest header text (20 units) plus its padding. The view cuts a
 * longer label at the result's blockLabel, so no wait edge crosses the text
 * it draws.
 */
export const DEFAULT_BLOCK_LABEL = 160;
/** The most rows a wait edge tries for its run along the flow. */
const WAIT_CANDIDATES = 16;
/** The most places on each side of a lane that a lane moved off a label tries. */
const LABEL_LANE_TRIES = 8;
/** The most room one wait lane takes in a gap. */
const WAIT_LANE_STEP = 8;
/** The fewest waypoints waypointLimit allows, whatever the graph's size. */
const WAYPOINT_FLOOR = 1_000_000;

/**
 * The most waypoints a layout makes: the larger of WAYPOINT_FLOOR and 16 for
 * each node and each level edge. Given levels far apart, or many sources of
 * edges into one deep node, could otherwise ask for a waypoint in every level
 * of every long edge.
 */
export function waypointLimit(nodes: number, levelEdges: number): number {
  return Math.max(WAYPOINT_FLOOR, 16 * (nodes + levelEdges));
}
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
 * What a run is drawn onto. A canvas context and a Path2D are sinks as they
 * are; the page's SVG path is built through one too.
 */
export interface PathSink {
  moveTo(x: number, y: number): void;
  lineTo(x: number, y: number): void;
  bezierCurveTo(
    c1x: number,
    c1y: number,
    c2x: number,
    c2y: number,
    x: number,
    y: number,
  ): void;
}

/** A quarter circle as a cubic: its control points sit this share of the radius out. */
const QUARTER = 0.5523;

/**
 * Draws one point run (an edge's or a trunk's, pairs from pair `from` to pair
 * `to`) onto a sink, by the rule EdgeBend states. Every view draws a run
 * through this function, so the canvas and the page draw the same line.
 */
export function traceRun(
  points: ArrayLike<number>,
  from: number,
  to: number,
  direction: FlowDirection,
  bend: EdgeBend,
  sink: PathSink,
): void {
  if (to - from < 2) return;
  const right = direction === "RIGHT";
  // Work in (along, across) and write each point back in (x, y).
  const along = (p: number) => (right ? points[2 * p] : points[2 * p + 1]);
  const across = (p: number) => (right ? points[2 * p + 1] : points[2 * p]);
  const move = (a: number, c: number) =>
    right ? sink.moveTo(a, c) : sink.moveTo(c, a);
  const line = (a: number, c: number) =>
    right ? sink.lineTo(a, c) : sink.lineTo(c, a);
  const cubic = (
    a1: number,
    c1: number,
    a2: number,
    c2: number,
    a: number,
    c: number,
  ) =>
    right
      ? sink.bezierCurveTo(a1, c1, a2, c2, a, c)
      : sink.bezierCurveTo(c1, a1, c2, a2, c, a);
  // The pen: where the last piece ended, short of a point when a corner was rounded.
  let pa = along(from);
  let pc = across(from);
  move(pa, pc);
  for (let s = from; s + 1 < to; s += 1) {
    const a0 = along(s);
    const c0 = across(s);
    const a1 = along(s + 1);
    const c1 = across(s + 1);
    const da = a1 - a0;
    const dc = c1 - c0;
    if (da !== 0 && dc !== 0) {
      // A gap step; the pen is on its start, as only straight steps round corners.
      if (Math.abs(dc) > Math.abs(da)) {
        const sa = Math.sign(da);
        const sc = Math.sign(dc);
        const r = Math.abs(da) / 2;
        const mid = a0 + sa * r;
        const q = QUARTER * r;
        cubic(a0 + sa * q, c0, mid, c0 + sc * (r - q), mid, c0 + sc * r);
        line(mid, c1 - sc * r);
        cubic(mid, c1 - sc * (r - q), a1 - sa * q, c1, a1, c1);
      } else {
        const c = bendControls(a0, c0, a1, c1, "RIGHT", bend.control);
        cubic(c[0], c[1], c[2], c[3], a1, c1);
      }
      pa = a1;
      pc = c1;
      continue;
    }
    if (da === 0 && dc === 0) continue;
    // A straight step. When the next step is straight too and turns at a
    // right angle, the line stops short and a quarter curve takes the corner.
    let na = 0;
    let nc = 0;
    if (s + 2 < to) {
      na = along(s + 2) - a1;
      nc = across(s + 2) - c1;
    }
    const turns =
      (da === 0 && nc === 0 && na !== 0) || (dc === 0 && na === 0 && nc !== 0);
    const r = turns
      ? Math.min(bend.corner, Math.abs(da + dc) / 2, Math.abs(na + nc) / 2)
      : 0;
    if (r <= 0) {
      if (a1 !== pa || c1 !== pc) line(a1, c1);
      pa = a1;
      pc = c1;
      continue;
    }
    const ua = Math.sign(da);
    const uc = Math.sign(dc);
    const va = Math.sign(na);
    const vc = Math.sign(nc);
    const sa = a1 - ua * r;
    const sc = c1 - uc * r;
    if (sa !== pa || sc !== pc) line(sa, sc);
    const ea = a1 + va * r;
    const ec = c1 + vc * r;
    const k = r * QUARTER;
    cubic(sa + ua * k, sc + uc * k, ea - va * k, ec - vc * k, ea, ec);
    pa = ea;
    pc = ec;
  }
}

/**
 * A point run as traceRun draws it, as cubic pieces of eight numbers each:
 * start, first control, second control, end. A straight piece has its
 * controls on its ends.
 */
export function curvePieces(
  points: ArrayLike<number>,
  from: number,
  to: number,
  direction: FlowDirection,
  bend: EdgeBend,
): Float64Array {
  const out: number[] = [];
  let px = 0;
  let py = 0;
  traceRun(points, from, to, direction, bend, {
    moveTo(x, y) {
      px = x;
      py = y;
    },
    lineTo(x, y) {
      out.push(px, py, px, py, x, y, x, y);
      px = x;
      py = y;
    },
    bezierCurveTo(c1x, c1y, c2x, c2y, x, y) {
      out.push(px, py, c1x, c1y, c2x, c2y, x, y);
      px = x;
      py = y;
    },
  });
  return Float64Array.from(out);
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

/** With no node, every edge names a missing node. */
function emptyResult(
  direction: FlowDirection,
  m: number,
  bend: EdgeBend,
  blockLabel: number,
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
    blockLabel,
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
    unrouted: 0,
    waitsDirect: 0,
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
  "blockLabel",
  "bendControl",
  "sweeps",
  "straighten",
] as const;

function checkOptions(options: LevelLayoutOptions): void {
  const { direction, roots } = options;
  if (
    direction !== undefined &&
    direction !== "RIGHT" &&
    direction !== "DOWN"
  ) {
    throw new RangeError(
      `The flow layout got direction ${String(direction)}; a direction is RIGHT or DOWN.`,
    );
  }
  if (roots !== undefined && roots !== "levelZero" && roots !== "beforeChild") {
    throw new RangeError(
      `The flow layout got roots ${String(roots)}; roots is levelZero or beforeChild.`,
    );
  }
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
  const required: [string, { length?: unknown } | undefined][] = [
    ["width", g.width],
    ["height", g.height],
    ["upper", g.upper],
    ["lower", g.lower],
    ["kind", g.kind],
  ];
  for (const [name, array] of required) {
    if (
      array === undefined ||
      array === null ||
      typeof array.length !== "number"
    ) {
      throw new RangeError(
        `The flow layout got no ${name} array; ${name} is required.`,
      );
    }
  }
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
  const label = options.blockLabel ?? DEFAULT_BLOCK_LABEL;
  const control = options.bendControl ?? DEFAULT_BEND_CONTROL;
  // A corner stays inside the middle half of a gap, where the wait lanes run.
  const bend: EdgeBend = {
    shape: "curve",
    control,
    corner: Math.min(control / 2, levelGap / 4),
  };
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
  if (n === 0) return emptyResult(direction, m, bend, label);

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
      route[k] = EdgeRoute.loop;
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
    // A lone node joins no other node by a level edge (a loop to itself
    // joins none) and has no given level.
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
  // How many levels each edge crosses; an edge whose ends share a level is
  // flat, and one whose upper end sits lower is reversed.
  const crossed = new Int32Array(m);
  let levelEdges = 0;
  for (let k = 0; k < m; k += 1) {
    if (eu[k] >= 0 && route[k] !== EdgeRoute.wait) levelEdges += 1;
    if (!isLeveling(k)) continue;
    const a = level[eu[k]];
    const b = level[ev[k]];
    if (a === b) {
      route[k] = EdgeRoute.flat;
      continue;
    }
    if (a > b) route[k] = EdgeRoute.reversed;
    crossed[k] = Math.abs(b - a) - 1;
  }
  // The waypoints if no edge crossed more than cap levels: a reversed edge
  // has one per level it crosses, each node's trunk one per level its
  // deepest edge crosses.
  const deepest = new Int32Array(n);
  const waypointsWithin = (cap: number) => {
    deepest.fill(0);
    let total = 0;
    for (let k = 0; k < m; k += 1) {
      const c = crossed[k];
      if (c === 0 || c > cap) continue;
      if (route[k] === EdgeRoute.reversed) total += c;
      else if (c > deepest[eu[k]]) deepest[eu[k]] = c;
    }
    for (let i = 0; i < n; i += 1) total += deepest[i];
    return total;
  };
  let unrouted = 0;
  {
    const limit = waypointLimit(n, levelEdges);
    if (waypointsWithin(levels) > limit) {
      // The largest cap within the limit, by bisection: the count only grows
      // with the cap. Each edge past it is drawn as its two end points.
      let lo = 0;
      let hi = levels;
      while (hi - lo > 1) {
        const mid = (lo + hi) >>> 1;
        if (waypointsWithin(mid) <= limit) lo = mid;
        else hi = mid;
      }
      for (let k = 0; k < m; k += 1) {
        if (crossed[k] > lo) {
          route[k] = EdgeRoute.unrouted;
          unrouted += 1;
        }
      }
    }
  }
  for (let k = 0; k < m; k += 1) {
    const r = route[k];
    if (r !== EdgeRoute.routed && r !== EdgeRoute.reversed) continue;
    const a = level[eu[k]];
    const b = level[ev[k]];
    segments += 1;
    if (r === EdgeRoute.reversed) {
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
  // Float64: the key reaches blocks times sections, past an Int32Array's range.
  const sortKey = new Float64Array(t);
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
  const bandSize = new Float64Array(levels);
  let firstChainLevel = levels;
  for (let i = 0; i < n; i += 1) {
    if (isLone(i)) continue;
    bandSize[level[i]] = Math.max(bandSize[level[i]], alongSize(i));
    firstChainLevel = Math.min(firstChainLevel, level[i]);
  }
  const bandStart = new Float64Array(levels);
  for (let l = 1; l < levels; l += 1) {
    bandStart[l] = bandStart[l - 1] + bandSize[l - 1] + levelGap;
  }
  // Top to bottom, a header takes a row before its block's first band. Only
  // the first chain level's headers can start above the drawing: the bands
  // move down by what they lack, a whole row when a block starts at level 0.
  const alongShift =
    !right && header > 0 && chainBlocks > 0 && firstChainLevel < levels
      ? Math.max(0, header - bandStart[firstChainLevel])
      : 0;
  for (let l = 0; l < levels; l += 1) bandStart[l] += alongShift;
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
  // Each chain block's room across the flow, header and body, and its
  // header's rectangle along and across.
  const blockAcross0 = new Float64Array(chainBlocks);
  const blockAcross1 = new Float64Array(chainBlocks);
  const headAlong0 = new Float64Array(chainBlocks);
  const headAlong1 = new Float64Array(chainBlocks);
  const headAcross1 = new Float64Array(chainBlocks);
  let stackEnd = 0;
  for (let b = 0; b < chainBlocks; b += 1) {
    const span = blockMax[b] - blockMin[b];
    const along = bandStart[blockLo[b]];
    const alongLen = bandEnd(blockHi[b]) - along;
    const headAcross = right ? header : 0;
    if (header > 0) {
      if (right) rect(blockHeader, b, along, stackEnd, alongLen, header);
      else rect(blockHeader, b, along - header, stackEnd, header, span);
    }
    blockAcross0[b] = stackEnd;
    blockAcross1[b] = stackEnd + headAcross + span;
    // For DOWN a header is the row right before its block's first level.
    headAlong0[b] = right ? along : along - header;
    headAlong1[b] = right ? along + alongLen : along;
    headAcross1[b] = stackEnd + (right ? header : span);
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
  // flow, each box under its own header room. A cell is loneHeadAlong plus
  // loneLongest plus the level gap along the flow, and loneHeadAcross plus
  // loneWidest plus half the block gap across it.
  const loneCount = blockCount - chainBlocks;
  const loneHeadAlong = right ? 0 : header;
  const loneHeadAcross = right ? header : 0;
  let loneLongest = 0;
  let loneWidest = 0;
  let cellAlong = 0;
  let cellAcross = 0;
  let perRow = 1;
  let loneRows = 0;
  const loneBase = chainBlocks > 0 ? stackEnd : 0;
  if (loneCount > 0) {
    for (let b = chainBlocks; b < blockCount; b += 1) {
      const i = blockMembers[blockStart[b]];
      loneLongest = Math.max(loneLongest, alongSize(i));
      loneWidest = Math.max(loneWidest, acrossSize(i));
    }
    cellAlong = loneHeadAlong + loneLongest + levelGap;
    cellAcross = loneHeadAcross + loneWidest + blockGap / 2;
    // A cell with no length along the flow puts each box on a row of its own.
    if (cellAlong <= 0) perRow = 1;
    else if (chainBlocks > 0) {
      perRow = Math.max(3, Math.floor((alongSpan + levelGap) / cellAlong));
    } else perRow = Math.max(1, Math.ceil(Math.sqrt(loneCount)));
    for (let j = 0; j < loneCount; j += 1) {
      const b = chainBlocks + j;
      const i = blockMembers[blockStart[b]];
      const along = (j % perRow) * cellAlong;
      const across = loneBase + Math.floor(j / perRow) * cellAcross;
      if (header > 0) {
        if (right) rect(blockHeader, b, along, across, alongSize(i), header);
        else rect(blockHeader, b, along, across, header, acrossSize(i));
      }
      alongAt[i] = along + loneHeadAlong;
      centre[i] = across + loneHeadAcross + acrossSize(i) / 2;
      rect(
        blockBox,
        b,
        alongAt[i],
        across + loneHeadAcross,
        alongSize(i),
        acrossSize(i),
      );
    }
    loneRows = Math.ceil(loneCount / perRow);
    alongSpan = Math.max(
      alongSpan,
      Math.min(perRow, loneCount) * cellAlong - levelGap,
    );
    acrossSpan = loneBase + loneRows * cellAcross - blockGap / 2;
  }

  const x = new Float64Array(n);
  const y = new Float64Array(n);
  for (let i = 0; i < n; i += 1) {
    const across = centre[i] - acrossSize(i) / 2;
    x[i] = right ? alongAt[i] : across;
    y[i] = right ? across : alongAt[i];
  }

  // 6. Wait edges. Every box stands where it ends: a wait edge is routed now,
  // through what is free, and moves nothing. Its points: out of its upper
  // box's far side to a lane in the gap after that box; across the flow in
  // that lane to a row; along the flow in that row to a lane in the gap before
  // its lower box; across to that box's middle; into its near side. A row is
  // tried only when the two lanes and the run between them meet no box and
  // the lanes no header label (freeLane may move a lane for a label): a
  // lane is checked against the level whose band it is in, by a binary
  // search among that level's boxes, and against the label groups that
  // start within a label's reach before it, each by two binary searches and
  // one range maximum; the run against each level it crosses, the same way.
  // A wait edge so costs at most WAIT_CANDIDATES rows, each two lanes of at
  // most 1 + 2 * LABEL_LANE_TRIES places, each place those searches, plus
  // the run's levels. With no free row it keeps its two end points only.
  const waitPath = new Map<number, number[]>();
  let waitsDirect = 0;
  let waitEdges = 0;
  for (let k = 0; k < m; k += 1) {
    if (route[k] === EdgeRoute.wait) waitEdges += 1;
  }
  if (waitEdges > 0) {
    // Room kept between a wait edge and a box it passes.
    const pad = Math.min(nodeGap, waypointGap) / 2;
    // The chain boxes of each level in their order, which is their order
    // across the flow: in one level they never overlap, so starts and ends
    // both rise.
    const rowStart = new Int32Array(levels + 1);
    const rowLo = new Float64Array(n);
    const rowHi = new Float64Array(n);
    {
      let r = 0;
      for (let l = 0; l < levels; l += 1) {
        rowStart[l] = r;
        for (let p = levelStart[l]; p < levelStart[l + 1]; p += 1) {
          const it = order[p];
          if (it >= n || isLone(it)) continue;
          rowLo[r] = centre[it] - acrossSize(it) / 2;
          rowHi[r] = centre[it] + acrossSize(it) / 2;
          r += 1;
        }
      }
      rowStart[levels] = r;
    }
    /** The first box of level l that ends past c, as an index into rowLo. */
    const firstEndingPast = (l: number, c: number) => {
      let lo = rowStart[l];
      let hi = rowStart[l + 1];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (rowHi[mid] > c) hi = mid;
        else lo = mid + 1;
      }
      return lo;
    };
    /** Whether a box of level l, with the pad round it, meets c0 to c1 across. */
    const levelMeets = (l: number, c0: number, c1: number) => {
      const j = firstEndingPast(l, c0 - pad);
      return j < rowStart[l + 1] && rowLo[j] - pad < c1;
    };
    /** The first level whose band, with the pad, ends past along a. */
    const firstBandPast = (a: number) => {
      let lo = 0;
      let hi = levels;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (bandEnd(mid) + pad > a) hi = mid;
        else lo = mid + 1;
      }
      return lo;
    };
    /** Whether a chain block's header meets a run at across c, a0 to a1 along. */
    const headerMeets = (c: number, a0: number, a1: number) => {
      if (header <= 0 || chainBlocks === 0) return false;
      // Headers rise across with the block's rank: the last one starting
      // before c is the only one that can hold it.
      let lo = 0;
      let hi = chainBlocks;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (blockAcross0[mid] - pad < c) lo = mid + 1;
        else hi = mid;
      }
      const b = lo - 1;
      return (
        b >= 0 &&
        headAcross1[b] + pad > c &&
        headAlong0[b] - pad < a1 &&
        headAlong1[b] + pad > a0
      );
    };
    // Each chain block's header label: the header's first `label` units
    // along its text, which runs along the flow for RIGHT and across it for
    // DOWN. Lone headers are already whole obstacles (loneColumnMeets).
    // Labels are grouped by where they start along the flow, by their
    // block's first level; in a group, their across spans rise with the
    // block's rank, starts and ends both.
    const hasLabels = header > 0 && chainBlocks > 0 && label > 0;
    const groups = hasLabels ? levels : 0;
    // How far past its group's start a label reaches along the flow.
    const labelReach = right ? label : header;
    const groupAlong = new Float64Array(groups);
    const groupStart = new Int32Array(groups + 1);
    const groupBlocks = new Int32Array(hasLabels ? chainBlocks : 0);
    const labelAlong1 = new Float64Array(hasLabels ? chainBlocks : 0);
    const labelAcross1 = new Float64Array(hasLabels ? chainBlocks : 0);
    if (hasLabels) {
      for (let b = 0; b < chainBlocks; b += 1) {
        const g = blockLo[b];
        groupStart[g + 1] += 1;
        labelAlong1[b] = right
          ? Math.min(headAlong1[b], headAlong0[b] + label)
          : headAlong1[b];
        labelAcross1[b] = right
          ? blockAcross0[b] + header
          : Math.min(headAcross1[b], blockAcross0[b] + label);
      }
      for (let g = 0; g < groups; g += 1) {
        groupStart[g + 1] += groupStart[g];
        groupAlong[g] = right ? bandStart[g] : bandStart[g] - header;
      }
      const fill = groupStart.slice(0, groups);
      for (let b = 0; b < chainBlocks; b += 1) {
        const g = blockLo[b];
        groupBlocks[fill[g]] = b;
        fill[g] += 1;
      }
    }
    // The furthest label end along the flow over any run of groupBlocks:
    // labelFar[s][j] covers the 2^s entries from j, so a range is two looks.
    const labelFar: Float64Array[] = [];
    if (hasLabels) {
      const first = new Float64Array(chainBlocks);
      for (let j = 0; j < chainBlocks; j += 1)
        first[j] = labelAlong1[groupBlocks[j]];
      labelFar.push(first);
      for (let s = 1; 1 << s <= chainBlocks; s += 1) {
        const below = labelFar[s - 1];
        const half = 1 << (s - 1);
        const row = new Float64Array(chainBlocks - (1 << s) + 1);
        for (let j = 0; j < row.length; j += 1)
          row[j] = Math.max(below[j], below[j + half]);
        labelFar.push(row);
      }
    }
    /** The furthest label end among groupBlocks[j] to groupBlocks[end - 1]. */
    const farthestLabel = (j: number, end: number) => {
      const s = 31 - Math.clz32(end - j);
      const row = labelFar[s];
      return Math.max(row[j], row[end - (1 << s)]);
    };
    /** Whether a lane at along a, from c0 to c1 across, meets a header label. */
    const labelMeets = (a: number, c0: number, c1: number) => {
      if (groups === 0) return false;
      // The groups that start before a and whose longest label reaches it.
      let lo = 0;
      let hi = groups;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (groupAlong[mid] + labelReach + pad > a) hi = mid;
        else lo = mid + 1;
      }
      for (let g = lo; g < groups && groupAlong[g] - pad < a; g += 1) {
        // The group's labels that meet c0 to c1 across are one run of it:
        // from the first that ends past c0 to the last that starts before c1.
        let j = groupStart[g];
        let end = groupStart[g + 1];
        while (j < end) {
          const mid = (j + end) >>> 1;
          if (labelAcross1[groupBlocks[mid]] + pad > c0) end = mid;
          else j = mid + 1;
        }
        let stop = j;
        end = groupStart[g + 1];
        while (stop < end) {
          const mid = (stop + end) >>> 1;
          if (blockAcross0[groupBlocks[mid]] - pad >= c1) end = mid;
          else stop = mid + 1;
        }
        if (j < stop && farthestLabel(j, stop) + pad > a) return true;
      }
      return false;
    };
    /** Whether a lone box or its header meets a run at across c, a0 to a1 along. */
    const loneRowMeets = (c: number, a0: number, a1: number) => {
      if (loneCount === 0) return false;
      const rel = c - loneBase;
      if (rel < -pad || rel > loneRows * cellAcross + pad) return false;
      if (cellAcross <= 0) return a0 < cellAlong * perRow + pad && a1 > -pad;
      const r = Math.min(
        loneRows - 1,
        Math.max(0, Math.floor(rel / cellAcross)),
      );
      const inRow = rel - r * cellAcross;
      let row = -1;
      if (inRow < loneHeadAcross + loneWidest + pad) row = r;
      else if (r + 1 < loneRows && inRow > cellAcross - pad) row = r + 1;
      if (row < 0) return false;
      const cols = Math.min(perRow, loneCount - row * perRow);
      return a0 < cols * cellAlong + pad && a1 > -pad;
    };
    /** Whether a lone box or its header meets a lane at along a, c0 to c1 across. */
    const loneColumnMeets = (a: number, c0: number, c1: number) => {
      if (loneCount === 0) return false;
      const top = loneBase + loneRows * cellAcross;
      if (c1 < loneBase - pad || c0 > top + pad) return false;
      if (cellAlong <= 0 || cellAcross <= 0) return true;
      const col = Math.floor(a / cellAlong);
      const inCell = a - col * cellAlong;
      let use = -1;
      if (
        col >= 0 &&
        col < perRow &&
        inCell < loneHeadAlong + loneLongest + pad
      )
        use = col;
      else if (col + 1 >= 0 && col + 1 < perRow && inCell > cellAlong - pad)
        use = col + 1;
      if (use < 0) return false;
      // Rows fill from the first, so the first row the lane meets holds the
      // column if any row it meets does.
      const reach = loneHeadAcross + loneWidest + pad;
      let row = Math.max(0, Math.floor((c0 - loneBase - reach) / cellAcross));
      if (loneBase + row * cellAcross + reach <= c0) row += 1;
      return (
        row < loneRows &&
        loneBase + row * cellAcross - pad < c1 &&
        row * perRow + use < loneCount
      );
    };
    /** Whether a lane at along a, from c0 to c1 across, meets no box. */
    const laneFree = (a: number, c0: number, c1: number) => {
      for (
        let l = firstBandPast(a);
        l < levels && bandStart[l] - pad < a;
        l += 1
      )
        if (levelMeets(l, c0, c1)) return false;
      return !loneColumnMeets(a, c0, c1);
    };
    /** Whether a run at across c, from a0 to a1 along, meets no box or header. */
    const runFree = (c: number, a0: number, a1: number) => {
      for (
        let l = firstBandPast(a0);
        l < levels && bandStart[l] - pad < a1;
        l += 1
      )
        if (levelMeets(l, c, c)) return false;
      return !headerMeets(c, a0, a1) && !loneRowMeets(c, a0, a1);
    };
    // The middle of the gap after and before a box, along the flow.
    const gapAfter = (i: number) =>
      isLone(i)
        ? alongAt[i] + loneLongest + levelGap / 2
        : bandEnd(level[i]) + levelGap / 2;
    const gapBefore = (i: number) => {
      if (isLone(i)) return alongAt[i] - loneHeadAlong - levelGap / 2;
      const l = level[i];
      return l === 0
        ? bandStart[0] - levelGap / 2
        : bandEnd(l - 1) + levelGap / 2;
    };
    // Each upper end gets a lane of its own in each gap its wait edges use,
    // so the lines of two boxes never lie on each other there; the lanes of
    // one gap take its middle half.
    const lanes = new Map<number, number[]>();
    const takeLane = (g: number, from: number) => {
      const list = lanes.get(g);
      if (list === undefined) lanes.set(g, [from]);
      else list.push(from);
    };
    for (let k = 0; k < m; k += 1) {
      if (route[k] !== EdgeRoute.wait) continue;
      takeLane(gapAfter(eu[k]), eu[k]);
      takeLane(gapBefore(ev[k]), eu[k]);
    }
    for (const [g, list] of lanes) {
      list.sort((a, b) => a - b);
      lanes.set(
        g,
        list.filter((from, j) => j === 0 || list[j - 1] !== from),
      );
    }
    /** The room between two lanes of gap g. */
    const laneStep = (g: number) =>
      Math.min(WAIT_LANE_STEP, levelGap / 2 / (lanes.get(g)?.length ?? 1));
    const laneAt = (g: number, from: number) => {
      const list = lanes.get(g) ?? [from];
      let lo = 0;
      let hi = list.length;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (list[mid] < from) lo = mid + 1;
        else hi = mid;
      }
      return g + (lo - (list.length - 1) / 2) * laneStep(g);
    };
    // The places lanes moved off a label took, by gap, as their number of
    // half lane steps from the gap's middle, with the box whose lane it is:
    // two boxes' lanes never lie on one place.
    const moved = new Map<number, Map<number, number>>();
    const placeOf = (g: number, a: number) =>
      Math.round((a - g) / (laneStep(g) / 2));
    const placeTaken = (g: number, a: number, from: number) => {
      const owner = moved.get(g)?.get(placeOf(g, a));
      return owner !== undefined && owner !== from;
    };
    const takePlace = (g: number, a: number, from: number) => {
      let places = moved.get(g);
      if (places === undefined) {
        places = new Map();
        moved.set(g, places);
      }
      places.set(placeOf(g, a), from);
    };
    /**
     * A lane of gap g for box from's wait edges, from c0 to c1 across, that
     * meets no box and no header label: lane itself, or, when only a label is
     * in its way, the nearest free place halfway between two lanes, on either
     * side, inside the gap's middle half, that no other box's lane took. It
     * tries at most LABEL_LANE_TRIES places on each side, spread over the
     * whole middle half when it holds more. NaN when there is none.
     */
    const freeLane = (
      g: number,
      lane: number,
      c0: number,
      c1: number,
      from: number,
    ) => {
      if (!laneFree(lane, c0, c1)) return Number.NaN;
      if (!labelMeets(lane, c0, c1)) return lane;
      const half = laneStep(g) / 2;
      const reach = levelGap / 4 + 1e-9;
      if (!(half > 0)) return Number.NaN;
      // The places on one side are the odd multiples of half up to twice
      // the reach; every stride-th of them is tried.
      const places = Math.floor((2 * reach) / half + 1) >> 1;
      const stride = Math.max(1, Math.ceil(places / LABEL_LANE_TRIES));
      for (let t = 0; t < LABEL_LANE_TRIES; t += 1) {
        const off = (2 * t * stride + 1) * half;
        if (off > 2 * reach) break;
        for (const a of [lane - off, lane + off]) {
          if (
            Math.abs(a - g) <= reach &&
            !placeTaken(g, a, from) &&
            laneFree(a, c0, c1) &&
            !labelMeets(a, c0, c1)
          )
            return a;
        }
      }
      return Number.NaN;
    };
    const rowCandidates: number[] = [];
    const offer = (c: number) => {
      if (
        rowCandidates.length < WAIT_CANDIDATES &&
        Number.isFinite(c) &&
        !rowCandidates.includes(c)
      )
        rowCandidates.push(c);
    };
    /** The rows beside the box of level l that holds c, if one does. */
    const offerBeside = (l: number, c: number) => {
      const j = firstEndingPast(l, c - pad);
      const end = rowStart[l + 1];
      if (!(j < end && rowLo[j] - pad < c)) return;
      offer(
        j > rowStart[l]
          ? (rowHi[j - 1] + rowLo[j]) / 2
          : rowLo[j] - blockGap / 2,
      );
      offer(
        j + 1 < end ? (rowHi[j] + rowLo[j + 1]) / 2 : rowHi[j] + blockGap / 2,
      );
    };
    /** The rows past each side of a node's block, or of its lone row. */
    const offerEdges = (i: number) => {
      if (!isLone(i)) {
        const b = blockOf[i];
        offer(blockAcross0[b] - blockGap / 2);
        offer(blockAcross1[b] + blockGap / 2);
        return;
      }
      const rowAt =
        loneBase +
        Math.floor((centre[i] - loneBase) / Math.max(cellAcross, 1e-9)) *
          cellAcross;
      const free = cellAcross - loneHeadAcross - loneWidest;
      offer(rowAt - free / 2);
      offer(rowAt + loneHeadAcross + loneWidest + free / 2);
    };
    for (let k = 0; k < m; k += 1) {
      if (route[k] !== EdgeRoute.wait) continue;
      const from = eu[k];
      const to = ev[k];
      const cu = centre[from];
      const cv = centre[to];
      const exit = alongAt[from] + alongSize(from);
      const entry = alongAt[to];
      const gA = gapAfter(from);
      const gB = gapBefore(to);
      let lA = laneAt(gA, from);
      let lB = laneAt(gB, from);
      let row = Number.NaN;
      if (gA === gB) {
        lA = freeLane(gA, lA, Math.min(cu, cv), Math.max(cu, cv), from);
        if (!Number.isNaN(lA)) row = cv;
      } else {
        rowCandidates.length = 0;
        offer(cu);
        offer(cv);
        const a0 = Math.min(lA, lB);
        const a1 = Math.max(lA, lB);
        const firstCrossed = firstBandPast(a0);
        let lastCrossed = firstCrossed - 1;
        while (
          lastCrossed + 1 < levels &&
          bandStart[lastCrossed + 1] - pad < a1
        )
          lastCrossed += 1;
        if (lastCrossed >= firstCrossed) {
          for (const c of [cu, cv]) {
            offerBeside(firstCrossed, c);
            offerBeside(lastCrossed, c);
          }
        }
        offerEdges(from);
        offerEdges(to);
        offer(-Math.max(blockGap / 2, 2 * pad, 1));
        rowCandidates.sort(
          (p, q) =>
            Math.abs(p - cu) +
              Math.abs(p - cv) -
              (Math.abs(q - cu) + Math.abs(q - cv)) || p - q,
        );
        for (const c of rowCandidates) {
          const la = freeLane(gA, lA, Math.min(cu, c), Math.max(cu, c), from);
          if (Number.isNaN(la)) continue;
          const lb = freeLane(gB, lB, Math.min(c, cv), Math.max(c, cv), from);
          if (Number.isNaN(lb)) continue;
          if (runFree(c, Math.min(la, lb), Math.max(la, lb))) {
            lA = la;
            lB = lb;
            row = c;
            break;
          }
        }
      }
      if (Number.isNaN(row)) {
        route[k] = EdgeRoute.waitDirect;
        waitsDirect += 1;
        continue;
      }
      if (lA !== laneAt(gA, from)) takePlace(gA, lA, from);
      if (gA !== gB && lB !== laneAt(gB, from)) takePlace(gB, lB, from);
      waitPath.set(
        k,
        gA === gB
          ? [exit, cu, lA, cu, lA, cv, entry, cv]
          : [exit, cu, lA, cu, lA, row, lB, row, lB, cv, entry, cv],
      );
    }
  }

  // 7. Edge points, written as (along, across), then swapped to (x, y) for
  // DOWN. A trunk runs as far as its second deepest edge; an edge leaves it
  // at the waypoint before its target, or where the trunk ends, and keeps
  // only its own points, from the one where it leaves.
  const trunkIndex = new Int32Array(n).fill(-1);
  const sources: number[] = [];
  let trunkBound = 0;
  for (let u = 0; u < n; u += 1) {
    if (trunkEdges[u] < 2) continue;
    trunkIndex[u] = sources.length;
    sources.push(u);
    trunkBound += 2 + 2 * (trunkSecond[u] - 1 - level[u]);
  }
  // Each trunk's points: the same steps as its edges, as far as it runs.
  // branchAt holds, by the trunk's waypoint slot, the trunk's point where an
  // edge leaving at that level leaves.
  const trunkBuffer = new Float64Array(trunkBound * 2);
  const trunkStart = new Uint32Array(sources.length + 1);
  const branchAt = new Int32Array(waypoints);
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
      const slot = trunkFirst[u] + (l - a - 1);
      const wp = wayPool[slot];
      addTrunk(first, bandStart[l], centre[wp]);
      addTrunk(first, bandEnd(l), centre[wp]);
      branchAt[slot] = (tp - first) / 2 - 1;
    }
  });
  trunkStart[sources.length] = tp / 2;
  const trunkPoints = trunkBuffer.slice(0, tp);

  /** The trunk edge k runs on, or -1, and the level where it leaves it. */
  const trunkOfEdge = (k: number) => {
    if (route[k] !== EdgeRoute.routed) return -1;
    const a = level[eu[k]];
    const b = level[ev[k]];
    return b - a < 2 ? -1 : trunkIndex[eu[k]];
  };
  const leaveOf = (k: number) =>
    Math.min(level[ev[k]] - 1, trunkSecond[eu[k]] - 1);
  let bound = 0;
  for (let k = 0; k < m; k += 1) {
    const r = route[k];
    if (r === EdgeRoute.dropped) continue;
    if (r === EdgeRoute.wait) bound += 6;
    else if (r === EdgeRoute.routed || r === EdgeRoute.reversed) {
      const a = Math.min(level[eu[k]], level[ev[k]]);
      const b = Math.max(level[eu[k]], level[ev[k]]);
      bound += 4 + 2 * (b - (trunkOfEdge(k) < 0 ? a : leaveOf(k)));
    } else bound += 2;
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
    const path = waitPath.get(k);
    if (path !== undefined) {
      for (let p = 0; p < path.length; p += 2) add(first, path[p], path[p + 1]);
      continue;
    }
    if (r !== EdgeRoute.routed && r !== EdgeRoute.reversed) {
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
    const trunk = trunkOfEdge(k);
    let from = a + 1;
    if (trunk < 0) {
      // Out of the box's far side, level with its centre, to its band's
      // edge; then through each waypoint's slot, band edge to band edge.
      add(first, alongAt[top] + alongSize(top), centre[top]);
      add(first, bandEnd(a), centre[top]);
    } else {
      // From the point where it leaves its trunk.
      const leave = leaveOf(k);
      const slot = trunkFirst[top] + (leave - a - 1);
      add(first, bandEnd(leave), centre[wayPool[slot]]);
      shared[k] = branchAt[slot] + 1;
      trunkOf[k] = trunk;
      from = leave + 1;
    }
    for (let l = from; l < b; l += 1) {
      const wp = wayAt(k, l);
      add(first, bandStart[l], centre[wp]);
      add(first, bandEnd(l), centre[wp]);
    }
    add(first, bandStart[b], centre[bottom]);
    add(first, alongAt[bottom], centre[bottom]);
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
    blockLabel: label,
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
    unrouted,
    waitsDirect,
  };
}

/**
 * Edge k's whole line as pairs (x, y): the trunk's points up to where it
 * leaves, then its own. A view draws an edge's own points beside its trunk;
 * a lit edge draws this, so its light follows it from its box.
 */
export function edgePath(
  result: PackedLevelLayoutResult,
  k: number,
): Float64Array {
  const own = result.points.subarray(
    2 * result.pointStart[k],
    2 * result.pointStart[k + 1],
  );
  const trunk = result.trunkOf[k];
  if (trunk < 0 || result.shared[k] < 2) return own.slice();
  const from = 2 * result.trunkStart[trunk];
  const head = result.trunkPoints.subarray(
    from,
    from + 2 * (result.shared[k] - 1),
  );
  const out = new Float64Array(head.length + own.length);
  out.set(head);
  out.set(own, head.length);
  return out;
}
