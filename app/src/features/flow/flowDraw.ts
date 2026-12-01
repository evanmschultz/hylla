/**
 * What the flow surface draws beside the engine's own lines: the style of
 * each edge, the loop of an edge from a box to itself, the plain-words note
 * on the edges the engine could not route well, and the far-out view on one
 * canvas.
 *
 * Every edge the engine could not route well is drawn as such: a level edge
 * past the waypoint limit and a wait edge with no free route run straight
 * between their boxes, in a dash-dot of their own; an edge from a box to
 * itself is a small loop on the box's far side. The note says how many are
 * straight and how many name a box that is not there, so none is silent.
 *
 * Far out, the lit, the selected and the pinned boxes stay in sight: drawn
 * last, in their own colours, never under a quarter rem on screen, the
 * selected and the pinned one under a ring.
 */
import {
  edgeRun,
  type FlowIndex,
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
export type EdgeStyle = "line" | "wait" | "straight" | "waitStraight";

/** The style of edge k: by its route, and a wait edge by its kind too. */
export function edgeStyle(
  route: number,
  kind: "level" | "wait" | undefined,
): EdgeStyle {
  if (route === EdgeRoute.waitDirect) return "waitStraight";
  if (route === EdgeRoute.unrouted) return "straight";
  if (route === EdgeRoute.wait || kind === "wait") return "wait";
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

/** The edges the engine drew straight, and those it could not draw. */
export interface EdgeNotes {
  readonly straight: number;
  readonly notDrawn: number;
}

/** The engine's own counts. */
export function edgeNotes(layout: FlowIndex["layout"]): EdgeNotes {
  return {
    straight: layout.unrouted + layout.waitsDirect,
    notDrawn: layout.droppedEdges.length,
  };
}

/** The note in plain words: "3 edges drawn straight; 1 not drawn"; empty when there is nothing to say. */
export function edgeNotesText(notes: EdgeNotes): string {
  const edges = (n: number) => (n === 1 ? "1 edge" : `${n} edges`);
  if (notes.straight > 0 && notes.notDrawn > 0) {
    return `${edges(notes.straight)} drawn straight; ${notes.notDrawn} not drawn`;
  }
  if (notes.straight > 0) return `${edges(notes.straight)} drawn straight`;
  if (notes.notDrawn > 0) return `${edges(notes.notDrawn)} not drawn`;
  return "";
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
    const hit = queryVisible(index, { x0: cx, y0: cy, x1: cx, y1: cy });
    let i: number | undefined;
    let best = Number.POSITIVE_INFINITY;
    for (const j of hit.nodes) {
      const d = Math.hypot(
        layout.x[j] + boxWidth[j] / 2 - cx,
        layout.y[j] + boxHeight[j] / 2 - cy,
      );
      if (d < best) {
        best = d;
        i = j;
      }
    }
    if (i === undefined) continue;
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
  /** The rings round the selected box and the pinned box. */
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
export const STRAIGHT_DASH: readonly number[] = [6, 2, 1, 2];
const WAIT_DASH: readonly number[] = [2, 4];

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

/**
 * Draws the far-out view: every box in view as a mark, every line in one
 * path per style. Where a curve would bend by less than a screen px, a run is
 * drawn through its points as straight steps; a box under a third of a rem on
 * screen is one fill in its tone, not a card under a tone.
 */
export function drawOverview(ctx: OverviewContext, input: OverviewInput): void {
  const { index, nodes, edges, lit, dimmed, cam, colors, dpr, loops } = input;
  const { layout, boxWidth, boxHeight } = index;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(
    0,
    0,
    Math.round(input.width * dpr),
    Math.round(input.height * dpr),
  );
  ctx.setTransform(dpr * cam.k, 0, 0, dpr * cam.k, dpr * cam.x, dpr * cam.y);
  const now = inView(index, visibleRect(cam, input.width, input.height, 0));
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
  };
  const litShown: number[] = [];
  for (const e of now.edges) {
    if (litSet.has(e)) litShown.push(e);
    else byStyle[edgeStyle(layout.route[e], edges[e]?.kind)].push(e);
  }
  if (litSet.size > 0) {
    const shownNow = new Set(litShown);
    const trunks = new Set(now.trunks);
    for (const e of litSet) {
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
    for (const t of now.trunks)
      trace(layout.trunkPoints, layout.trunkStart[t], layout.trunkStart[t + 1]);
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
  stroke(colors.lit, 1, 2, [], () => {
    for (const e of litShown) {
      if (loops.has(e) || drawnStraight(layout.route[e])) {
        traceEdge(e);
        continue;
      }
      const whole = edgePath(layout, e);
      trace(whole, 0, whole.length / 2);
    }
  });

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
  // The selected and the pinned box: in their own tone, under a ring.
  for (const [at, color, width] of [
    [selectedAt, colors.selected, 2],
    [pinnedAt, colors.pinned, 3],
  ] as const) {
    if (at < 0) continue;
    const node = nodes[at];
    const on = node !== undefined && (lit?.has(node.id) ?? false);
    fill(
      on ? colors.lit : (node?.tone && colors.tone[node.tone]) || colors.box,
      1,
      [at],
      true,
    );
    ctx.beginPath();
    // The ring stands one screen px off the box.
    box(at, true, (width / 2 + 1) / cam.k);
    ctx.strokeStyle = color;
    ctx.globalAlpha = 1;
    ctx.lineWidth = width / cam.k;
    ctx.setLineDash([]);
    ctx.stroke();
  }
  ctx.globalAlpha = 1;
}
