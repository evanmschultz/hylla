/**
 * The FLOW layout drawn as SVG: boxes with readable names, the start of the
 * flow is up (left when it runs left to right, the default; top when it runs
 * top to bottom, DL-472; DL-470 item 3). The read-first
 * pages have their own look, and the reading path whole picture → 4/4 →
 * sections is drawn as one thick line. Scroll pans, pinch or Ctrl+scroll zooms, drag pans; on a
 * touch screen one finger pans and two pinch. Nothing reacts to the pointer
 * passing over a box (DL-469 item 3); a click or tap is the only trigger.
 */

import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type Ref,
} from "react";
import type { CanvasHandle, Insets } from "@/features/graph/PlanCosmosCanvas";
import type { EdgeKind, PlanData, PlanNode } from "./api";
import { type Chain, onChainPath } from "./chain";
import {
  COL_W,
  edgeKey,
  type FlowChain,
  type FlowDir,
  type FlowLayout,
  HEAD_LINE,
  NODE_H,
  NODE_W,
  type Point,
  ROW_H,
} from "./flowLayout";
import { nodeKind } from "./kinds";
import type { LabelMode } from "./options";

/** The smallest zoom a framing of named nodes picks (an option preview, a pin): they must all show. */
const MIN_K = 0.05;
/** The smallest zoom a framing picks by itself: 12.5px names stay at 11px or more. */
const READABLE_K = 0.9;
/** The smallest zoom a click's framing picks: names stay at 10px. */
const NEAR_K = 0.8;
/** The smallest zoom `Fit` picks: a box is 130px wide on screen and its name, drawn at 11px, keeps about 19 letters. */
const READ_K = 0.55;
const MAX_K = 2;
const PAD = 40;
/** Characters that fit a box at the 12.5px label size. */
const BOX_CHARS = 31;
const LABEL_PX = 12.5;
/** The smallest a name is drawn on screen, whatever the zoom. */
const MIN_SCREEN_PX = 11;
const DRAG_SLOP_PX = 6;

interface View {
  x: number;
  y: number;
  k: number;
}

function cut(text: string, n: number): string {
  return text.length <= n ? text : `${text.slice(0, n - 1)}…`;
}

/** A smooth S between two points across a gap between levels, along the flow. */
function bend(a: Point, b: Point, dir: FlowDir): string {
  if (dir === "tb") {
    const dy = Math.max(24, (b.y - a.y) / 2);
    return `C${a.x},${a.y + dy} ${b.x},${b.y - dy} ${b.x},${b.y}`;
  }
  const dx = Math.max(24, (b.x - a.x) / 2);
  return `C${a.x + dx},${a.y} ${b.x - dx},${b.y} ${b.x},${b.y}`;
}

/** Where an edge leaves a box: its downstream side (right when the flow runs left to right, bottom when top to bottom). */
function exitOf(p: Point, dir: FlowDir): Point {
  return dir === "lr" ? { x: p.x + NODE_W, y: p.y + NODE_H / 2 } : { x: p.x + NODE_W / 2, y: p.y + NODE_H };
}

/** Where an edge enters a box: its upstream side (left when the flow runs left to right, top when top to bottom). */
function entryOf(p: Point, dir: FlowDir): Point {
  return dir === "lr" ? { x: p.x, y: p.y + NODE_H / 2 } : { x: p.x + NODE_W / 2, y: p.y };
}

/** Through each waypoint's slot, then into the target; bends only in the gaps. */
function routedPath(a: Point, b: Point, way: readonly (readonly [Point, Point])[], dir: FlowDir): string {
  const start = exitOf(a, dir);
  const end = entryOf(b, dir);
  let d = `M${start.x},${start.y}`;
  let at = start;
  for (const [entry, exit] of way) {
    d += ` ${bend(at, entry, dir)} L${exit.x},${exit.y}`;
    at = exit;
  }
  return `${d} ${bend(at, end, dir)}`;
}

/** Room kept clear at each side of the gap after a level, so a lane never touches a box. */
const LANE_MARGIN = 10;
/** The most room one lane takes; fewer lanes in a gap sit no further apart than this. */
const LANE_STEP = 8;
/** How far a corridor runs from the boxes it passes: half the room between two stacked boxes. */
const CORRIDOR_PAD = 7;

interface Rect {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

/**
 * Every line the layout did not route (a wait, an option's effect, a line
 * between two blocks) as one path each, keyed `from>to`. A line leaves its
 * box into the gap after that box's level, runs along the gap in a lane of
 * its own, crosses on a corridor no box stands in, runs along the gap before
 * the target's level, and comes in at the target's upstream side. Every
 * block's levels sit on one grid, so no box stands in any gap; the corridor
 * is the free one nearest both ends, and the space past the whole drawing is
 * always free. `avoid` (the chain headers) is kept clear by the corridor too.
 */
function gapPaths(
  lines: readonly { from: string; to: string }[],
  layout: FlowLayout,
  avoid: readonly Rect[],
): Map<string, string> {
  const dir = layout.dir;
  // Written for left to right (levels are columns, gaps run up and down); top to bottom swaps the axes.
  const flip = (p: Point): Point => (dir === "lr" ? p : { x: p.y, y: p.x });
  const w = dir === "lr" ? NODE_W : NODE_H;
  const h = dir === "lr" ? NODE_H : NODE_W;
  const step = dir === "lr" ? COL_W : ROW_H;
  const gap = step - w;
  const boxes: Rect[] = [...layout.pos.values()].map((p) => {
    const q = flip(p);
    return { x0: q.x, y0: q.y, x1: q.x + w, y1: q.y + h };
  });
  const walls: Rect[] = [
    ...boxes,
    ...avoid.map((r) => {
      const a = flip({ x: r.x0, y: r.y0 });
      const b = flip({ x: r.x1, y: r.y1 });
      return { x0: Math.min(a.x, b.x), y0: Math.min(a.y, b.y), x1: Math.max(a.x, b.x), y1: Math.max(a.y, b.y) };
    }),
  ];
  const top = Math.min(...walls.map((r) => r.y0)) - 3 * CORRIDOR_PAD;
  const bottom = Math.max(...walls.map((r) => r.y1)) + 3 * CORRIDOR_PAD;
  const candidates = [
    top,
    bottom,
    ...walls.flatMap((r) => [r.y0 - CORRIDOR_PAD, r.y1 + CORRIDOR_PAD]),
  ];
  const ends = lines
    .map((e) => {
      const a = layout.pos.get(e.from);
      const b = layout.pos.get(e.to);
      return a && b ? { e, A: flip(a), B: flip(b) } : null;
    })
    .filter((x): x is { e: { from: string; to: string }; A: Point; B: Point } => x !== null);
  // One lane per source node in each gap, so lines from two nodes never lie on top of each other there.
  const lanesIn = new Map<number, string[]>();
  const use = (left: number, src: string) => {
    const k = Math.round(left);
    const list = lanesIn.get(k) ?? [];
    if (!list.includes(src)) list.push(src);
    lanesIn.set(k, list);
  };
  for (const { e, A, B } of ends) {
    use(A.x + w, e.from);
    use(B.x - gap, e.from);
  }
  for (const list of lanesIn.values()) list.sort();
  const laneX = (left: number, src: string) => {
    const list = lanesIn.get(Math.round(left)) ?? [src];
    const space = Math.min(LANE_STEP, (gap - 2 * LANE_MARGIN) / list.length);
    return left + LANE_MARGIN + space * (list.indexOf(src) + 0.5);
  };
  const free = (y: number, lo: number, hi: number) =>
    !walls.some((r) => r.x0 < hi && r.x1 > lo && y > r.y0 - 2 && y < r.y1 + 2);
  const out = new Map<string, string>();
  for (const { e, A, B } of ends) {
    const ys = A.y + h * 0.3;
    const yt = B.y + h * 0.7;
    const x1 = laneX(A.x + w, e.from);
    const x2 = laneX(B.x - gap, e.from);
    const pts: Point[] = [{ x: A.x + w, y: ys }, { x: x1, y: ys }];
    if (Math.abs(A.x + w - (B.x - gap)) < 1) {
      pts.push({ x: x1, y: yt });
    } else {
      const lo = Math.min(x1, x2);
      const hi = Math.max(x1, x2);
      let best = top;
      let cost = Number.POSITIVE_INFINITY;
      for (const y of candidates) {
        const c = Math.abs(y - ys) + Math.abs(y - yt);
        if (c < cost && free(y, lo, hi)) {
          best = y;
          cost = c;
        }
      }
      pts.push({ x: x1, y: best }, { x: x2, y: best }, { x: x2, y: yt });
    }
    pts.push({ x: B.x, y: yt });
    out.set(edgeKey(e.from, e.to), `M${pts.map(flip).map((p) => `${p.x},${p.y}`).join(" L")}`);
  }
  return out;
}

/**
 * Every link between two md files' graphs, which sit apart across the flow,
 * as one path each, keyed `from>to`. A link never crosses a box and never
 * runs on top of a line from another node: it leaves its box into the gap
 * after that box's level, runs along that gap in a lane of its own to the
 * space between the two graphs, crosses there on a track of its own, and
 * comes back along the gap after the target's level, in its own lane again,
 * into the target's downstream side. Lanes and tracks belong to the link's
 * source node, so the links of one node share them and read as one bundle
 * that branches at each target; two nodes never share one. The ends sit low
 * on the box's side, clear of the Shapes lines that leave from its middle.
 */
function touchPaths(
  touches: readonly { from: string; to: string }[],
  layout: FlowLayout,
): Map<string, string> {
  const dir = layout.dir;
  // Written for left to right (levels are columns, gaps run up and down); top to bottom swaps the axes.
  const flip = (p: Point): Point => (dir === "lr" ? p : { x: p.y, y: p.x });
  const w = dir === "lr" ? NODE_W : NODE_H;
  const h = dir === "lr" ? NODE_H : NODE_W;
  const step = dir === "lr" ? COL_W : ROW_H;
  const gap = step - w;
  const ends = touches
    .map((e) => {
      const a = layout.pos.get(e.from);
      const b = layout.pos.get(e.to);
      return a && b ? { e, A: flip(a), B: flip(b) } : null;
    })
    .filter((x): x is { e: { from: string; to: string }; A: Point; B: Point } => x !== null);
  // Who uses each level's gap: one lane per source node in it.
  const lanesIn = new Map<number, string[]>();
  const use = (col: number, src: string) => {
    const list = lanesIn.get(col) ?? [];
    if (!list.includes(src)) list.push(src);
    lanesIn.set(col, list);
  };
  for (const { e, A, B } of ends) {
    use(Math.round(A.x), e.from);
    use(Math.round(B.x), e.from);
  }
  for (const list of lanesIn.values()) list.sort();
  const laneX = (x: number, src: string) => {
    const list = lanesIn.get(Math.round(x)) ?? [src];
    const space = Math.min(LANE_STEP, (gap - 2 * LANE_MARGIN) / list.length);
    return x + w + LANE_MARGIN + space * (list.indexOf(src) + 0.5);
  };
  // The areas, across the flow, in the flipped frame.
  const spans = layout.areas.map((r) => (dir === "lr" ? { lo: r.y, hi: r.y + r.h } : { lo: r.x, hi: r.x + r.w }));
  const spanOf = (p: Point) => spans.findIndex((s) => p.y >= s.lo && p.y <= s.hi);
  // One track per source in each space between two graphs.
  const tracksIn = new Map<string, string[]>();
  const pairOf = (A: Point, B: Point) => {
    const i = spanOf(A);
    const j = spanOf(B);
    return i < 0 || j < 0 || i === j ? null : ([Math.min(i, j), Math.max(i, j)] as const);
  };
  const sortedSources = [...new Set(ends.map((x) => x.e.from))].sort((p, q) => {
    const a = ends.find((x) => x.e.from === p)?.A.x ?? 0;
    const b = ends.find((x) => x.e.from === q)?.A.x ?? 0;
    return a - b;
  });
  for (const src of sortedSources) {
    for (const { e, A, B } of ends) {
      if (e.from !== src) continue;
      const pair = pairOf(A, B);
      if (pair === null) continue;
      const k = `${pair[0]}-${pair[1]}`;
      const list = tracksIn.get(k) ?? [];
      if (!list.includes(src)) list.push(src);
      tracksIn.set(k, list);
    }
  }
  const trackY = (A: Point, B: Point, src: string): number => {
    const pair = pairOf(A, B);
    if (pair === null) return (A.y + B.y) / 2;
    const lo = spans[pair[0]].hi;
    const hi = spans[pair[1]].lo;
    const list = tracksIn.get(`${pair[0]}-${pair[1]}`) ?? [src];
    const space = Math.min(LANE_STEP + 4, (hi - lo - 2 * LANE_MARGIN) / list.length);
    return lo + LANE_MARGIN + space * (list.indexOf(src) + 0.5);
  };
  // Several nodes' links into one box come in at heights of their own on its side.
  const into = new Map<string, string[]>();
  for (const { e } of ends) {
    const list = into.get(e.to) ?? [];
    if (!list.includes(e.from)) list.push(e.from);
    into.set(e.to, list);
  }
  const out = new Map<string, string>();
  for (const { e, A, B } of ends) {
    const sy = A.y + h * 0.78;
    const near = into.get(e.to) ?? [e.from];
    const ty = B.y + h * (0.56 + (0.4 * (near.indexOf(e.from) + 0.5)) / near.length);
    const sx = laneX(A.x, e.from);
    const tx = laneX(B.x, e.from);
    const my = trackY(A, B, e.from);
    const pts: Point[] = [
      { x: A.x + w, y: sy },
      { x: sx, y: sy },
      { x: sx, y: my },
      { x: tx, y: my },
      { x: tx, y: ty },
      { x: B.x + w, y: ty },
    ].map(flip);
    out.set(edgeKey(e.from, e.to), `M${pts.map((p) => `${p.x},${p.y}`).join(" L")}`);
  }
  return out;
}

export interface FlowCanvasProps {
  data: PlanData;
  layout: FlowLayout;
  /** An md's name, for the frame round its graph when several are shown. */
  areaLabel?: (key: string) => string;
  palette: ReadonlyMap<string, string>;
  chain: Chain | null;
  selected: string | null;
  preview: { from: string; targets: ReadonlySet<string>; option: string } | null;
  /** Edge kinds the chain counts: only those are lit, and `changes` is drawn only then. */
  counted: ReadonlySet<EdgeKind>;
  /** "chain": names only on the focus and its chain (sections only when nothing is clicked). */
  labels: LabelMode;
  /** "Group by section": each node's section, and a section's short name, for the bands. */
  groups: { of: (id: string) => string | null; name: (section: string) => string } | null;
  /** `at` is where the pointer was, in page px, for the loading mark. */
  onNodeClick: (id: string, at: { x: number; y: number }) => void;
  onBackgroundClick: () => void;
  onCamera: () => void;
  /** A node's title, for a chain's header. */
  titleOf: (id: string) => string;
  /** What answering a node unblocks, in the md's words; "" when the md does not say. */
  unblocksOf: (id: string) => string;
  /** What `Fit` frames: the chain in focus, or the start of the flow when nothing is clicked. */
  fitTarget: { ids: readonly string[]; label: string };
  /** What covers the canvas now (the box, a sheet, a legend), so the bar's fits frame the part left free. */
  coveredBy: () => Insets;
  ref?: Ref<CanvasHandle>;
}

/** The header over one chain: each head and what answering it unblocks. Text only; the svg is hidden from screen readers, the box says the same. */
function ChainHeader({
  c,
  k,
  dim,
  shown,
  titleOf,
  unblocksOf,
}: {
  c: FlowChain;
  k: number;
  dim: boolean;
  /** The part of the drawing on screen, across, in layout units. */
  shown: { x0: number; x1: number };
  titleOf: (id: string) => string;
  unblocksOf: (id: string) => string;
}): React.ReactElement {
  // Readable when zoomed out, never larger than a line's room (HEAD_LINE).
  const font = Math.min(HEAD_LINE / 1.3, Math.max(13, MIN_SCREEN_PX / k));
  // The words sit in the part of the header on screen, so a header running
  // past the view's edge ends in "…" there, never cut through a letter.
  const textX0 = Math.max(c.x, shown.x0);
  const textX1 = Math.min(c.x + c.w, shown.x1);
  // Dimmed, the words turn grey but stay at full strength: see on the node boxes below.
  return (
    <g data-chain-head={c.key} data-dim={dim ? "true" : undefined} pointerEvents="none">
      <rect x={c.x - 6} y={c.y} width={c.w + 12} height={c.h} rx={10} fill="var(--background)" fillOpacity={0.94} stroke="var(--chain)" strokeOpacity={dim ? 0.15 : 0.45} />
      {textX1 - textX0 > 0 && (
      <foreignObject x={textX0} y={c.y + 2} width={textX1 - textX0} height={c.h - 4}>
        <div style={{ fontSize: font, lineHeight: 1.25, color: dim ? "var(--muted-foreground)" : "var(--foreground)" }}>
          {c.heads.map((id) => {
            const u = unblocksOf(id);
            return (
              <p
                key={id}
                style={{
                  margin: 0,
                  overflow: "hidden",
                  display: "-webkit-box",
                  WebkitBoxOrient: "vertical",
                  WebkitLineClamp: c.single ? Math.max(1, Math.floor((c.h - 4) / (font * 1.25))) : 1,
                }}
              >
                {!c.single && <b>{titleOf(id)} </b>}
                <span style={{ color: dim ? "var(--muted-foreground)" : "var(--chain)", fontWeight: 600 }}>→ unblocks: </span>
                {u || "not said in the md"}
              </p>
            );
          })}
        </div>
      </foreignObject>
      )}
    </g>
  );
}

export function FlowCanvas({
  data,
  layout,
  areaLabel,
  palette,
  chain,
  selected,
  preview,
  counted,
  labels,
  groups,
  onNodeClick,
  onBackgroundClick,
  onCamera,
  titleOf,
  unblocksOf,
  fitTarget,
  coveredBy,
  ref,
}: FlowCanvasProps): React.ReactElement {
  const hostRef = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ x: PAD, y: PAD, k: 1 });
  const viewRef = useRef(view);
  viewRef.current = view;
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const pinch = useRef<{ dist: number; k: number; cx: number; cy: number; vx: number; vy: number } | null>(null);

  useEffect(() => {
    onCamera();
  }, [view, onCamera]);

  // The host's size as state, so the zoom floor and the part on screen follow a resize.
  const [hostSize, setHostSize] = useState<{ width: number; height: number } | null>(null);
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const ro = new ResizeObserver(() => {
      const next = { width: host.clientWidth, height: host.clientHeight };
      setHostSize((s) => (s && s.width === next.width && s.height === next.height ? s : next));
    });
    ro.observe(host);
    return () => ro.disconnect();
  }, []);

  /**
   * What a framing of these nodes (all when null) must hold, in layout units.
   * Everything: the boxes, every file's frame (its name and border) and every
   * chain header. Some nodes: their boxes, and the header over any chain they head.
   */
  const extentOf = useCallback(
    (ids: readonly string[] | null) => {
      const pts = (ids ?? [...layout.pos.keys()])
        .map((id) => layout.pos.get(id))
        .filter((p): p is Point => p !== undefined);
      if (pts.length === 0) return null;
      const named = ids === null ? null : new Set(ids);
      const heads = layout.chains
        .filter((c) => named === null || c.heads.some((id) => named.has(id)))
        .map((c) => ({ x0: c.x - 6, y0: c.y, x1: c.x + c.w + 6, y1: c.y + c.h }));
      const rects =
        ids === null
          ? [...layout.areas.map((a) => ({ x0: a.x - 24, y0: a.y - 8, x1: a.x + a.w + 24, y1: a.y + a.h + 16 })), ...heads]
          : heads;
      return {
        pts,
        minX: Math.min(...pts.map((p) => p.x), ...rects.map((r) => r.x0)),
        minY: Math.min(...pts.map((p) => p.y), ...rects.map((r) => r.y0)),
        maxX: Math.max(...pts.map((p) => p.x + NODE_W), ...rects.map((r) => r.x1)),
        maxY: Math.max(...pts.map((p) => p.y + NODE_H), ...rects.map((r) => r.y1)),
      };
    },
    [layout],
  );

  /**
   * The smallest zoom by hand: the Whole file picture, where everything
   * already shows. Past it a zoom out only shrinks the picture and its names.
   */
  const whole = useMemo(() => extentOf(null), [extentOf]);
  const floorK =
    whole && hostSize
      ? Math.max(
          0.01,
          Math.min(
            1,
            (hostSize.width - 2 * PAD) / (whole.maxX - whole.minX),
            (hostSize.height - 2 * PAD) / (whole.maxY - whole.minY),
          ),
        )
      : MIN_K;
  const floorRef = useRef(floorK);
  floorRef.current = floorK;
  /** Zooming out never jumps in: below the floor (a Whole file with the box open) the floor is where the view already is. */
  const floorFor = (k: number) => Math.min(floorRef.current, k);
  const atFloor = view.k <= floorK * 1.001;
  const atMax = view.k >= MAX_K * 0.999;

  /**
   * Frames these nodes (all when null) in the uncovered part of the view.
   * `floor` keeps the names readable: below it the frame starts at the left
   * and the rest is a scroll away, rather than everything shrunk past reading.
   */
  const fitTo = useCallback(
    (ids: readonly string[] | null, floor = MIN_K, insets: Insets = {}): View | null => {
      const host = hostRef.current;
      if (host === null) return null;
      const b = host.getBoundingClientRect();
      const ext = extentOf(ids);
      if (ext === null) return null;
      // Set at once, not on the next render, so a framing the page asks for in
      // the same commit (a resize's fitNear) starts from this one.
      const put = (v: View) => {
        viewRef.current = v;
        setView(v);
        return v;
      };
      const { pts, minX, minY, maxX, maxY } = ext;
      const l = insets.left ?? 0;
      const t = insets.top ?? 0;
      const w = b.width - l - (insets.right ?? 0);
      const h = b.height - t - (insets.bottom ?? 0);
      const fitK = Math.min(1, (w - 2 * PAD) / (maxX - minX), (h - 2 * PAD) / (maxY - minY));
      let k = Math.max(floor, fitK);
      const boxMinX = Math.min(...pts.map((p) => p.x));
      const boxMinY = Math.min(...pts.map((p) => p.y));
      // Too wide, left to right: the frame starts at the left, and its right
      // edge would cut through a level's boxes. Show that level whole instead,
      // while names stay readable (READ_K); else keep the cut, as a hint.
      if (layout.dir === "lr" && (maxX - minX) * k > w - 2 * PAD && floor > READ_K) {
        const edge = (w - PAD) / k - (boxMinX - minX);
        const level = Math.floor(edge / COL_W);
        const into = edge - level * COL_W;
        if (into > 2 && into < NODE_W) {
          // The edge lands mid-gap after that level: the lines leaving it show, the next level's boxes do not.
          const snapped = (w - PAD) / (boxMinX - minX + level * COL_W + NODE_W + (COL_W - NODE_W) / 2);
          if (snapped >= READ_K) k = snapped;
        }
      }
      const spanW = (maxX - minX) * k;
      const spanH = (maxY - minY) * k;
      const fitsW = spanW <= w - 2 * PAD;
      const fitsH = spanH <= h - 2 * PAD;
      const centreX = l + (w - (maxX + minX) * k) / 2;
      const centreY = t + (h - (maxY + minY) * k) / 2;
      // Too big to fit: the start of the flow shows first, centred across on
      // the top-level nodes, and the rest is a scroll away. With several md
      // files apart, on the first file's top-level nodes, never the empty
      // space between the files.
      const first = layout.areas.length > 1 ? layout.areas[0] : null;
      const inFirst = (p: Point) =>
        first === null ||
        (p.x >= first.x && p.x <= first.x + first.w && p.y >= first.y && p.y <= first.y + first.h);
      if (layout.dir === "tb") {
        const tops = pts.filter((p) => p.y === boxMinY);
        const roots = tops.some(inFirst) ? tops.filter(inFirst) : tops;
        const rootX = roots.reduce((s, p) => s + p.x + NODE_W / 2, 0) / roots.length;
        return put({ k, x: fitsW ? centreX : l + w / 2 - rootX * k, y: fitsH ? centreY : t + PAD - minY * k });
      }
      const lefts = pts.filter((p) => p.x === boxMinX);
      const roots = lefts.some(inFirst) ? lefts.filter(inFirst) : lefts;
      const rootY = roots.reduce((s, p) => s + p.y + NODE_H / 2, 0) / roots.length;
      return put({ k, x: fitsW ? centreX : l + PAD - minX * k, y: fitsH ? centreY : t + h / 2 - rootY * k });
    },
    [layout, extentOf],
  );

  /**
   * The Whole file zoom for the host as it is now, less what covers it: the
   * floor a resize brings the view back to, so a zoom out at a small size
   * never leaves a tiny picture on a large one.
   */
  const wholeK = useCallback(
    (insets: Insets = {}) => {
      const host = hostRef.current;
      if (host === null || whole === null) return MIN_K;
      const w = host.clientWidth - (insets.left ?? 0) - (insets.right ?? 0);
      const h = host.clientHeight - (insets.top ?? 0) - (insets.bottom ?? 0);
      return Math.max(0.01, Math.min(1, (w - 2 * PAD) / (whole.maxX - whole.minX), (h - 2 * PAD) / (whole.maxY - whole.minY)));
    },
    [whole],
  );
  /**
   * The start picture: the view the load framing or `Fit start` set, and how
   * to frame it again. While the view is still it, nobody has moved it, so a
   * resize frames the start again for the new shape rather than keeping a middle.
   */
  const startRef = useRef<{ view: View | null; again: (insets: Insets) => View | null } | null>(null);
  const fitTargetRef = useRef(fitTarget);
  fitTargetRef.current = fitTarget;

  // A new layout (pin or filter change) starts framed and readable, before the
  // first paint so it never shows unframed. Keyed on where the boxes stand,
  // not on the layout object: every write reads the file back and builds a new
  // one, and a comment or an answer must not throw the view back to the start.
  const shapeKey = useMemo(
    () => `${layout.dir}|${[...layout.pos].map(([id, p]) => `${id}:${p.x},${p.y}`).join(",")}`,
    [layout],
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the shape on purpose
  useLayoutEffect(() => {
    const again = () => fitTo(null, READABLE_K);
    startRef.current = { view: again(), again };
  }, [shapeKey]);

  useImperativeHandle(
    ref,
    () => ({
      screenPos(id) {
        const p = layout.pos.get(id);
        if (!p) return null;
        const v = viewRef.current;
        return {
          x: v.x + (p.x + NODE_W / 2) * v.k,
          y: v.y + (p.y + NODE_H / 2) * v.k,
          r: (NODE_W / 2) * v.k,
        };
      },
      screenRect(id) {
        const p = layout.pos.get(id);
        if (!p) return null;
        const v = viewRef.current;
        // The "changed by" tag sits 18px above a marked box.
        return { x: v.x + p.x * v.k, y: v.y + (p.y - 18) * v.k, w: NODE_W * v.k, h: (NODE_H + 18) * v.k };
      },
      reveal(id, insets = {}) {
        const p = layout.pos.get(id);
        const host = hostRef.current;
        if (!p || host === null) return;
        const b = host.getBoundingClientRect();
        const v = viewRef.current;
        const l = insets.left ?? 0;
        const t = insets.top ?? 0;
        const r = b.width - (insets.right ?? 0);
        const bt = b.height - (insets.bottom ?? 0);
        const sx = v.x + p.x * v.k;
        const sy = v.y + p.y * v.k;
        const inside =
          sx >= l + PAD / 2 &&
          sy >= t + PAD / 2 &&
          sx + NODE_W * v.k <= r - PAD / 2 &&
          sy + NODE_H * v.k <= bt - PAD / 2;
        if (inside) return;
        // Off screen: centre it in the uncovered part, so what lies on both
        // sides of it shows too.
        setView({
          ...v,
          x: (l + r) / 2 - (p.x + NODE_W / 2) * v.k,
          y: (t + bt) / 2 - (p.y + NODE_H / 2) * v.k,
        });
      },
      // Every named node must show, uncovered (an option preview): that
      // outranks the reading floor, and the legend names them in full.
      fit(ids, insets) {
        fitTo(ids, MIN_K, insets);
      },
      // A click: the node and its immediate neighbours, in the part the box
      // leaves free. Never zooms in past where the view is (or the Whole file
      // floor, if it is below that), and never below NEAR_K; when they cannot
      // all fit, the node itself is centred.
      fitNear(ids, insets = {}) {
        const host = hostRef.current;
        const pts = ids.map((id) => layout.pos.get(id)).filter((p): p is Point => p !== undefined);
        if (host === null || pts.length === 0) return;
        const b = host.getBoundingClientRect();
        // Zoomed out past the Whole file picture (a zoom out at a smaller
        // size): back to it first, about the middle, then frame from there.
        const v0 = viewRef.current;
        const floor = wholeK(insets);
        const v =
          v0.k >= floor * 0.999
            ? v0
            : {
                k: floor,
                x: b.width / 2 - ((b.width / 2 - v0.x) * floor) / v0.k,
                y: b.height / 2 - ((b.height / 2 - v0.y) * floor) / v0.k,
              };
        const l = insets.left ?? 0;
        const t = insets.top ?? 0;
        const w = b.width - l - (insets.right ?? 0);
        const h = b.height - t - (insets.bottom ?? 0);
        const minX = Math.min(...pts.map((p) => p.x));
        const minY = Math.min(...pts.map((p) => p.y));
        const maxX = Math.max(...pts.map((p) => p.x + NODE_W));
        const maxY = Math.max(...pts.map((p) => p.y + NODE_H));
        const inside = (k: number, x: number, y: number) =>
          x + minX * k >= l + PAD / 2 &&
          y + minY * k >= t + PAD / 2 &&
          x + maxX * k <= l + w - PAD / 2 &&
          y + maxY * k <= t + h - PAD / 2;
        if (inside(v.k, v.x, v.y)) {
          if (v !== v0) setView(v);
          return;
        }
        const fitK = Math.min((w - 2 * PAD) / (maxX - minX), (h - 2 * PAD) / (maxY - minY));
        const k = Math.min(v.k, Math.max(NEAR_K, fitK));
        if (fitK >= NEAR_K || fitK >= v.k) {
          setView({ k, x: l + (w - (maxX + minX) * k) / 2, y: t + (h - (maxY + minY) * k) / 2 });
          return;
        }
        const f = pts[0];
        setView({ k, x: l + w / 2 - (f.x + NODE_W / 2) * k, y: t + h / 2 - (f.y + NODE_H / 2) * k });
      },
      keepPlace(shift, insets = {}) {
        const v = viewRef.current;
        const start = startRef.current;
        if (start !== null && v === start.view) {
          start.view = start.again(insets);
          return;
        }
        const host = hostRef.current;
        if (host === null) return;
        const moved = { k: v.k, x: v.x + shift.dx, y: v.y + shift.dy };
        const floor = wholeK(insets);
        if (moved.k >= floor * 0.999) {
          setView(moved);
          return;
        }
        const cx = host.clientWidth / 2;
        const cy = host.clientHeight / 2;
        setView({ k: floor, x: cx - ((cx - moved.x) * floor) / moved.k, y: cy - ((cy - moved.y) * floor) / moved.k });
      },
    }),
    [layout, fitTo, wholeK],
  );

  // Wheel: a passive React listener cannot stop the page scrolling, so this
  // one is attached by hand.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const v = viewRef.current;
      if (e.ctrlKey || e.metaKey) {
        const b = host.getBoundingClientRect();
        const cx = e.clientX - b.left;
        const cy = e.clientY - b.top;
        const k = Math.min(MAX_K, Math.max(floorFor(v.k), v.k * Math.exp(-e.deltaY * 0.01)));
        setView({ k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k });
      } else {
        setView({ ...v, x: v.x - e.deltaX, y: v.y - e.deltaY });
      }
    };
    host.addEventListener("wheel", onWheel, { passive: false });
    return () => host.removeEventListener("wheel", onWheel);
  }, []);

  const zoomBy = (factor: number) => {
    const host = hostRef.current;
    if (host === null) return;
    const b = host.getBoundingClientRect();
    const v = viewRef.current;
    const k = Math.min(MAX_K, Math.max(floorFor(v.k), v.k * factor));
    const cx = b.width / 2;
    const cy = b.height / 2;
    setView({ k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k });
  };

  const lit = chain?.all ?? null;
  /** The drawing on screen, across, in layout units, less a small margin at each edge. */
  const shown =
    hostSize === null
      ? { x0: Number.NEGATIVE_INFINITY, x1: Number.POSITIVE_INFINITY }
      : { x0: (8 - view.x) / view.k, x1: (hostSize.width - 8 - view.x) / view.k };
  // Laid out by chain, a line from a read-first page or a section to a
  // decision would cross between chains; it is not drawn, and a click on the
  // page or section lights what it leads to instead.
  const hub = layout.hub;
  const structural = data.edges.filter(
    (e) =>
      (e.kind === "contains" || e.kind === "shapes") &&
      layout.pos.has(e.from) &&
      layout.pos.has(e.to) &&
      !(hub !== null && hub.has(e.from) !== hub.has(e.to)),
  );
  const edges = structural.filter((e) => layout.routes.has(edgeKey(e.from, e.to)));
  // Two ends in different blocks with no hub between them: routed through the gaps instead.
  const crossBlock = structural.filter((e) => !layout.routes.has(edgeKey(e.from, e.to)));
  const waits = data.edges.filter(
    (e) => e.kind === "blocked_by" && layout.pos.has(e.from) && layout.pos.has(e.to),
  );
  const touches = data.edges.filter(
    (e) => e.kind === "touches" && layout.pos.has(e.from) && layout.pos.has(e.to),
  );
  /** A touch is lit when the clicked node is one of its ends. */
  const touchFocus = chain?.focus ?? selected;
  /** The far ends of the clicked node's touches: shown in full, outlined in the touch colour. */
  const touchedNow = new Set(
    touchFocus === null
      ? []
      : touches.flatMap((e) => (e.from === touchFocus ? [e.to] : e.to === touchFocus ? [e.from] : [])),
  );
  const changeEdges = counted.has("changes")
    ? [
        ...new Map(
          data.edges
            .filter((e) => e.kind === "changes" && layout.pos.has(e.from) && layout.pos.has(e.to))
            .map((e) => [edgeKey(e.from, e.to), e] as const),
        ).values(),
      ]
    : [];
  const litEdge = (kind: EdgeKind, from: string, to: string) =>
    chain !== null && counted.has(kind) && onChainPath(chain, from, to);
  const dir = layout.dir;

  // The reading path: the whole picture, then the 4/4 (the read-first page that
  // holds the sections), then each section.
  const kindOf = new Map(data.nodes.map((n) => [n.id, n.kind]));
  const spine = new Set(
    data.edges
      .filter((e) => e.kind === "contains" && kindOf.get(e.from) === "context" && kindOf.get(e.to) === "group")
      .map((e) => e.from),
  );
  const onPath = (from: string, to: string) =>
    (kindOf.get(from) === "context" && spine.has(to)) || (spine.has(from) && kindOf.get(to) === "group");
  // Written inside the box: stacked look-ups leave no room above them.
  const readTag = (n: PlanNode): string => (n.parent === null ? "1" : spine.has(n.id) ? "2" : "Look-up");

  // One band per run of a section's nodes in a level, behind the boxes.
  const bands: { key: string; x: number; y: number; w: number; h: number; name: string }[] = [];
  if (groups !== null) {
    layout.columns.forEach((col, ci) => {
      let run: { sec: string; ids: string[] } | null = null;
      const close = () => {
        if (run === null) return;
        const ps = run.ids.map((id) => layout.pos.get(id) as Point);
        const x = Math.min(...ps.map((p) => p.x));
        const y = Math.min(...ps.map((p) => p.y));
        const w = Math.max(...ps.map((p) => p.x)) + NODE_W - x;
        const h = Math.max(...ps.map((p) => p.y)) + NODE_H - y;
        bands.push({ key: `${ci}-${run.sec}-${x}-${y}`, x, y, w, h, name: groups.name(run.sec) });
        run = null;
      };
      for (const id of col) {
        const sec = groups.of(id);
        if (sec === null || (run !== null && run.sec !== sec)) close();
        if (sec === null) continue;
        if (run === null) run = { sec, ids: [] };
        run.ids.push(id);
      }
      close();
    });
  }
  const previewEdges =
    preview === null
      ? []
      : [...preview.targets]
          .filter((t) => layout.pos.has(t) && layout.pos.has(preview.from))
          .map((t) => ({ from: preview.from, to: t }));
  // One routing per kind of line, so lines of one kind share their lanes;
  // worked out again only when the lines or the layout change, never on a pan.
  const lineKey = (ls: readonly { from: string; to: string }[]) => ls.map((e) => edgeKey(e.from, e.to)).join(",");
  const routeKey = `${lineKey(waits)}|${lineKey(changeEdges)}|${lineKey(previewEdges)}|${lineKey(crossBlock)}|${lineKey(touches)}`;
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the lines themselves
  const routed = useMemo(() => {
    const headerRects = layout.chains.map((c) => ({ x0: c.x - 6, y0: c.y, x1: c.x + c.w + 6, y1: c.y + c.h }));
    const gapRoutes = (lines: readonly { from: string; to: string }[]) => gapPaths(lines, layout, headerRects);
    return {
      wait: gapRoutes(waits),
      change: gapRoutes(changeEdges),
      preview: gapRoutes(previewEdges),
      cross: gapRoutes(crossBlock),
      touch: touchPaths(touches, layout),
    };
  }, [layout, routeKey]);

  const nodeBox = (n: PlanNode) => {
    const p = layout.pos.get(n.id);
    if (!p) return null;
    const kind = nodeKind(n);
    const inChain = lit === null || lit.has(n.id);
    const isFocus = chain?.focus === n.id;
    const isSelected = selected === n.id;
    const isPreview = preview?.targets.has(n.id) ?? false;
    const isTouched = touchedNow.has(n.id);
    const context = n.kind === "context";
    const group = n.kind === "group" || context;
    const named = labels === "all" || (chain === null ? group : chain.all.has(n.id));
    // Zoomed out, a name keeps a readable size on screen and is cut shorter,
    // so a framed chain of fifty still reads "P1 · Where…" rather than specks.
    const fontSize = Math.min(NODE_H * 0.9, Math.max(LABEL_PX, MIN_SCREEN_PX / view.k));
    const chars = Math.max(4, Math.floor((BOX_CHARS * LABEL_PX) / fontSize));
    const marked = kind === "answered" || kind === "needs you";
    const stroke = isPreview
      ? "var(--preview)"
      : isFocus || (lit !== null && inChain)
        ? "var(--chain)"
        : isTouched
          ? "var(--touch)"
          : "var(--border)";
    // A dimmed node can still be clicked, so its words must stay readable (WCAG 1.4.3):
    // only the box fades; the name and the ✓ turn grey at full strength.
    const dimmed = !(inChain || isPreview || isTouched);
    return (
      <g
        key={n.id}
        transform={`translate(${p.x},${p.y})`}
        data-dim={dimmed ? "true" : undefined}
        data-touched={isTouched ? "true" : undefined}
        className="cursor-pointer"
        data-node-id={n.id}
        onClick={(e) => {
          e.stopPropagation();
          if (drag.current?.moved) return;
          onNodeClick(n.id, { x: e.clientX, y: e.clientY });
        }}
      >
        <title>{n.title}</title>
        <g opacity={dimmed ? 0.22 : 1}>
        {context && (
          // A read-first page, never a choice: a second outline round the box.
          <rect x={-4} y={-4} width={NODE_W + 8} height={NODE_H + 8} rx={12} fill="none" stroke="var(--foreground)" strokeWidth={1.5} />
        )}
        <rect
          width={NODE_W}
          height={NODE_H}
          rx={8}
          fill={context ? "var(--secondary)" : group ? "var(--muted)" : "var(--card)"}
          stroke={context && !isFocus && !(lit !== null && inChain) && !isPreview ? "var(--foreground)" : stroke}
          strokeWidth={isFocus ? 3.5 : isPreview || isTouched ? 3 : context ? 2 : inChain && lit !== null ? 2 : 1}
          strokeDasharray={isPreview ? "6 4" : undefined}
        />
        {isSelected && !isFocus && (
          <rect
            x={-4}
            y={-4}
            width={NODE_W + 8}
            height={NODE_H + 8}
            rx={11}
            fill="none"
            stroke="var(--foreground)"
            strokeWidth={1.5}
          />
        )}
        </g>
        {/* The kind stripe and the Needs-you dot are not faded with the box: faded
            to 0.22 they measured 1.1-1.7:1, under WCAG 1.4.11's 3:1 for a graphic. */}
        <rect x={0} y={0} width={6} height={NODE_H} rx={3} fill={palette.get(kind) ?? "#BBBBBB"} />
        {kind === "needs you" && (
          <circle cx={NODE_W - 12} cy={NODE_H / 2} r={4.5} fill={palette.get(kind) ?? "#BBBBBB"} stroke="var(--foreground)" strokeWidth={1} />
        )}
        {named && (
          <text
            x={12}
            y={NODE_H / 2}
            dominantBaseline="central"
            fontSize={fontSize}
            fontWeight={group ? 650 : 500}
            fill={dimmed ? "var(--muted-foreground)" : "var(--foreground)"}
          >
            {cut(context ? `${readTag(n)} · ${n.title}` : n.title, chars - (marked ? Math.ceil(3 * (LABEL_PX / fontSize)) + 1 : 0))}
          </text>
        )}
        {kind === "answered" && (
          <text
            x={NODE_W - 12}
            y={NODE_H / 2}
            dominantBaseline="central"
            textAnchor="middle"
            fontSize={13}
            fill={dimmed ? "var(--muted-foreground)" : "var(--foreground)"}
          >
            ✓
          </text>
        )}
        {isPreview && (
          <text x={0} y={-6} fontSize={11} fontWeight={600} fill="var(--preview)">
            changed by {preview?.option}
          </text>
        )}
      </g>
    );
  };

  // `drag` stays set after the pointer lifts: the click that follows a drag
  // reads `moved` and is dropped. The next pointerdown starts it afresh.
  const endPan = (e: React.PointerEvent) => {
    pointers.current.delete(e.pointerId);
    if (pointers.current.size < 2) pinch.current = null;
  };

  return (
    <>
    <div
      ref={hostRef}
      className="absolute inset-x-0 top-0 bottom-14 touch-none overflow-hidden bg-background select-none"
      data-testid="flow-canvas"
      onPointerDown={(e) => {
        if (e.pointerType === "mouse" && e.button !== 0) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (pointers.current.size === 2) {
          const host = hostRef.current;
          const [a, b] = [...pointers.current.values()];
          const r = host?.getBoundingClientRect();
          pinch.current = {
            dist: Math.hypot(a.x - b.x, a.y - b.y),
            k: view.k,
            cx: (a.x + b.x) / 2 - (r?.left ?? 0),
            cy: (a.y + b.y) / 2 - (r?.top ?? 0),
            vx: view.x,
            vy: view.y,
          };
          if (drag.current) drag.current.moved = true;
          return;
        }
        drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false };
      }}
      onPointerMove={(e) => {
        if (!pointers.current.has(e.pointerId)) return;
        // A mouse released outside the canvas sends no pointerup here; a
        // move with no button down means the drag is over, never a pan.
        if (e.pointerType === "mouse" && e.buttons === 0) {
          pointers.current.delete(e.pointerId);
          return;
        }
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pz = pinch.current;
        if (pz !== null && pointers.current.size >= 2) {
          const [a, b] = [...pointers.current.values()];
          const k = Math.min(MAX_K, Math.max(floorFor(pz.k), (pz.k * Math.hypot(a.x - b.x, a.y - b.y)) / Math.max(1, pz.dist)));
          setView({ k, x: pz.cx - ((pz.cx - pz.vx) * k) / pz.k, y: pz.cy - ((pz.cy - pz.vy) * k) / pz.k });
          return;
        }
        const d = drag.current;
        if (d === null) return;
        const dx = e.clientX - d.x;
        const dy = e.clientY - d.y;
        if (!d.moved && Math.hypot(dx, dy) < DRAG_SLOP_PX) return;
        d.moved = true;
        setView((v) => ({ ...v, x: d.vx + dx, y: d.vy + dy }));
      }}
      onPointerUp={endPan}
      onPointerCancel={endPan}
    >
      <svg
        className="absolute inset-0 h-full w-full"
        aria-hidden="true"
        onClick={() => {
          if (drag.current?.moved) return;
          onBackgroundClick();
        }}
      >
        <defs>
          {(["rest", "chain", "preview", "wait", "path", "touch"] as const).map((m) => (
            <marker
              key={m}
              id={`arrow-${m}`}
              viewBox="0 0 10 10"
              refX={9}
              refY={5}
              markerWidth={7}
              markerHeight={7}
              orient="auto-start-reverse"
            >
              <path
                d="M0,0 L10,5 L0,10 z"
                fill={
                  m === "rest"
                    ? "var(--muted-foreground)"
                    : m === "chain"
                      ? "var(--chain)"
                      : m === "preview"
                        ? "var(--preview)"
                        : m === "path"
                          ? "var(--foreground)"
                          : m === "touch"
                            ? "var(--touch)"
                            : "var(--wait)"
                }
              />
            </marker>
          ))}
        </defs>
        <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
          {layout.areas.map((a) => (
            <g key={`area-${a.key}`} data-area={a.key}>
              <rect
                x={a.x - 24}
                y={a.y - 8}
                width={a.w + 48}
                height={a.h + 24}
                rx={18}
                fill="none"
                stroke="var(--foreground)"
                strokeOpacity={0.35}
                strokeWidth={2}
              />
              <text
                x={a.x}
                y={a.y + 20}
                fontSize={Math.min(40, Math.max(18, MIN_SCREEN_PX / view.k))}
                fontWeight={700}
                fill="var(--foreground)"
              >
                {areaLabel ? areaLabel(a.key) : a.key}
              </text>
            </g>
          ))}
          {bands.map((band) => (
            <g key={band.key} data-band={band.name}>
              <rect
                x={band.x - 8}
                y={band.y - 6}
                width={band.w + 16}
                height={band.h + 12}
                rx={12}
                fill="var(--muted)"
                fillOpacity={0.55}
                stroke="var(--muted-foreground)"
                strokeOpacity={0.5}
                strokeDasharray="3 3"
              />
              <text
                x={dir === "lr" ? band.x - 12 : band.x - 8}
                y={dir === "lr" ? band.y : band.y - 10}
                textAnchor={dir === "lr" ? "end" : "start"}
                dominantBaseline={dir === "lr" ? "hanging" : "auto"}
                fontSize={Math.min(NODE_H * 0.9, Math.max(LABEL_PX, MIN_SCREEN_PX / view.k))}
                fontWeight={700}
                fill="var(--foreground)"
              >
                {band.name}
              </text>
            </g>
          ))}
          {edges.map((e, i) => {
            const a = layout.pos.get(e.from);
            const b = layout.pos.get(e.to);
            if (!a || !b) return null;
            const on = litEdge(e.kind, e.from, e.to);
            const dim = chain !== null && !on;
            const path = e.kind === "contains" && onPath(e.from, e.to);
            return (
              <path
                key={`${e.kind}-${e.from}-${e.to}-${i}`}
                data-edge={edgeKey(e.from, e.to)}
                data-lit={on ? "true" : "false"}
                data-reading-path={path ? "true" : undefined}
                d={routedPath(a, b, layout.routes.get(edgeKey(e.from, e.to)) ?? [], dir)}
                fill="none"
                stroke={on ? "var(--chain)" : path ? "var(--foreground)" : "var(--muted-foreground)"}
                strokeOpacity={dim ? 0.12 : on ? 1 : path ? 0.85 : 0.45}
                strokeWidth={on ? 2.2 : path ? 3 : 1.2}
                strokeDasharray={e.kind === "contains" && !path ? "5 4" : undefined}
                markerEnd={dim ? undefined : on ? "url(#arrow-chain)" : path ? "url(#arrow-path)" : "url(#arrow-rest)"}
              />
            );
          })}
          {crossBlock.map((e) => {
            const d = routed.cross.get(edgeKey(e.from, e.to));
            if (d === undefined) return null;
            const on = litEdge(e.kind, e.from, e.to);
            const dim = chain !== null && !on;
            return (
              <path
                key={`cross-${e.kind}-${e.from}-${e.to}`}
                data-edge={edgeKey(e.from, e.to)}
                data-lit={on ? "true" : "false"}
                d={d}
                fill="none"
                stroke={on ? "var(--chain)" : "var(--muted-foreground)"}
                strokeOpacity={dim ? 0.12 : on ? 1 : 0.45}
                strokeWidth={on ? 2.2 : 1.2}
                strokeLinejoin="round"
                strokeDasharray={e.kind === "contains" ? "5 4" : undefined}
                markerEnd={dim ? undefined : on ? "url(#arrow-chain)" : "url(#arrow-rest)"}
              />
            );
          })}
          {waits.map((e) => {
            const d = routed.wait.get(edgeKey(e.from, e.to));
            if (d === undefined) return null;
            const lit = litEdge("blocked_by", e.from, e.to);
            const near = chain === null || e.from === chain.focus || e.to === chain.focus || lit;
            return (
              <path
                key={`wait-${e.from}-${e.to}`}
                data-wait={edgeKey(e.from, e.to)}
                data-lit={lit ? "true" : "false"}
                d={d}
                fill="none"
                strokeLinejoin="round"
                stroke="var(--wait)"
                strokeOpacity={near ? 1 : 0.3}
                strokeWidth={lit ? 3 : 2}
                strokeDasharray="2 5"
                strokeLinecap="round"
                markerEnd="url(#arrow-wait)"
              />
            );
          })}
          {changeEdges.map((e) => {
            const d = routed.change.get(edgeKey(e.from, e.to));
            if (d === undefined) return null;
            const on = litEdge("changes", e.from, e.to);
            return (
              <path
                key={`changes-${e.from}-${e.to}`}
                data-changes={edgeKey(e.from, e.to)}
                data-lit={on ? "true" : "false"}
                d={d}
                fill="none"
                strokeLinejoin="round"
                stroke={on ? "var(--chain)" : "var(--muted-foreground)"}
                strokeOpacity={on ? 1 : chain === null ? 0.4 : 0.1}
                strokeWidth={on ? 2.2 : 1.2}
                strokeDasharray="9 3 2 3"
                markerEnd={on ? "url(#arrow-chain)" : undefined}
              />
            );
          })}
          {touches.map((e) => {
            if (!routed.touch.has(edgeKey(e.from, e.to))) return null;
            const near = touchFocus !== null && (e.from === touchFocus || e.to === touchFocus);
            const quiet = touchFocus !== null && !near;
            return (
              <path
                key={`touch-${e.from}-${e.to}`}
                data-touch={edgeKey(e.from, e.to)}
                data-lit={near ? "true" : "false"}
                d={routed.touch.get(edgeKey(e.from, e.to))}
                fill="none"
                stroke="var(--touch)"
                strokeOpacity={near ? 1 : quiet ? 0.08 : 0.45}
                strokeWidth={near ? 3 : 1.4}
                strokeLinejoin="round"
                markerEnd={quiet ? undefined : "url(#arrow-touch)"}
              />
            );
          })}
          {/* Over the lines, so a line passing under a header never hides its words. */}
          {layout.chains.map((c) => (
            <ChainHeader
              key={`head-${c.key}`}
              c={c}
              k={view.k}
              dim={lit !== null && !c.heads.some((h) => lit.has(h))}
              shown={shown}
              titleOf={titleOf}
              unblocksOf={unblocksOf}
            />
          ))}
          {previewEdges.map((e) => {
            const d = routed.preview.get(edgeKey(e.from, e.to));
            if (d === undefined) return null;
            return (
              <path
                key={`preview-${e.to}`}
                data-preview={edgeKey(e.from, e.to)}
                d={d}
                fill="none"
                strokeLinejoin="round"
                stroke="var(--preview)"
                strokeWidth={2.4}
                strokeDasharray="7 5"
                markerEnd="url(#arrow-preview)"
              />
            );
          })}
          {data.nodes.map((n) => nodeBox(n))}
        </g>
      </svg>
    </div>
    {/* The zoom bar has a strip of its own under the drawing, so it can never cover a node. */}
    <div
      className="absolute inset-x-0 bottom-0 z-10 flex h-14 items-center justify-end border-t bg-background px-3"
      data-testid="zoom-bar"
    >
      <div className="flex gap-1">
        {/* At a limit a zoom button is dimmed (aria-disabled), never `disabled`, so a
            keyboard user pressing it again keeps focus on it. */}
        <button
          type="button"
          className="h-10 min-w-10 rounded-xl px-2 text-base hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          onClick={() => {
            if (!atMax) zoomBy(1.25);
          }}
          aria-disabled={atMax || undefined}
          aria-label="Zoom in"
        >
          +
        </button>
        <button
          type="button"
          className="h-10 min-w-10 rounded-xl px-2 text-base hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          onClick={() => {
            if (!atFloor) zoomBy(0.8);
          }}
          aria-disabled={atFloor || undefined}
          aria-label="Zoom out"
        >
          −
        </button>
        <button
          type="button"
          className="h-10 rounded-xl px-3 text-sm hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          data-testid="fit-chain"
          // Names stay readable: a chain too long for the screen starts at its head, the rest a pan away.
          onClick={() => {
            const v = fitTo(fitTarget.ids, READ_K, coveredBy());
            // `Fit start` sets the start picture; `Fit chain` frames a click,
            // which a resize keeps by framing the node again, not by this.
            if (fitTarget.label === "start") {
              startRef.current = { view: v, again: (insets) => fitTo(fitTargetRef.current.ids, READ_K, insets) };
            }
          }}
        >
          Fit {fitTarget.label}
        </button>
        <button
          type="button"
          className="h-10 rounded-xl px-3 text-sm hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          data-testid="fit-whole"
          // Everything shows, however small: no floor.
          onClick={() => fitTo(null, 0, coveredBy())}
        >
          Whole file
        </button>
      </div>
    </div>
    </>
  );
}
