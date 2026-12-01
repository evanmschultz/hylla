/**
 * What the flow surface draws beside the engine's own lines: the style of
 * each edge, the loop of an edge from a box to itself, the plain-words note
 * on the edges the engine could not route well, and the far-out view on one
 * canvas.
 *
 * Every edge the engine could not route well is drawn as such: a level edge
 * past the waypoint limit and a wait edge with no free route run straight
 * between their boxes, in a dash-dot of their own; an edge whose two ends
 * share a level runs straight between them, in long dashes, and may pass
 * under the boxes between them; an edge that runs against the flow is drawn
 * in short dashes; an edge from a box to itself is a small loop on the box's
 * far side. The note says how many are straight, how many lie within one
 * level and how many name a box that is not there, so none is silent.
 *
 * EDGE_DASH is the one table of dashes: the page's lines, the key's samples
 * and the canvas all draw from it.
 *
 * Far out, the lit, the selected and the pinned boxes stay in sight: drawn
 * last, in their own colours, never under a quarter rem on screen. The
 * selected box has one ring in the text colour; the pinned box has that ring
 * and one in the primary colour outside it, so it shows on a lit fill too.
 * Rings and their gaps are fractions of a rem on screen.
 */
import {
  edgeRun,
  type FlowIndex,
  queryNodes,
  queryVisible,
  type Visible,
} from "./flowIndex";
import { type Camera, type Rect, visibleRect } from "./flowView";
import {
  EdgeRoute,
  edgePath,
  type PathSink,
  traceRun,
} from "./layout/levelLayout";

/** How an edge is drawn. */
export type EdgeStyle =
  | "line"
  | "wait"
  | "straight"
  | "waitStraight"
  | "flat"
  | "reversed";

/** The style of edge k: by its route, and a wait edge by its kind too. */
export function edgeStyle(
  route: number,
  kind: "level" | "wait" | undefined,
): EdgeStyle {
  if (route === EdgeRoute.waitDirect) return "waitStraight";
  if (route === EdgeRoute.unrouted) return "straight";
  if (route === EdgeRoute.flat) return "flat";
  if (route === EdgeRoute.wait || kind === "wait") return "wait";
  if (route === EdgeRoute.reversed) return "reversed";
  return "line";
}

/**
 * Whether edge k's points are drawn as straight lines between them: an edge
 * the engine gave only its boxes' centres (flat, unrouted, a wait with no free
 * route). A bend between two centres would run over the boxes between them
 * and hide that the edge was not routed.
 */
export function drawnStraight(route: number): boolean {
  return (
    route === EdgeRoute.unrouted ||
    route === EdgeRoute.waitDirect ||
    route === EdgeRoute.flat
  );
}

/** A run of points as straight lines from point to point. */
export function traceStraight(
  points: ArrayLike<number>,
  from: number,
  to: number,
  sink: PathSink,
): void {
  if (to - from < 2) return;
  sink.moveTo(points[2 * from], points[2 * from + 1]);
  for (let p = from + 1; p < to; p += 1) {
    sink.lineTo(points[2 * p], points[2 * p + 1]);
  }
}

/** The box that holds point (x, y), the nearest centre among any that do; -1 when none. */
function boxAt(index: FlowIndex, x: number, y: number): number {
  const { layout, boxWidth, boxHeight } = index;
  let at = -1;
  let best = Number.POSITIVE_INFINITY;
  for (const j of queryNodes(index, { x0: x, y0: y, x1: x, y1: y })) {
    const d = Math.hypot(
      layout.x[j] + boxWidth[j] / 2 - x,
      layout.y[j] + boxHeight[j] / 2 - y,
    );
    if (d < best) {
      best = d;
      at = j;
    }
  }
  return at;
}

/**
 * Where a line from (px, py) towards (qx, qy) leaves box i: (px, py) itself
 * when it is not inside the box, or the box does not hold the line's start.
 */
function leaveBox(
  index: FlowIndex,
  i: number,
  px: number,
  py: number,
  qx: number,
  qy: number,
): [number, number] {
  const { layout, boxWidth, boxHeight } = index;
  const x0 = layout.x[i];
  const y0 = layout.y[i];
  const x1 = x0 + boxWidth[i];
  const y1 = y0 + boxHeight[i];
  if (!(px > x0 && px < x1 && py > y0 && py < y1)) return [px, py];
  const dx = qx - px;
  const dy = qy - py;
  let t = 1;
  if (dx > 0) t = Math.min(t, (x1 - px) / dx);
  if (dx < 0) t = Math.min(t, (x0 - px) / dx);
  if (dy > 0) t = Math.min(t, (y1 - py) / dy);
  if (dy < 0) t = Math.min(t, (y0 - py) / dy);
  return [px + t * dx, py + t * dy];
}

/**
 * The points of every edge drawn straight, by edge index, with its ends on
 * its boxes' borders. The engine gives such an edge its boxes' centres, and a
 * box is drawn over its edges: an end on the border keeps the arrowhead, and
 * so the edge's direction, in sight.
 */
export function straightEnds(index: FlowIndex): Map<number, Float64Array> {
  const { layout } = index;
  const out = new Map<number, Float64Array>();
  for (let k = 0; k < layout.route.length; k += 1) {
    if (!drawnStraight(layout.route[k])) continue;
    const run = edgeRun(layout, k);
    if (run === null) continue;
    const pts = layout.points.slice(2 * run[0], 2 * run[1]);
    const last = pts.length - 2;
    const from = boxAt(index, pts[0], pts[1]);
    const to = boxAt(index, pts[last], pts[last + 1]);
    if (from >= 0) {
      const [x, y] = leaveBox(index, from, pts[0], pts[1], pts[2], pts[3]);
      pts[0] = x;
      pts[1] = y;
    }
    if (to >= 0 && to !== from) {
      const [x, y] = leaveBox(
        index,
        to,
        pts[last],
        pts[last + 1],
        pts[last - 2],
        pts[last - 1],
      );
      pts[last] = x;
      pts[last + 1] = y;
    }
    out.set(k, pts);
  }
  return out;
}

/**
 * The edges the engine drew straight, those within one level (straight, in
 * long dashes, maybe under the boxes between their ends), and those it could
 * not draw.
 */
export interface EdgeNotes {
  readonly straight: number;
  readonly flat: number;
  readonly notDrawn: number;
}

/** The engine's own counts, and its flat edges counted from their routes. */
export function edgeNotes(layout: FlowIndex["layout"]): EdgeNotes {
  let flat = 0;
  for (const r of layout.route) if (r === EdgeRoute.flat) flat += 1;
  return {
    straight: layout.unrouted + layout.waitsDirect,
    flat,
    notDrawn: layout.droppedEdges.length,
  };
}

/**
 * The note in plain words, its first count in edges: "3 edges drawn straight;
 * 2 within one level, in long dashes; 1 not drawn". Empty when there is
 * nothing to say.
 */
export function edgeNotesText(notes: EdgeNotes): string {
  const parts: string[] = [];
  const say = (n: number, words: string) => {
    if (n <= 0) return;
    const count = parts.length > 0 ? `${n}` : n === 1 ? "1 edge" : `${n} edges`;
    parts.push(`${count} ${words}`);
  };
  say(notes.straight, "drawn straight");
  say(notes.flat, "within one level, in long dashes");
  say(notes.notDrawn, "not drawn");
  return parts.join("; ");
}

/** A line style the surface's key names. */
export type KeyStyle = "line" | "wait" | "flat" | "reversed" | "straight";

const KEY_ORDER: readonly KeyStyle[] = [
  "line",
  "wait",
  "flat",
  "reversed",
  "straight",
];

/**
 * The line styles the graph draws anywhere, in the key's order: the plain
 * line (a routed edge, a loop or a trunk), the wait edge's, the long dashes
 * of an edge within one level, the short dashes of one against the flow and
 * the dash-dot of one drawn straight. An edge not drawn adds none.
 */
export function keyStyles(
  layout: Pick<FlowIndex["layout"], "route" | "trunkStart">,
  edges: readonly { readonly kind: "level" | "wait" }[],
): KeyStyle[] {
  const found = new Set<KeyStyle>();
  if (layout.trunkStart.length > 1) found.add("line");
  for (let k = 0; k < layout.route.length; k += 1) {
    const route = layout.route[k];
    if (route === EdgeRoute.dropped) continue;
    const style = edgeStyle(route, edges[k]?.kind);
    if (style === "waitStraight") {
      found.add("wait");
      found.add("straight");
    } else found.add(style);
    if (found.size === KEY_ORDER.length) break;
  }
  return KEY_ORDER.filter((s) => found.has(s));
}

/** A self edge's loop: one cubic from the box's far side back into it. */
export interface Loop {
  readonly x0: number;
  readonly y0: number;
  readonly c1x: number;
  readonly c1y: number;
  readonly c2x: number;
  readonly c2y: number;
  readonly x1: number;
  readonly y1: number;
}

/** The largest a loop's half height gets, in layout px. */
const LOOP_MAX = 10;

/**
 * The loop of every edge from a box to itself, by edge index. The engine
 * marks such an edge EdgeRoute.loop and gives it its box's centre; the box is
 * the one that holds that point, the nearest centre among any that touch it.
 * The loop leaves the box's far side above its centre and comes back below it.
 */
export function selfLoops(index: FlowIndex): Map<number, Loop> {
  const { layout, boxWidth, boxHeight } = index;
  const right = layout.direction === "RIGHT";
  const loops = new Map<number, Loop>();
  for (let k = 0; k < layout.route.length; k += 1) {
    if (layout.route[k] !== EdgeRoute.loop) continue;
    const run = edgeRun(layout, k);
    if (run === null) continue;
    const p = 2 * run[0];
    const cx = layout.points[p];
    const cy = layout.points[p + 1];
    const i = boxAt(index, cx, cy);
    if (i < 0) continue;
    // Along the flow: out of the far side; across it: round the centre.
    const far = right ? layout.x[i] + boxWidth[i] : layout.y[i] + boxHeight[i];
    const mid = right ? cy : cx;
    const r = Math.min(LOOP_MAX, (right ? boxHeight[i] : boxWidth[i]) / 4);
    const at = (along: number, across: number): [number, number] =>
      right ? [along, across] : [across, along];
    const [x0, y0] = at(far, mid - r);
    const [c1x, c1y] = at(far + 3 * r, mid - 2.5 * r);
    const [c2x, c2y] = at(far + 3 * r, mid + 2.5 * r);
    const [x1, y1] = at(far, mid + r);
    loops.set(k, { x0, y0, c1x, c1y, c2x, c2y, x1, y1 });
  }
  return loops;
}

export function traceLoop(loop: Loop, sink: PathSink): void {
  sink.moveTo(loop.x0, loop.y0);
  sink.bezierCurveTo(loop.c1x, loop.c1y, loop.c2x, loop.c2y, loop.x1, loop.y1);
}

/** The colours the canvas draws with. */
export interface OverviewColors {
  readonly line: string;
  readonly lit: string;
  readonly wait: string;
  readonly box: string;
  readonly card: string;
  /**
   * The ring round the selected box, also the pinned box's inner ring; and
   * the pinned box's outer ring.
   */
  readonly selected: string;
  readonly pinned: string;
  readonly tone: Readonly<Record<string, string>>;
}

/** What the canvas draws on: the 2D context's drawing calls. */
export interface OverviewContext extends PathSink {
  setTransform(
    a: number,
    b: number,
    c: number,
    d: number,
    e: number,
    f: number,
  ): void;
  clearRect(x: number, y: number, w: number, h: number): void;
  beginPath(): void;
  rect(x: number, y: number, w: number, h: number): void;
  stroke(): void;
  fill(): void;
  setLineDash(segments: number[]): void;
  strokeStyle: unknown;
  fillStyle: unknown;
  globalAlpha: number;
  lineWidth: number;
}

export interface OverviewInput {
  readonly index: FlowIndex;
  readonly nodes: readonly { readonly id: string; readonly tone?: string }[];
  readonly edges: readonly { readonly kind: "level" | "wait" }[];
  /** The boxes lit, by id; null when nothing is. */
  readonly lit: ReadonlySet<string> | null;
  /** The edges lit, by edge index. */
  readonly litEdges: readonly number[];
  readonly dimmed: boolean;
  /** The selected box and the pinned box, by id. */
  readonly selected: string | null;
  readonly pinned: string | null;
  readonly loops: ReadonlyMap<number, Loop>;
  /** The points of each edge drawn straight, its ends on its boxes: straightEnds. */
  readonly straight: ReadonlyMap<number, Float64Array>;
  readonly cam: Camera;
  /** The view's size in css px, and device px per css px. */
  readonly width: number;
  readonly height: number;
  readonly dpr: number;
  /** One rem in css px: a box under a third of it on screen is a mark. */
  readonly remPx: number;
  readonly colors: OverviewColors;
}

/** The dash-dot of an edge drawn straight, in screen px. */
export const STRAIGHT_DASH: readonly number[] = [8, 3, 2, 3];
/** The long dashes of an edge within one level, in screen px. */
export const FLAT_DASH: readonly number[] = [16, 4];
/** The short dashes of an edge against the flow, in screen px. */
export const REVERSED_DASH: readonly number[] = [6, 4];
/** The dots of a wait edge, in screen px. */
export const WAIT_DASH: readonly number[] = [2, 5];

/**
 * Each style's dashes, in screen px; none for a solid line. Each differs
 * from every other in rhythm, by the count of dashes in a repeat or by half
 * again the length, so a person tells them apart at a glance.
 */
export const EDGE_DASH: Readonly<Record<EdgeStyle, readonly number[]>> = {
  line: [],
  wait: WAIT_DASH,
  flat: FLAT_DASH,
  reversed: REVERSED_DASH,
  straight: STRAIGHT_DASH,
  waitStraight: STRAIGHT_DASH,
};

/** A style's dashes as an SVG stroke-dasharray; undefined for a solid line. */
export function dashArray(style: EdgeStyle): string | undefined {
  const dash = EDGE_DASH[style];
  return dash.length === 0 ? undefined : dash.join(" ");
}

const everything = new WeakMap<FlowIndex, Visible>();
const ALL: Rect = { x0: -Infinity, y0: -Infinity, x1: Infinity, y1: Infinity };

/** What the view shows: the whole index, looked up once, when the view holds the whole drawing. */
function inView(index: FlowIndex, view: Rect): Visible {
  const { layout } = index;
  if (
    view.x0 > 0 ||
    view.y0 > 0 ||
    view.x1 < layout.width ||
    view.y1 < layout.height
  ) {
    return queryVisible(index, view);
  }
  let all = everything.get(index);
  if (all === undefined) {
    all = queryVisible(index, ALL);
    everything.set(index, all);
  }
  return all;
}

/** A frame's work on the page's side: what a test bounds, with no clock. */
export interface DrawWork {
  /** Steps of the frame's own loops: boxes, edges and lit edges looked at. */
  readonly steps: number;
  /** The level bands and boxes, and the runs, its query looked at. */
  readonly visited: number;
  readonly scanned: number;
}

/**
 * Draws the far-out view: every box in view as a mark, every line in one
 * path per style. Where a curve would bend by less than a screen px, a run is
 * drawn through its points as straight steps; a box under a third of a rem on
 * screen is one fill in its tone, not a card under a tone. Returns its work.
 */
export function drawOverview(
  ctx: OverviewContext,
  input: OverviewInput,
): DrawWork {
  const { index, nodes, edges, lit, dimmed, cam, colors, dpr, loops } = input;
  let steps = 0;
  const { layout, boxWidth, boxHeight } = index;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(
    0,
    0,
    Math.round(input.width * dpr),
    Math.round(input.height * dpr),
  );
  ctx.setTransform(dpr * cam.k, 0, 0, dpr * cam.k, dpr * cam.x, dpr * cam.y);
  const asked = index.query;
  const now = inView(index, visibleRect(cam, input.width, input.height, 0));
  const queried = index.query !== asked;
  const shown = lit !== null && dimmed;
  const curves = layout.bend.control * cam.k >= 1;
  const trace = (pts: ArrayLike<number>, from: number, to: number) => {
    if (curves) {
      traceRun(pts, from, to, layout.direction, layout.bend, ctx);
      return;
    }
    if (to - from < 2) return;
    ctx.moveTo(pts[2 * from], pts[2 * from + 1]);
    for (let p = from + 1; p < to; p += 1)
      ctx.lineTo(pts[2 * p], pts[2 * p + 1]);
  };
  const traceEdge = (e: number) => {
    const loop = loops.get(e);
    if (loop !== undefined) {
      traceLoop(loop, ctx);
      return;
    }
    const ends = input.straight.get(e);
    if (ends !== undefined) {
      traceStraight(ends, 0, ends.length / 2, ctx);
      return;
    }
    const run = edgeRun(layout, e);
    if (run === null) return;
    if (drawnStraight(layout.route[e])) {
      traceStraight(layout.points, run[0], run[1], ctx);
    } else trace(layout.points, run[0], run[1]);
  };

  // Lines, one path per style; lit ones last, whole, their trunk's part too.
  const litSet = new Set(input.litEdges);
  const byStyle: Record<EdgeStyle, number[]> = {
    line: [],
    wait: [],
    straight: [],
    waitStraight: [],
    flat: [],
    reversed: [],
  };
  const litShown: number[] = [];
  for (const e of now.edges) {
    steps += 1;
    if (litSet.has(e)) litShown.push(e);
    else byStyle[edgeStyle(layout.route[e], edges[e]?.kind)].push(e);
  }
  if (litSet.size > 0) {
    const shownNow = new Set(litShown);
    const trunks = new Set(now.trunks);
    for (const e of litSet) {
      steps += 1;
      if (!shownNow.has(e) && trunks.has(layout.trunkOf[e])) litShown.push(e);
    }
  }
  const stroke = (
    color: string,
    alpha: number,
    width: number,
    dash: readonly number[],
    draw: () => void,
  ) => {
    ctx.beginPath();
    draw();
    ctx.strokeStyle = color;
    ctx.globalAlpha = alpha;
    ctx.lineWidth = width / cam.k;
    ctx.setLineDash(dash.map((d) => d / cam.k));
    ctx.stroke();
  };
  stroke(colors.line, shown ? 0.14 : 0.5, 1, [], () => {
    for (const e of byStyle.line) traceEdge(e);
    for (const t of now.trunks) {
      steps += 1;
      trace(layout.trunkPoints, layout.trunkStart[t], layout.trunkStart[t + 1]);
    }
  });
  // Far out, a wait edge is one line among thousands: it keeps its hue and
  // its dashes, but not the weight that would hide the rest.
  stroke(colors.wait, shown ? 0.25 : 0.6, 1, WAIT_DASH, () => {
    for (const e of byStyle.wait) traceEdge(e);
  });
  stroke(colors.line, shown ? 0.25 : 0.9, 1, STRAIGHT_DASH, () => {
    for (const e of byStyle.straight) traceEdge(e);
  });
  stroke(colors.wait, shown ? 0.25 : 0.9, 1, STRAIGHT_DASH, () => {
    for (const e of byStyle.waitStraight) traceEdge(e);
  });
  stroke(colors.line, shown ? 0.25 : 0.9, 1, FLAT_DASH, () => {
    for (const e of byStyle.flat) traceEdge(e);
  });
  stroke(colors.line, shown ? 0.25 : 0.9, 1, REVERSED_DASH, () => {
    for (const e of byStyle.reversed) traceEdge(e);
  });
  // Lit edges keep their style's dashes, as the page's lit lines do.
  const litByStyle = new Map<EdgeStyle, number[]>();
  for (const e of litShown) {
    const style = edgeStyle(layout.route[e], edges[e]?.kind);
    const list = litByStyle.get(style);
    if (list === undefined) litByStyle.set(style, [e]);
    else list.push(e);
  }
  for (const [style, lits] of litByStyle) {
    stroke(colors.lit, 1, 2, EDGE_DASH[style], () => {
      for (const e of lits) {
        if (loops.has(e) || drawnStraight(layout.route[e])) {
          traceEdge(e);
          continue;
        }
        const whole = edgePath(layout, e);
        trace(whole, 0, whole.length / 2);
      }
    });
  }

  // Boxes: one path per colour and strength. A card under its tone, as the
  // page draws one; a mark too small for that is one fill in its tone. The
  // lit, selected and pinned boxes are kept apart and drawn last.
  const markBelow = input.remPx / 3 / cam.k;
  // Strengths: a mark's, dimmed and plain; then a tone over a card's.
  const STRENGTH = [1, 0.3, 0.75, 1, 0.18, 0.45] as const;
  const cards: [number[], number[]] = [[], []];
  const fills = new Map<string, number[][]>();
  const litBoxes: number[] = [];
  let selectedAt = -1;
  let pinnedAt = -1;
  for (const i of now.nodes) {
    steps += 1;
    const node = nodes[i];
    if (node !== undefined) {
      if (node.id === input.selected) selectedAt = i;
      if (node.id === input.pinned) pinnedAt = i;
    }
    const on = node !== undefined && (lit?.has(node.id) ?? false);
    if (on) {
      litBoxes.push(i);
      continue;
    }
    const dim = shown;
    const color = (node?.tone && colors.tone[node.tone]) || colors.box;
    let byStrength = fills.get(color);
    if (byStrength === undefined) {
      byStrength = [[], [], [], [], [], []];
      fills.set(color, byStrength);
    }
    const strength = dim ? 1 : 2;
    if (Math.min(boxWidth[i], boxHeight[i]) < markBelow) {
      byStrength[strength].push(i);
      continue;
    }
    cards[dim ? 1 : 0].push(i);
    byStrength[3 + strength].push(i);
  }
  // A kept box is never under a quarter rem on screen: it grows round its centre.
  const least = input.remPx / 4 / cam.k;
  const box = (i: number, grow: boolean, out = 0) => {
    const w = (grow ? Math.max(boxWidth[i], least) : boxWidth[i]) + 2 * out;
    const h = (grow ? Math.max(boxHeight[i], least) : boxHeight[i]) + 2 * out;
    ctx.rect(
      layout.x[i] + (boxWidth[i] - w) / 2,
      layout.y[i] + (boxHeight[i] - h) / 2,
      w,
      h,
    );
  };
  const fill = (
    color: string,
    alpha: number,
    boxes: readonly number[],
    grow = false,
  ) => {
    if (boxes.length === 0) return;
    ctx.beginPath();
    for (const i of boxes) box(i, grow);
    ctx.fillStyle = color;
    ctx.globalAlpha = alpha;
    ctx.fill();
  };
  // Cards first, so every tone lands on one.
  fill(colors.card, 1, cards[0]);
  fill(colors.card, 0.45, cards[1]);
  for (const [color, byStrength] of fills) {
    byStrength.forEach((boxes, s) => {
      fill(color, STRENGTH[s], boxes);
    });
  }
  fill(colors.lit, 1, litBoxes, true);
  // The selected and the pinned box: in their own tone, under their rings.
  // A ring is an eighth of a rem wide, a sixteenth of a rem off the box.
  const ringWidth = input.remPx / 8 / cam.k;
  const ringGap = input.remPx / 16 / cam.k;
  const ring = (at: number, color: string, out: number) => {
    ctx.beginPath();
    box(at, true, out + ringWidth / 2);
    ctx.strokeStyle = color;
    ctx.globalAlpha = 1;
    ctx.lineWidth = ringWidth;
    ctx.setLineDash([]);
    ctx.stroke();
  };
  for (const at of pinnedAt === selectedAt
    ? [pinnedAt]
    : [selectedAt, pinnedAt]) {
    if (at < 0) continue;
    const node = nodes[at];
    const on = node !== undefined && (lit?.has(node.id) ?? false);
    fill(
      on ? colors.lit : (node?.tone && colors.tone[node.tone]) || colors.box,
      1,
      [at],
      true,
    );
    ring(at, colors.selected, ringGap);
    if (at === pinnedAt) ring(at, colors.pinned, ringGap + ringWidth);
  }
  ctx.globalAlpha = 1;
  return {
    steps,
    visited: queried ? index.visited : 0,
    scanned: queried ? index.scanned : 0,
  };
}
