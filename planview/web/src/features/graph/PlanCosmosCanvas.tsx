/**
 * The knowledge-graph layout: Hylla's cosmos.gl force layout, adapted from
 * app/src/features/graph/GraphCanvas.tsx. Kept from it: one renderer per
 * graph, destroyed on every cleanup (StrictMode-safe); the force layout run
 * at mount with a settle budget and a fit; the theme-following canvas
 * background; the name overlay picked by `pickLabelSites`; the native
 * double-click zoom blocked. Left out: the store, fold, search, concept pane,
 * HUD and the DEV test seam.
 */

import { Graph } from "@cosmos.gl/graph";
import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type Ref,
} from "react";
import type { PlanCosmosInput } from "@/plan/planCosmos";
import { PREVIEW_HEX } from "@/plan/planCosmos";
import { type Box, type Disc, type RouteEnd, routeLines } from "@/plan/touchRoute";
import {
  type LabelSite,
  pickLabelSites,
  SPACE_SIZE,
  visiblePointIndex,
} from "./toCosmos";
import type { HyllaGraph } from "./toGraphology";

/** The force layout stops by this time at the latest, so a phone shows a still picture in under 3 s. */
const SETTLE_BUDGET_MS = 2000;
/** How fast the layout cools: quick enough to come to rest well inside the budget. */
const SIMULATION_DECAY = 1000;
/** Lines between files are routed once the picture has been still this long. */
const ROUTE_AFTER_MS = 120;
/** A name kept short (its id) when its full name would overlap another, so every chain member is named. */
const SHORT_GAP_PX = 8;
const SHORT_GAP_Y = 17;
const NO_LINES = { paths: [], failed: 0, edges: [] } as const;
const FIT_PADDING = 0.12;
/** A framed chain fills the view: room only for the names drawn above points. */
const CHAIN_FIT_PADDING = 0.06;
/** The smallest span a framing zooms to, as a share of the whole graph, so one or two points are not blown up. */
const MIN_FIT_SHARE = 0.05;
const LAYOUT_SEED = "hylla-graph";
const COLLISION_STRENGTH = 0.7;
/** Room between two dots, in space units: a line can pass between them, and a framed chain reads. */
const COLLISION_PADDING = 12;
const LABEL_OFFSET_PX = 6;
const LABEL_VIEWPORT_MARGIN_PX = 40;
/** Chain members outrank hubs for a name. */
const CHAIN_LABEL_BOOST = 1000;
/** The overlay's name type (`text-xs`) and its side padding, for keeping a name inside the canvas. */
const LABEL_FONT = "12px 'Inter Variable', sans-serif";
const LABEL_PAD_X = 4;
const LABEL_MAX_W = 256;
const LABEL_H = 16;
/** Pull of a section on its decisions while "group by section" is on. */
const CLUSTER_STRENGTH = 0.5;

let measureCtx: CanvasRenderingContext2D | null | undefined;
function labelWidth(text: string): number {
  if (measureCtx === undefined) measureCtx = document.createElement("canvas").getContext("2d");
  if (measureCtx === null) return Math.min(LABEL_MAX_W, text.length * 7 + 2 * LABEL_PAD_X);
  measureCtx.font = LABEL_FONT;
  return Math.min(LABEL_MAX_W, measureCtx.measureText(text).width + 2 * LABEL_PAD_X + 2);
}

/** The page's theme background. Not the canvas host's: cosmos.gl paints its own colour onto that element. */
function themeBackground(): string {
  return window.getComputedStyle(document.body).backgroundColor;
}

/** Canvas pixels covered by something drawn over it (a box, a sheet, a legend). */
export interface Insets {
  readonly top?: number;
  readonly right?: number;
  readonly bottom?: number;
  readonly left?: number;
}

export interface CanvasHandle {
  /** The node's centre in canvas-relative px, or null when not drawn. */
  screenPos(id: string): { x: number; y: number; r: number } | null;
  /** The node's drawn box in canvas-relative px, or null when not drawn. */
  screenRect(id: string): { x: number; y: number; w: number; h: number } | null;
  /** Brings the node into the uncovered part of the view without changing the zoom. */
  reveal(id: string, insets?: Insets): void;
  /** Frames these nodes in the uncovered part of the view, or everything when null. */
  fit(ids: readonly string[] | null, insets?: Insets): void;
  /** After a click: keeps the first node, and its neighbours where they fit, in the uncovered part. */
  fitNear(ids: readonly string[], insets?: Insets): void;
  /**
   * After a resize with nothing clicked: the start picture again if the view
   * still shows it, else the same middle (moved by `shift`, half the size change).
   */
  keepPlace?(shift: { dx: number; dy: number }, insets?: Insets): void;
}

interface PlacedLabel {
  readonly index: number;
  readonly text: string;
  readonly x: number;
  readonly y: number;
  readonly pinned: boolean;
}

/** The canvas's own resolved background as cosmos.gl RGBA (copied from GraphCanvas). */
export function resolveCanvasBackground(
  cssColor: string,
): [number, number, number, number] | null {
  const context = document.createElement("canvas").getContext("2d", {
    willReadFrequently: true,
  });
  if (context === null || cssColor.trim() === "") return null;
  context.fillStyle = "#000000";
  context.fillStyle = cssColor;
  context.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data;
  return [r / 255, g / 255, b / 255, a / 255];
}

function loadProjection(cosmos: Graph, input: PlanCosmosInput, clusters: PlanClusters | null): void {
  cosmos.setPointPositions(input.pointPositions, true);
  if (clusters !== null) {
    cosmos.setPointClusters([...clusters.ids]);
    if (clusters.positions !== null) cosmos.setClusterPositions([...clusters.positions]);
  }
  updateProjection(cosmos, input);
}

/** A cluster per point, and where each cluster pulls to (x, y per cluster); null positions = each cluster's own centre. */
export interface PlanClusters {
  readonly ids: readonly (number | undefined)[];
  readonly positions: readonly number[] | null;
  /** How hard a point pulls to its cluster; the section pull when left out. */
  readonly strength?: number;
}

function updateProjection(cosmos: Graph, input: PlanCosmosInput): void {
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  cosmos.setLinks(input.links);
  cosmos.setLinkColors(input.linkColors);
  cosmos.setLinkStyles(input.linkStyles);
  cosmos.setLinkStrength(input.linkStrength);
  cosmos.setConfigPartial({ outlinedPointIndices: input.outlined });
  cosmos.render(undefined, 0);
}

export interface PlanCosmosCanvasProps {
  graph: HyllaGraph;
  input: PlanCosmosInput;
  /** Ids whose names are always drawn (focus, hover). */
  named: ReadonlySet<string>;
  /** Ids that win a name before hubs do (the lit chain). */
  favoured: ReadonlySet<string>;
  /** Only these ids may get a name (label density "focus and chain only"); null = any. */
  labelAllow: ReadonlySet<string> | null;
  /** Names drawn at most, before overlaps are left out. */
  labelBudget: number;
  /** A cluster per point (a chain, or a section while "group by section" is on); read when the layout starts. */
  clusters: PlanClusters | null;
  /** Links between two md files (only with both shown). Drawn only for the clicked node, routed round dots and names. */
  touches: readonly { from: string; to: string }[];
  /** The clicked node: its links to the other file are drawn; every node with one wears a teal ring. */
  touchFocus: string | null;
  /** What `Fit` frames: the chain in focus; null when nothing is clicked (then only the whole graph is offered). */
  fitIds: readonly string[] | null;
  /** What covers the canvas now (the box, a sheet, a legend), so the bar's fits frame the part left free. */
  coveredBy: () => Insets;
  /** `at` is where the pointer was, in page px, for the loading mark. */
  onNodeClick: (id: string, at: { x: number; y: number }) => void;
  onBackgroundClick: () => void;
  /** Called when the picture moves, so boxes beside nodes can follow. */
  onCamera: () => void;
  onReady: () => void;
  onError: (message: string) => void;
  ref?: Ref<CanvasHandle>;
}

export function PlanCosmosCanvas({
  graph,
  input,
  named,
  favoured,
  labelAllow,
  labelBudget,
  clusters,
  touches,
  touchFocus,
  fitIds,
  coveredBy,
  onNodeClick,
  onBackgroundClick,
  onCamera,
  onReady,
  onError,
  ref,
}: PlanCosmosCanvasProps): React.ReactElement {
  const hostRef = useRef<HTMLDivElement>(null);
  const cosmosRef = useRef<Graph | null>(null);
  const inputRef = useRef(input);
  inputRef.current = input;
  const namedRef = useRef(named);
  namedRef.current = named;
  const favouredRef = useRef(favoured);
  favouredRef.current = favoured;
  const labelAllowRef = useRef(labelAllow);
  labelAllowRef.current = labelAllow;
  const labelBudgetRef = useRef(labelBudget);
  labelBudgetRef.current = labelBudget;
  const clustersRef = useRef(clusters);
  clustersRef.current = clusters;
  const callbacks = useRef({ onNodeClick, onBackgroundClick, onCamera, onReady, onError });
  callbacks.current = { onNodeClick, onBackgroundClick, onCamera, onReady, onError };
  const readyRef = useRef(false);
  const settleTimerRef = useRef<number | null>(null);
  const labelLoopRef = useRef<number | null>(null);
  const [labels, setLabels] = useState<readonly PlacedLabel[]>([]);
  const [readyGeneration, setReadyGeneration] = useState(0);
  const touchesRef = useRef(touches);
  touchesRef.current = touches;
  const touchFocusRef = useRef(touchFocus);
  touchFocusRef.current = touchFocus;
  /** Names as last placed, as screen boxes: lines are routed round them. */
  const placedRef = useRef<readonly { index: number; pinned: boolean; box: Box }[]>([]);
  const routeTimerRef = useRef<number | null>(null);
  const selfRef = useRef<CanvasHandle | null>(null);
  /** Teal rings on every node with a link to the other file; the clicked node's far ends ringed thicker. */
  const [rings, setRings] = useState<readonly { index: number; x: number; y: number; r: number; far: boolean }[]>([]);
  const [routed, setRouted] = useState<{
    paths: readonly { key: string; d: string }[];
    failed: number;
    /** Where a line leaves the screen towards an end off it, and that end's id. */
    edges: readonly { x: number; y: number; text: string }[];
  }>(NO_LINES);
  /** Names hidden while the lines over them show (point indices). */
  const [giveWay, setGiveWay] = useState<ReadonlySet<number>>(new Set());

  const paintLabels = useCallback(() => {
    const cosmos = cosmosRef.current;
    const current = inputRef.current;
    const host = hostRef.current;
    if (!cosmos?.isReady || !readyRef.current || host === null) {
      setLabels([]);
      return;
    }
    const bounds = host.getBoundingClientRect();
    const positions = cosmos.getPointPositions();
    const sites: LabelSite[] = [];
    const pointAt = new Map<number, { x: number; y: number }>();
    // Where a name sits: over its point, moved inward at the sides so it is
    // never cut off (a phone is narrow), and under its point near the top.
    const anchorOf = (index: number, x: number, y: number, text: string) => {
      const r = cosmos.spaceToScreenRadius((cosmos.getPointRadiusByIndex(index) ?? 0) / 2);
      const radius = Number.isFinite(r) ? r : 0;
      const half = labelWidth(text) / 2;
      const ax = Math.max(half + 2, Math.min(x, bounds.width - half - 2));
      const above = y - radius - LABEL_OFFSET_PX;
      // The drawn name is a few px taller than LABEL_H (its padding): keep that room at the top too.
      const ay = above - LABEL_H - 4 >= 0 ? above : y + radius + LABEL_OFFSET_PX + LABEL_H + 2;
      return { x: ax, y: Math.min(ay, bounds.height - 2) };
    };
    for (let index = 0; index < current.total; index += 1) {
      if (!(current.pointSizes[index] > 0)) continue;
      const sx = positions[index * 2];
      const sy = positions[index * 2 + 1];
      if (!Number.isFinite(sx) || !Number.isFinite(sy)) continue;
      const [x, y] = cosmos.spaceToScreenPosition([sx, sy]);
      if (
        x < -LABEL_VIEWPORT_MARGIN_PX ||
        y < -LABEL_VIEWPORT_MARGIN_PX ||
        x > bounds.width + LABEL_VIEWPORT_MARGIN_PX ||
        y > bounds.height + LABEL_VIEWPORT_MARGIN_PX
      )
        continue;
      const id = current.indexToId[index];
      const allow = labelAllowRef.current;
      if (allow !== null && !allow.has(id) && !namedRef.current.has(id)) continue;
      const text = current.pointLabels[index] ?? "";
      sites.push({
        index,
        degree:
          current.pointDegrees[index] +
          (favouredRef.current.has(id) ? CHAIN_LABEL_BOOST : 0),
        text,
        ...anchorOf(index, x, y, text),
        pinned: namedRef.current.has(id),
      });
      pointAt.set(index, { x, y });
    }
    // Sites are placed where their names will be drawn, so the overlap rule
    // sees each name where it really sits, never where its point is.
    const picked = pickLabelSites(sites, labelBudgetRef.current);
    // A chain member whose full name would overlap another is still named, by
    // its id alone ("B12"), wherever that fits: a framed chain reads whole.
    const taken = new Set(picked.map((s) => s.index));
    const placedShort: LabelSite[] = [];
    const halfOf = (s: LabelSite) => labelWidth(s.text) / 2;
    for (const s of sites) {
      if (taken.has(s.index) || !favouredRef.current.has(current.indexToId[s.index])) continue;
      const short = s.text.split(" · ")[0];
      if (short === s.text) continue;
      const at = pointAt.get(s.index) ?? s;
      const cand = { ...s, text: short, ...anchorOf(s.index, at.x, at.y, short) };
      const clash = [...picked, ...placedShort].some(
        (o) => Math.abs(o.x - cand.x) < halfOf(o) + halfOf(cand) + SHORT_GAP_PX && Math.abs(o.y - cand.y) < SHORT_GAP_Y,
      );
      if (!clash) placedShort.push(cand);
    }
    const placed = [...picked, ...placedShort].map((site) => ({
      index: site.index,
      text: site.text,
      x: site.x,
      y: site.y,
      pinned: site.pinned,
    }));
    placedRef.current = placed.map((l) => {
      const half = labelWidth(l.text) / 2;
      return { index: l.index, pinned: l.pinned, box: { x0: l.x - half, y0: l.y - LABEL_H, x1: l.x + half, y1: l.y } };
    });
    setLabels(placed);
    // The rings follow the points on every frame; the lines are routed once the picture is still.
    const links = touchesRef.current;
    const focus = touchFocusRef.current;
    const ringed = new Set(links.flatMap((e) => [e.from, e.to]));
    const far = new Set(
      focus === null ? [] : links.flatMap((e) => (e.from === focus ? [e.to] : e.to === focus ? [e.from] : [])),
    );
    const out: { index: number; x: number; y: number; r: number; far: boolean }[] = [];
    for (const id of ringed) {
      const index = visiblePointIndex(current, id);
      if (index === undefined) continue;
      const sx = positions[index * 2];
      const sy = positions[index * 2 + 1];
      if (!Number.isFinite(sx) || !Number.isFinite(sy)) continue;
      const [x, y] = cosmos.spaceToScreenPosition([sx, sy]);
      if (x < -20 || y < -20 || x > bounds.width + 20 || y > bounds.height + 20) continue;
      const r = cosmos.spaceToScreenRadius((cosmos.getPointRadiusByIndex(index) ?? 0) / 2);
      out.push({ index, x, y, r: (Number.isFinite(r) ? r : 4) + 3, far: far.has(id) });
    }
    setRings(out);
  }, []);

  /** Routes the clicked node's links to the other file round every dot and name on screen. */
  const routeTouches = useCallback(() => {
    const cosmos = cosmosRef.current;
    const current = inputRef.current;
    const host = hostRef.current;
    const focus = touchFocusRef.current;
    if (!cosmos?.isReady || !readyRef.current || host === null || focus === null) {
      setRouted(NO_LINES);
      return;
    }
    const mine = touchesRef.current.filter((e) => e.from === focus || e.to === focus);
    if (mine.length === 0) {
      setRouted(NO_LINES);
      return;
    }
    const bounds = host.getBoundingClientRect();
    const positions = cosmos.getPointPositions();
    const discOf = new Map<string, Disc>();
    /** Each on-screen dot's place in `dots`, so a line's own two dots stay open to it. */
    const dotOf = new Map<string, number>();
    const dots: Disc[] = [];
    for (let index = 0; index < current.total; index += 1) {
      if (!(current.pointSizes[index] > 0)) continue;
      const sx = positions[index * 2];
      const sy = positions[index * 2 + 1];
      if (!Number.isFinite(sx) || !Number.isFinite(sy)) continue;
      const [x, y] = cosmos.spaceToScreenPosition([sx, sy]);
      const r = cosmos.spaceToScreenRadius((cosmos.getPointRadiusByIndex(index) ?? 0) / 2);
      const d = { x, y, r: Number.isFinite(r) ? r : 4 };
      discOf.set(current.indexToId[index], d);
      if (x > -40 && y > -40 && x < bounds.width + 40 && y < bounds.height + 40) {
        dotOf.set(current.indexToId[index], dots.length);
        dots.push(d);
      }
    }
    // An end off screen: the line runs to the screen's edge, towards it, and names it there.
    const inset = 10;
    const onScreen = (d: Disc) => d.x >= inset && d.y >= inset && d.x <= bounds.width - inset && d.y <= bounds.height - inset;
    const toEdge = (from: Disc, far: Disc): Disc => {
      let t = 1;
      const dx = far.x - from.x;
      const dy = far.y - from.y;
      if (far.x < inset) t = Math.min(t, (inset - from.x) / dx);
      if (far.x > bounds.width - inset) t = Math.min(t, (bounds.width - inset - from.x) / dx);
      if (far.y < inset) t = Math.min(t, (inset - from.y) / dy);
      if (far.y > bounds.height - inset) t = Math.min(t, (bounds.height - inset - from.y) / dy);
      return { x: from.x + dx * t, y: from.y + dy * t, r: 0 };
    };
    const shortName = (id: string) => {
      const index = visiblePointIndex(current, id);
      return ((index === undefined ? id : current.pointLabels[index]) ?? id).split(" · ")[0];
    };
    const edges: { x: number; y: number; text: string }[] = [];
    const ends: RouteEnd[] = [];
    for (const e of mine) {
      const a = discOf.get(e.from);
      const b = discOf.get(e.to);
      if (!a || !b || (!onScreen(a) && !onScreen(b))) continue;
      let from: number | Disc = dotOf.get(e.from) ?? a;
      let to: number | Disc = dotOf.get(e.to) ?? b;
      if (!onScreen(b)) {
        to = toEdge(a, b);
        edges.push({ x: to.x, y: to.y, text: shortName(e.to) });
      } else if (!onScreen(a)) {
        from = toEdge(b, a);
        edges.push({ x: from.x, y: from.y, text: shortName(e.from) });
      }
      ends.push({ key: `${e.from}>${e.to}`, from, to });
    }
    // The clicked node's name and its far ends' names are kept; any other name a line must cross gives way.
    const placed = placedRef.current;
    const hard = placed.filter((l) => l.pinned).map((l) => l.box);
    const softs = placed.filter((l) => !l.pinned);
    const result = routeLines(bounds.width, bounds.height, dots, hard, softs.map((l) => l.box), ends);
    // One name per screen side a bundle leaves by, never a pile of them: "← F2", or "← 37 links".
    const sideOf = (p: { x: number; y: number }) =>
      p.x <= inset + 1 ? "left" : p.x >= bounds.width - inset - 1 ? "right" : p.y <= inset + 1 ? "top" : "bottom";
    const bySide = new Map<string, { x: number; y: number; text: string }[]>();
    for (const e of edges) bySide.set(sideOf(e), [...(bySide.get(sideOf(e)) ?? []), e]);
    const grouped = [...bySide.values()].map((list) => ({
      x: list.reduce((s, e) => s + e.x, 0) / list.length,
      y: list.reduce((s, e) => s + e.y, 0) / list.length,
      text: list.length <= 3 ? list.map((e) => e.text).join(", ") : `${list.length} links`,
    }));
    setRouted({
      paths: [...result.paths].map(([key, pts]) => ({ key, d: `M${pts.map((p) => `${p.x},${p.y}`).join(" L")}` })),
      failed: result.failed.length,
      edges: grouped,
    });
    setGiveWay(new Set([...result.covered].map((k) => softs[k].index)));
  }, []);

  /** Lines drawn for one picture are wrong for the next: they go while it moves and come back once it is still. */
  const scheduleRoute = useCallback(() => {
    if (routeTimerRef.current !== null) window.clearTimeout(routeTimerRef.current);
    setRouted((r) => (r.paths.length === 0 && r.failed === 0 && r.edges.length === 0 ? r : NO_LINES));
    setGiveWay((g) => (g.size === 0 ? g : new Set()));
    routeTimerRef.current = window.setTimeout(() => {
      routeTimerRef.current = null;
      routeTouches();
    }, ROUTE_AFTER_MS);
  }, [routeTouches]);

  const settle = useCallback(() => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    if (labelLoopRef.current !== null) {
      window.cancelAnimationFrame(labelLoopRef.current);
      labelLoopRef.current = null;
    }
    const cosmos = cosmosRef.current;
    try {
      if (cosmos?.isReady) {
        cosmos.stop();
        cosmos.setConfigPartial({ enableSimulation: false });
        cosmos.fitView(0, FIT_PADDING);
      }
    } catch (error) {
      callbacks.current.onError(`Failed to settle graph layout: ${String(error)}`);
    } finally {
      paintLabels();
      scheduleRoute();
      callbacks.current.onCamera();
      callbacks.current.onReady();
    }
  }, [paintLabels, scheduleRoute]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    let active = true;
    readyRef.current = false;
    let cosmos: Graph;
    const background = resolveCanvasBackground(themeBackground());
    try {
      cosmos = new Graph(host, {
        ...(background === null ? {} : { backgroundColor: background }),
        simulationCluster: clustersRef.current === null ? 0 : (clustersRef.current.strength ?? CLUSTER_STRENGTH),
        enableSimulation: true,
        enableSimulationDuringZoom: false,
        spaceSize: SPACE_SIZE,
        randomSeed: LAYOUT_SEED,
        simulationDecay: SIMULATION_DECAY,
        simulationCollision: COLLISION_STRENGTH,
        simulationCollisionPadding: COLLISION_PADDING,
        rescalePositions: false,
        transitionDuration: 0,
        fitViewOnInit: true,
        fitViewDelay: 0,
        fitViewDuration: 0,
        enableZoom: true,
        enableDrag: false,
        // Nothing happens on hover (DL-469 item 3): no ring, only the cursor
        // says a point can be clicked.
        renderHoveredPointRing: false,
        hoveredPointCursor: "pointer",
        // About a hundred points, not thousands: bigger ones are easier to
        // see and to hit.
        pointSizeScale: 2.2,
        linkDefaultArrows: true,
        linkArrowsSizeScale: 1.2,
        linkDefaultWidth: 1.4,
        outlinedPointRingColor: PREVIEW_HEX,
        onSimulationEnd: () => settle(),
        onPointClick: (index, _position, event) => {
          const id = inputRef.current.indexToId[index];
          if (id === undefined) return;
          callbacks.current.onNodeClick(id, { x: event.clientX, y: event.clientY });
        },
        onBackgroundClick: () => callbacks.current.onBackgroundClick(),
        onZoom: () => {
          if (labelLoopRef.current === null) {
            paintLabels();
            scheduleRoute();
          }
          callbacks.current.onCamera();
        },
      });
    } catch (error) {
      callbacks.current.onError(`Failed to start the graph renderer: ${String(error)}`);
      return;
    }
    const blockDoubleClickZoom = (event: MouseEvent): void => {
      event.preventDefault();
      event.stopPropagation();
    };
    host.addEventListener("dblclick", blockDoubleClickZoom, { capture: true });
    cosmosRef.current = cosmos;
    void (async () => {
      try {
        await cosmos.ready;
        if (!active) return;
        loadProjection(cosmos, inputRef.current, clustersRef.current);
        readyRef.current = true;
        setReadyGeneration((g) => g + 1);
        cosmos.setConfigPartial({ enableSimulation: true });
        cosmos.unpause();
        cosmos.start();
        const follow = (): void => {
          paintLabels();
          callbacks.current.onCamera();
          labelLoopRef.current = window.requestAnimationFrame(follow);
        };
        follow();
        settleTimerRef.current = window.setTimeout(() => {
          settleTimerRef.current = null;
          settle();
        }, SETTLE_BUDGET_MS);
      } catch (error) {
        if (active) callbacks.current.onError(`Failed to start the graph renderer: ${String(error)}`);
      }
    })();
    return () => {
      active = false;
      readyRef.current = false;
      host.removeEventListener("dblclick", blockDoubleClickZoom, { capture: true });
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
        settleTimerRef.current = null;
      }
      if (labelLoopRef.current !== null) {
        window.cancelAnimationFrame(labelLoopRef.current);
        labelLoopRef.current = null;
      }
      setLabels([]);
      try {
        if (cosmos.isReady) {
          cosmos.setConfigPartial({ enableSimulation: false });
          cosmos.stop();
        }
      } finally {
        if (cosmosRef.current === cosmos) cosmosRef.current = null;
        cosmos.destroy();
      }
    };
  }, [graph, paintLabels, settle, scheduleRoute]);

  // Colour, size and filter changes keep the live positions.
  useEffect(() => {
    const cosmos = cosmosRef.current;
    if (!cosmos?.isReady || !readyRef.current || readyGeneration === 0) return;
    updateProjection(cosmos, input);
    paintLabels();
  }, [input, readyGeneration, paintLabels]);

  useEffect(() => {
    paintLabels();
    if (labelLoopRef.current === null) scheduleRoute();
  }, [named, favoured, labelAllow, labelBudget, touches, touchFocus, paintLabels, scheduleRoute]);

  useEffect(
    () => () => {
      if (routeTimerRef.current !== null) window.clearTimeout(routeTimerRef.current);
    },
    [],
  );

  // The canvas colour follows the theme (adapted from GraphCanvas). It reads
  // the page's background, not the host's: cosmos.gl writes its own colour
  // into the host's inline style, so the host would keep answering the old one.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null || readyGeneration === 0) return;
    const sync = (): void => {
      const cosmos = cosmosRef.current;
      if (!cosmos?.isReady) return;
      const bg = resolveCanvasBackground(themeBackground());
      if (bg === null) return;
      cosmos.setConfigPartial({ backgroundColor: bg });
      cosmos.render(undefined, 0);
    };
    const observer = new MutationObserver(sync);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style"],
    });
    sync();
    return () => observer.disconnect();
  }, [readyGeneration]);

  const screenPos = useCallback((id: string) => {
    const cosmos = cosmosRef.current;
    const current = inputRef.current;
    const index = visiblePointIndex(current, id);
    if (!cosmos?.isReady || !readyRef.current || index === undefined) return null;
    const positions = cosmos.getPointPositions();
    const sx = positions[index * 2];
    const sy = positions[index * 2 + 1];
    if (!Number.isFinite(sx) || !Number.isFinite(sy)) return null;
    const [x, y] = cosmos.spaceToScreenPosition([sx, sy]);
    const r = cosmos.spaceToScreenRadius((cosmos.getPointRadiusByIndex(index) ?? 0) / 2);
    return { x, y, r: Number.isFinite(r) ? r : 4 };
  }, []);

  useImperativeHandle(ref, () => {
    const handle: CanvasHandle = {
      screenPos,
      screenRect(id) {
        const p = screenPos(id);
        return p ? { x: p.x - p.r, y: p.y - p.r, w: 2 * p.r, h: 2 * p.r } : null;
      },
      fitNear(ids, insets = {}) {
        // A force layout puts neighbours all around a point; keeping the
        // point itself clear of the box is what can be promised here.
        if (ids.length > 0) this.reveal(ids[0], insets);
      },
      reveal(id, insets = {}) {
        const cosmos = cosmosRef.current;
        const index = visiblePointIndex(inputRef.current, id);
        const host = hostRef.current;
        if (!cosmos?.isReady || index === undefined || host === null) return;
        const positions = cosmos.getPointPositions();
        const [x, y] = cosmos.spaceToScreenPosition([
          positions[index * 2],
          positions[index * 2 + 1],
        ]);
        const b = host.getBoundingClientRect();
        const t = insets.top ?? 0;
        const r = insets.right ?? 0;
        const bt = insets.bottom ?? 0;
        const l = insets.left ?? 0;
        if (x > l + 40 && y > t + 40 && x < b.width - r - 40 && y < b.height - bt - 40) return;
        // Centre it in the uncovered part: shift the view by the offset of
        // that part's centre from the canvas centre.
        const zoom = cosmos.getZoomLevel();
        const dx = (l - r) / 2;
        const dy = (t - bt) / 2;
        const [cx, cy] = cosmos.screenToSpacePosition([b.width / 2 + dx, b.height / 2 + dy]);
        const [px, py] = cosmos.screenToSpacePosition([x, y]);
        const [ox, oy] = cosmos.screenToSpacePosition([b.width / 2, b.height / 2]);
        cosmos.setZoomTransformByPointPositions(
          new Float32Array([ox + (px - cx), oy + (py - cy)]),
          0,
          zoom,
          0,
          false,
        );
        paintLabels();
        scheduleRoute();
      },
      fit(ids, insets = {}) {
        const cosmos = cosmosRef.current;
        const host = hostRef.current;
        if (!cosmos?.isReady || !readyRef.current || host === null) return;
        const covered = (insets.top ?? 0) + (insets.right ?? 0) + (insets.bottom ?? 0) + (insets.left ?? 0) > 0;
        if (ids === null && !covered) {
          cosmos.fitView(0, FIT_PADDING);
          paintLabels();
          scheduleRoute();
          return;
        }
        // Everything, in the part the box or a sheet leaves free.
        const all = ids ?? inputRef.current.indexToId.filter((_, i) => inputRef.current.pointSizes[i] > 0);
        const positions = cosmos.getPointPositions();
        let x0 = Infinity;
        let x1 = -Infinity;
        let y0 = Infinity;
        let y1 = -Infinity;
        for (const id of all) {
          const index = visiblePointIndex(inputRef.current, id);
          if (index === undefined) continue;
          const x = positions[index * 2];
          const y = positions[index * 2 + 1];
          if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
          x0 = Math.min(x0, x);
          x1 = Math.max(x1, x);
          y0 = Math.min(y0, y);
          y1 = Math.max(y1, y);
        }
        if (!Number.isFinite(x0)) return;
        // The smallest span is a share of the whole graph's extent, since
        // the force layout's scale in space units is its own.
        let gx0 = Infinity;
        let gx1 = -Infinity;
        let gy0 = Infinity;
        let gy1 = -Infinity;
        for (let i = 0; i + 1 < positions.length; i += 2) {
          if (!Number.isFinite(positions[i]) || !Number.isFinite(positions[i + 1])) continue;
          gx0 = Math.min(gx0, positions[i]);
          gx1 = Math.max(gx1, positions[i]);
          gy0 = Math.min(gy0, positions[i + 1]);
          gy1 = Math.max(gy1, positions[i + 1]);
        }
        const minSpan = MIN_FIT_SHARE * Math.max(gx1 - gx0, gy1 - gy0, 1);
        const grow = (lo: number, hi: number): [number, number] => {
          const span = hi - lo;
          return span >= minSpan ? [lo, hi] : [lo - (minSpan - span) / 2, hi + (minSpan - span) / 2];
        };
        [x0, x1] = grow(x0, x1);
        [y0, y1] = grow(y0, y1);
        // The covered strips are added to the box as empty space, so the
        // fit puts the nodes in what is left. Screen y may run either way
        // in space, so the direction is read from the renderer.
        const b = host.getBoundingClientRect();
        const t = insets.top ?? 0;
        const r = insets.right ?? 0;
        const bt = insets.bottom ?? 0;
        const l = insets.left ?? 0;
        const freeW = Math.max(1, b.width - l - r);
        const freeH = Math.max(1, b.height - t - bt);
        const w = x1 - x0;
        const h = y1 - y0;
        const down = cosmos.spaceToScreenPosition([0, 1])[1] > cosmos.spaceToScreenPosition([0, 0])[1];
        const ex0 = x0 - (w * l) / freeW;
        const ex1 = x1 + (w * r) / freeW;
        const top = (h * t) / freeH;
        const bottom = (h * bt) / freeH;
        const ey0 = down ? y0 - top : y0 - bottom;
        const ey1 = down ? y1 + bottom : y1 + top;
        cosmos.fitViewByPointPositions([ex0, ey0, ex1, ey1], 0, ids === null ? FIT_PADDING : CHAIN_FIT_PADDING, false);
        paintLabels();
        scheduleRoute();
      },
    };
    selfRef.current = handle;
    return handle;
  }, [screenPos, paintLabels, scheduleRoute]);

  const zoomBy = (factor: number) => {
    const cosmos = cosmosRef.current;
    if (!cosmos?.isReady) return;
    cosmos.setZoomLevel(cosmos.getZoomLevel() * factor, 0);
    paintLabels();
    scheduleRoute();
  };

  const focusRing = routed.paths.length > 0;
  return (
    <>
      <div
        ref={hostRef}
        className="absolute inset-x-0 top-0 bottom-14 bg-background"
        data-testid="cosmos-graph"
      />
      <svg className="pointer-events-none absolute inset-x-0 top-0 bottom-14 z-[4] h-[calc(100%-3.5rem)] w-full" aria-hidden="true" data-testid="touch-overlay">
        {focusRing && (
          <defs>
            <marker id="kg-arrow-touch" viewBox="0 0 10 10" refX={9} refY={5} markerWidth={7} markerHeight={7} orient="auto-start-reverse">
              <path d="M0,0 L10,5 L0,10 z" fill="var(--touch)" />
            </marker>
          </defs>
        )}
        {routed.paths.map((p) => (
          <path
            key={p.key}
            data-touch={p.key}
            d={p.d}
            fill="none"
            stroke="var(--touch)"
            strokeWidth={2.4}
            strokeLinejoin="round"
            strokeLinecap="round"
            markerEnd="url(#kg-arrow-touch)"
          />
        ))}
        {routed.edges.map((e, i) => {
          // The name sits inside the screen, on the side the line leaves by.
          const right = e.x > (hostRef.current?.clientWidth ?? 0) / 2;
          return (
            <text
              key={`edge-${i}`}
              data-touch-edge={e.text}
              x={right ? e.x - 18 : e.x + 18}
              y={Math.max(14, e.y - 14)}
              textAnchor={right ? "end" : "start"}
              fontSize={12}
              fontWeight={700}
              fill="var(--touch)"
              stroke="var(--background)"
              strokeWidth={3}
              paintOrder="stroke"
            >
              {right ? `${e.text} →` : `← ${e.text}`}
            </text>
          );
        })}
        {rings.map((r) => (
          <circle
            key={r.index}
            data-ring={inputRef.current.indexToId[r.index]}
            cx={r.x}
            cy={r.y}
            r={r.r}
            fill="none"
            stroke="var(--touch)"
            strokeWidth={r.far ? 3 : 1.5}
          />
        ))}
      </svg>
      {routed.failed > 0 && (
        <p role="status" className="absolute bottom-16 left-3 z-[6] rounded-xl border bg-background/95 px-2 py-1 text-sm" data-testid="touch-failed">
          {routed.failed} {routed.failed === 1 ? "link" : "links"} to the other file not drawn: no clear path between the dots at this zoom. Zoom in, or see the box.
        </p>
      )}
      <div
        className="pointer-events-none absolute inset-x-0 top-0 bottom-14 z-[5] overflow-hidden"
        aria-hidden="true"
      >
        {labels.filter((label) => !giveWay.has(label.index)).map((label) => (
          <span
            key={label.index}
            data-pinned={label.pinned}
            data-label-for={inputRef.current.indexToId[label.index]}
            className="absolute max-w-[16rem] -translate-x-1/2 -translate-y-full truncate rounded bg-background/85 px-1 text-xs leading-tight text-foreground data-[pinned=true]:font-semibold data-[pinned=true]:ring-1 data-[pinned=true]:ring-chain"
            style={{ left: label.x, top: label.y }}
          >
            {label.text}
          </span>
        ))}
      </div>
      {/* Its own strip under the drawing, as in the flow, so it never covers a point. */}
      <div
        className="absolute inset-x-0 bottom-0 z-10 flex h-14 items-center justify-end border-t bg-background px-3"
        data-testid="zoom-bar"
      >
        <div className="flex gap-1">
          <button type="button" className={BAR_BUTTON} onClick={() => zoomBy(1.25)} aria-label="Zoom in">
            +
          </button>
          <button type="button" className={BAR_BUTTON} onClick={() => zoomBy(0.8)} aria-label="Zoom out">
            −
          </button>
          {fitIds !== null && (
            <button
              type="button"
              className={cnBar}
              data-testid="fit-chain"
              onClick={() => selfRef.current?.fit(fitIds, coveredBy())}
            >
              Fit chain
            </button>
          )}
          <button
            type="button"
            className={cnBar}
            data-testid="fit-whole"
            onClick={() => selfRef.current?.fit(null, coveredBy())}
          >
            Whole graph
          </button>
        </div>
      </div>
    </>
  );
}

const BAR_BUTTON =
  "h-10 min-w-10 rounded-xl px-2 text-base hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring";
const cnBar = "h-10 rounded-xl px-3 text-sm hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring";
