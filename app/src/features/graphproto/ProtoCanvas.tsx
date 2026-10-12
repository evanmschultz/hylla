/**
 * One cosmos.gl renderer for both prototype tabs.
 *
 * cosmos.gl owns the camera, the force layout and, in every Graph view, every
 * point and line. It draws no text, so the board's Flow ("boxes") is drawn as
 * DOM boxes and SVG lines placed over the canvas from cosmos.gl's own positions
 * each frame; a Graph ("dots"), board or code, is drawn by cosmos.gl with a
 * few names placed over it.
 */

import { LABEL_BUDGET, SPACE_SIZE, toCosmos } from "@/features/graph/toCosmos";
import type { HyllaGraph } from "@/features/graph/toGraphology";
import { cn } from "@/lib/utils";
import { Graph } from "@cosmos.gl/graph";
import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import { edgeLit, type Role } from "./chain";
import type { FlowResult } from "./flowLayout";
import {
  type Circle,
  circleRect,
  type DotName,
  leaderRect,
  type NameSite,
  type NameSpot,
  nameRectAt,
  overlaps,
  pickDotNames,
  pickNames,
  type Rect,
} from "./placement";
import { roomForNames } from "./separate";
import { setAside, spreadToShape } from "./shape";
import type { Hue, ProtoColors, Rgba } from "./themeColors";

export type Look = "boxes" | "dots";
export type Mode = "flow" | "graph";

/** What is lit: a chain around one node, or what an option would touch. */
export interface Lit {
  members: ReadonlyMap<string, Role>;
  /** Nodes an option preview touches; null when no option is previewed. */
  preview: ReadonlySet<string> | null;
}

export interface NodeFace {
  title: string;
  /** Short tag shown inside a circle, and as a chip on a box. */
  tag: string | null;
  hue: Hue | null;
  /** One word of state shown on the box, e.g. "Needs you". */
  flag: string | null;
}

export interface ProtoCanvasHandle {
  /** Where a node is on screen, relative to the canvas, with its drawn radius. */
  screenOf(id: string): { x: number; y: number; r: number } | null;
  /** Screen spots for many nodes at once: one read of the renderer's positions. */
  screenOfMany(ids: readonly string[]): Map<string, { x: number; y: number }>;
  /** What these nodes cover on screen: each node, and the name under it where one may be written. */
  footprints(ids: Iterable<string>): Rect[];
  /** The canvas's size on screen. */
  size(): { w: number; h: number };
  /**
   * Moves the camera to show these nodes with the picture around them (see
   * `frameViewRef`); `focus`, the node they were walked from, is always in view.
   */
  frame(ids: readonly string[], focus: string): void;
  /** Pans just far enough that the node is wholly on screen, keeping the zoom. */
  reveal(id: string): void;
  fit(): void;
}

interface Props {
  graph: HyllaGraph;
  look: Look;
  mode: Mode;
  flow: FlowResult | null;
  colors: ProtoColors;
  face: (id: string) => NodeFace;
  lit: Lit | null;
  cursor: string | null;
  pinned: string | null;
  /** Groups the force layout pulls together (code: by crate or app area). */
  cluster?: (id: string) => number | undefined;
  onHover: (id: string | null) => void;
  onPick: (id: string | null) => void;
  /** The camera moved, so anything placed at a node's screen spot is stale. */
  onCamera: () => void;
  /** True while the forces run, false once the picture holds still. */
  onLayout?: (running: boolean) => void;
  /** Names the nodes linked to nothing, drawn above where they sit. */
  isolatedLabel?: (count: number) => string;
}

/** Box size in layout units; a flow box is drawn at this size times the zoom. */
export const BOX_W = 236;
export const BOX_H = 50;
/** A circle's size in screen px at full zoom and at the least zoom; between, it follows the zoom. */
const CIRCLE_D = 64;
const MIN_CIRCLE_PX = 30;
/** The least screen distance between two circles once the picture is fitted. */
const MIN_SPACING_PX = MIN_CIRCLE_PX + 16;
/** Half the width of the name under a circle: the room the layout starts from. */
const CIRCLE_LABEL_ROOM = 76;
const FIT_PADDING = 0.06;
const MOVE_MS = 650;
const SETTLE_BUDGET_MS = 9000;
const LIT_LABELS = 24;
/**
 * The closest the reader may zoom in. cosmos.gl sets no ceiling, and far past
 * any useful view its camera overflows: Fit from there drew NaN paths.
 */
const MAX_ZOOM = 40;
/**
 * Framing a pinned chain in a big graph reaches past this many of the nodes
 * nearest it, so the picture around the chain stays in view wherever it sits
 * without the camera leaving its neighbourhood.
 */
const FRAME_CONTEXT_NODES = 150;
/** How far past the farthest of those nodes the frame reaches, so they sit inside it, not on its edge. */
const CONTEXT_ROOM = 1.25;
/**
 * The least share of the canvas's short side a framed board fills. A board
 * shaped for one canvas, framed whole on a canvas of another shape (a phone's
 * pinned panel takes the lower half), would otherwise leave most of it empty.
 */
const SHAPE_FILL = 0.8;
/** Room kept between a revealed node and the canvas's edge, in px. */
const REVEAL_MARGIN_PX = 24;
const REVEAL_MS = 400;
/** Below this many nodes a Graph is a board, not a codebase: bigger dots, a quicker settle. */
const SMALL_GRAPH = 1000;
/**
 * How strongly what is not lit still shows. Around a pinned chain, or on a
 * board, it is the context the reader came to see; across a whole codebase at
 * full view, anything more buries the chain under 49k other points.
 */
const CONTEXT_GREYOUT = 0.3;
const FAR_GREYOUT = 0.1;
/**
 * The least size, in screen px, the camera draws a Flow title at on its own:
 * a Flow that fits whole only below it opens at this size on the pinned box
 * or the start of the lineage, and the reader pans. Fit still shows it all.
 */
const FLOW_TITLE_MIN_PX = 12;
/** `.gp-box .gp-title`'s size in rem, as graphproto.css sets it. */
const FLOW_TITLE_REM = 0.875;
/** Screen px between the dots of a board's block of unlinked decisions. */
const ASIDE_SPACING_PX = 28;
/** Room left around a Flow window's first box, in layout units. */
const FLOW_WINDOW_MARGIN = 24;
/** A name's room each side of the canvas edge it is kept inside, in px. */
const NAME_EDGE_PX = 4;
/** The overlay name's character width and padding, as `.gp-label` sets it. */
const NAME_CHAR_PX = 6.4;
const NAME_PAD_PX = 6;

/**
 * Screen px per space unit, read from where two points land. cosmos.gl's own
 * radius stops shrinking at one pixel, so far out it reads the scale too big.
 */
function screenScale(cosmos: Graph): number {
  const a = cosmos.spaceToScreenPosition([0, 0]);
  const b = cosmos.spaceToScreenPosition([1000, 0]);
  return Math.abs(b[0] - a[0]) / 1000;
}

interface Bounds {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** The space these points cover; null when none has a position. */
function boundsOf(
  pos: ArrayLike<number>,
  indices: readonly number[],
): Bounds | null {
  let b: Bounds | null = null;
  for (const i of indices) {
    const x = pos[i * 2];
    const y = pos[i * 2 + 1];
    if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
    b =
      b === null
        ? { left: x, top: y, right: x, bottom: y }
        : {
            left: Math.min(b.left, x),
            top: Math.min(b.top, y),
            right: Math.max(b.right, x),
            bottom: Math.max(b.bottom, y),
          };
  }
  return b;
}

/** The `count` points nearest (x, y) among those `eligible` says may count. */
function nearest(
  pos: ArrayLike<number>,
  total: number,
  x: number,
  y: number,
  count: number,
  eligible: (i: number) => boolean,
): number[] {
  const near: { i: number; d: number }[] = [];
  for (let i = 0; i < total; i += 1) {
    if (!eligible(i)) continue;
    const dx = pos[i * 2] - x;
    const dy = pos[i * 2 + 1] - y;
    const d = dx * dx + dy * dy;
    if (Number.isFinite(d)) near.push({ i, d });
  }
  if (near.length > count) near.sort((a, b) => a.d - b.d);
  return near.slice(0, count).map((n) => n.i);
}

/** A span of `size` on one axis around `mid`, kept inside `lo`..`hi` where it fits. */
function spanWithin(
  mid: number,
  size: number,
  lo: number,
  hi: number,
): [number, number] {
  let a = mid - size / 2;
  if (a + size > hi) a = hi - size;
  if (a < lo) a = lo;
  return [a, a + size];
}

/**
 * `view` cut along its long side, around `keep`, so that fitted to a canvas
 * of `aspect` (width over height) it fills at least `fill` of the canvas's
 * short side. `keep` stays whole, and nothing outside `view` is added.
 */
function cropToShape(
  view: Bounds,
  keep: Bounds,
  aspect: number,
  fill: number,
): Bounds {
  const w = view.right - view.left;
  const h = view.bottom - view.top;
  if (!(aspect > 0) || !(w > 0) || !(h > 0)) return view;
  if (w / h > aspect / fill) {
    const [left, right] = spanWithin(
      (keep.left + keep.right) / 2,
      Math.max((h * aspect) / fill, keep.right - keep.left),
      view.left,
      view.right,
    );
    return { ...view, left, right };
  }
  if (w / h < aspect * fill) {
    const [top, bottom] = spanWithin(
      (keep.top + keep.bottom) / 2,
      Math.max(w / (aspect * fill), keep.bottom - keep.top),
      view.top,
      view.bottom,
    );
    return { ...view, top, bottom };
  }
  return view;
}

/**
 * How far to move what spans `lo`..`hi` on one screen axis so it sits inside
 * `0`..`size` with `REVEAL_MARGIN_PX` to spare; 0 when it already does. What
 * cannot fit is centred.
 */
function intoView(lo: number, hi: number, size: number): number {
  const m = REVEAL_MARGIN_PX;
  if (hi - lo > size - 2 * m) {
    const d = size / 2 - (lo + hi) / 2;
    return Math.abs(d) < 0.5 ? 0 : d;
  }
  if (lo < m) return m - lo;
  if (hi > size - m) return size - m - hi;
  return 0;
}

/** d3-zoom's wheel step, which cosmos.gl keeps: a wheel takes the zoom to zoom × 2^step. */
function wheelStep(e: WheelEvent): number {
  return (
    -e.deltaY *
    (e.deltaMode === 1 ? 0.05 : e.deltaMode ? 1 : 0.002) *
    (e.ctrlKey ? 10 : 1)
  );
}

function union(a: Bounds, b: Bounds | null): Bounds {
  return b === null
    ? a
    : {
        left: Math.min(a.left, b.left),
        top: Math.min(a.top, b.top),
        right: Math.max(a.right, b.right),
        bottom: Math.max(a.bottom, b.bottom),
      };
}

/** Each graph's settled force layout, so a return to it does not run the forces again. */
const settledLayout = new WeakMap<HyllaGraph, Float32Array>();

/** Each graph's renderer input, built once: a return to its tab reuses it. */
const builtInput = new WeakMap<HyllaGraph, ReturnType<typeof toCosmos>>();
function inputFor(graph: HyllaGraph): ReturnType<typeof toCosmos> {
  let built = builtInput.get(graph);
  if (built === undefined) {
    built = toCosmos(graph);
    builtInput.set(graph, built);
  }
  return built;
}

function hueRgba(colors: ProtoColors, hue: Hue | null): Rgba {
  return hue === null ? colors.other : colors.hueRgba[hue];
}

const measureCanvas =
  typeof document === "undefined" ? null : document.createElement("canvas");

/**
 * A name's width on one line, in px, in the font it is drawn in; undefined
 * where text cannot be measured, so placement falls back to its estimate.
 */
function measureText(
  cache: Map<string, number>,
  font: string,
  text: string,
): number | undefined {
  const key = `${font}\u0000${text}`;
  const hit = cache.get(key);
  if (hit !== undefined) return hit;
  const ctx = measureCanvas?.getContext("2d") ?? null;
  if (ctx === null || font === "") return undefined;
  ctx.font = font;
  // A pixel of slack for the browser's own rounding.
  const w = Math.ceil(ctx.measureText(text).width) + 1;
  // A width taken before the web font loads is the fallback font's: use it, never keep it.
  if (document.fonts?.status === "loaded") cache.set(key, w);
  return w;
}

/** The font a circle's name is drawn in, read from the drawn name itself. */
function nameFont(el: HTMLElement | null | undefined): string {
  const under = el?.querySelector(".gp-under");
  if (!under) return "";
  const cs = getComputedStyle(under);
  return `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
}

/** One rem in px: the General font size, which every name here is set in. */
function rootRemPx(): number {
  return (
    Number.parseFloat(getComputedStyle(document.documentElement).fontSize) || 16
  );
}

/** The Flow scale its titles are drawn at `FLOW_TITLE_MIN_PX`, at the reader's font size. */
function flowReadScale(): number {
  return FLOW_TITLE_MIN_PX / (FLOW_TITLE_REM * rootRemPx());
}

export const ProtoCanvas = forwardRef<ProtoCanvasHandle, Props>(
  function ProtoCanvas(props, ref) {
    const { graph, look, mode, flow, colors, face, lit, cursor, pinned } =
      props;
    const hostRef = useRef<HTMLDivElement>(null);
    const boxRefs = useRef<(HTMLDivElement | null)[]>([]);
    const edgeRefs = useRef<(SVGPathElement | null)[]>([]);
    const cosmosRef = useRef<Graph | null>(null);
    const dirtyRef = useRef(true);
    const flipRef = useRef(1);
    const settleTimer = useRef<number | null>(null);
    const settleRef = useRef<() => void>(() => {});
    const blockLabelRef = useRef<HTMLDivElement>(null);
    /** Where flow layout (0, 0) sits in the renderer's space. */
    const flowOrigin = useRef({ x: 0, y: 0 });
    /** Each circle's drawn radius in screen px, as last painted. */
    const radiusRef = useRef(CIRCLE_D / 2);
    /** Where each written name sits by its circle, as last painted in Graph. */
    const spotRef = useRef(new Map<number, NameSpot>());
    /** Names' measured widths, by font and text. */
    const widthCache = useRef(new Map<string, number>());
    const rootRef = useRef<HTMLDivElement>(null);
    /** The camera shows the whole picture, as a fit left it; a reader's own zoom or a pan clears it. */
    const fittedRef = useRef(true);
    /**
     * The reader pressed Fit: every box stays in view, at whatever size, while
     * the canvas changes room, until they zoom or the camera moves elsewhere.
     * A Flow too big to read whole would otherwise go back to being a window.
     */
    const fitAskedRef = useRef(false);
    const baseLinkColors = useRef<Float32Array | null>(null);
    const placedRef = useRef(false);
    /** Flow's own camera; `whole` says it shows every box rather than a window. */
    const flowViewRef = useRef<
      (pos: ArrayLike<number>) => {
        positions: number[];
        padding: number;
        whole: boolean;
      }
    >((pos) => ({
      positions: Array.from(pos),
      padding: FIT_PADDING,
      whole: true,
    }));
    /** The chain the camera framed last, until the reader moves it or unpins. */
    const framedRef = useRef<{
      ids: readonly string[];
      focus: string;
    } | null>(null);
    const frameViewRef = useRef<
      (
        ids: readonly string[],
        focus: string,
      ) => { positions: number[]; padding: number } | null
    >(() => null);
    /**
     * Pans just far enough that the first node is wholly in view, with the
     * rest when all of them fit, after first moving the picture by `pending`
     * screen px; true when the camera moved.
     */
    const revealRef = useRef<
      (ids: readonly string[], pending?: { dx: number; dy: number }) => boolean
    >(() => false);
    /** The canvas's size as the renderer last took it, when a resize was handled. */
    const sizeSeen = useRef({ w: 0, h: 0 });
    /**
     * Set when the camera moves on its own, until the pointer next moves:
     * what then lands under a still pointer is not what the reader points at.
     */
    const hoverHeld = useRef(false);
    const [placed, setPlaced] = useState(false);
    const propsRef = useRef(props);
    propsRef.current = props;
    const [ready, setReady] = useState(false);
    const [labels, setLabels] = useState<
      { index: number; text: string; x: number; y: number; strong: boolean }[]
    >([]);

    const input = useMemo(() => inputFor(graph), [graph]);
    const inputRef = useRef(input);
    inputRef.current = input;
    /** Edges by point index: `[from, to]`, `from` relying on `to`. */
    const edges = useMemo(() => {
      const out: [number, number][] = [];
      for (let i = 0; i < input.links.length; i += 2)
        out.push([input.links[i], input.links[i + 1]]);
      return out;
    }, [input]);
    const faces = useMemo(
      () => input.indexToId.map((id) => face(id)),
      [input, face],
    );

    // Renderer: one per graph and look. Everything else it reads comes through refs.
    useEffect(() => {
      const host = hostRef.current;
      if (host === null) return;
      let alive = true;
      const p = propsRef.current;
      // A graph the size of a board needs a stronger pull and a shorter
      // cool-down than a codebase: with a codebase's forces it spreads thin
      // around far knots and is still moving when the settle budget ends.
      const small = inputRef.current.total < SMALL_GRAPH;
      const cosmos = new Graph(host, {
        backgroundColor: p.colors.background,
        spaceSize: SPACE_SIZE,
        randomSeed: "hylla-graph-prototype",
        rescalePositions: false,
        enableDrag: false,
        enableZoom: true,
        fitViewOnInit: false,
        enableSimulation: false,
        enableSimulationDuringZoom: false,
        transitionDuration: MOVE_MS,
        renderHoveredPointRing: look === "dots",
        hoveredPointRingColor: p.colors.primary,
        focusedPointRingColor: p.colors.primary,
        hoveredPointCursor: "pointer",
        renderLinks: look === "dots",
        scalePointsOnZoom: look === "boxes",
        pointGreyoutOpacity: small ? CONTEXT_GREYOUT : FAR_GREYOUT,
        linkGreyoutOpacity: 0.03,
        linkDefaultArrows: false,
        linkWidthScale: 1,
        curvedLinks: true,
        linkVisibilityDistanceRange: [80, 900],
        linkVisibilityMinTransparency: 0.35,
        // Code: clusters pull each crate or app area to its own island, so the
        // picture shows structure rather than one round blob. Board: the forces
        // decide only the shape; `spread` and `separate` then give every circle
        // and its name room (see `settle`).
        simulationGravity: look === "dots" && small ? 0.4 : 0.12,
        simulationRepulsion: look === "dots" ? 1.3 : 1,
        simulationLinkSpring: look === "dots" ? 0.9 : 1,
        simulationLinkDistance: 10,
        simulationFriction: 0.86,
        simulationDecay: look === "dots" ? (small ? 300 : 5000) : 3000,
        simulationCluster: look === "dots" ? (small ? 0.3 : 0.6) : 0,
        simulationCollision: look === "dots" ? 1 : 0,
        simulationCollisionPadding: 0.5,
        onZoom: (_e, userDriven) => {
          if (userDriven) {
            fittedRef.current = false;
            fitAskedRef.current = false;
            framedRef.current = null;
          } else if (!hoverHeld.current) {
            hoverHeld.current = true;
            propsRef.current.onHover(null);
          }
          dirtyRef.current = true;
          propsRef.current.onCamera();
        },
        // A touch pinch never passes the wheel guard below, so a zoom the
        // reader leaves past the ceiling is taken back to it.
        onZoomEnd: (_e, userDriven) => {
          if (!userDriven || cosmos.getZoomLevel() <= MAX_ZOOM * 1.001) return;
          // After the gesture that ended, never inside it.
          window.setTimeout(() => {
            if (alive) cosmos.setZoomLevel(MAX_ZOOM, MOVE_MS);
          }, 0);
        },
        onSimulationTick: () => {
          dirtyRef.current = true;
        },
        onTransition: () => {
          dirtyRef.current = true;
        },
        onSimulationEnd: () => settle(),
        onBackgroundClick: () => propsRef.current.onPick(null),
        onPointClick: (index) => {
          if (look !== "dots") return;
          const id = inputRef.current.indexToId[index];
          if (id !== undefined) propsRef.current.onPick(id);
        },
        onPointMouseOver: (index) => {
          if (look !== "dots" || hoverHeld.current) return;
          propsRef.current.onHover(inputRef.current.indexToId[index] ?? null);
        },
        onPointMouseOut: () => {
          if (look === "dots") propsRef.current.onHover(null);
        },
      });
      cosmosRef.current = cosmos;

      function settle(): void {
        if (settleTimer.current !== null) {
          window.clearTimeout(settleTimer.current);
          settleTimer.current = null;
        }
        if (!cosmos.isReady) return;
        cosmos.stop();
        cosmos.setConfigPartial({ enableSimulation: false });
        if (look === "boxes") {
          // A circle and the name under it never sit on another one.
          const apart = roomForNames(
            Float32Array.from(cosmos.getPointPositions()),
            Array.from(inputRef.current.pointDegrees, (d) => d > 0),
            CIRCLE_LABEL_ROOM * 2,
            flipRef.current === -1 ? -1 : 1,
            {
              width: hostRef.current?.clientWidth ?? 0,
              height: hostRef.current?.clientHeight ?? 0,
              padding: FIT_PADDING,
              minPx: MIN_SPACING_PX,
            },
          );
          cosmos.setPointPositions(apart, true);
          cosmos.render(undefined, MOVE_MS);
          cosmos.fitViewByPointPositions(
            Array.from(apart),
            MOVE_MS,
            FIT_PADDING,
          );
        } else {
          // The forces leave a round picture; a wide (or tall) canvas wants
          // its groups spread along its long side.
          const w = hostRef.current?.clientWidth ?? 0;
          const h = hostRef.current?.clientHeight ?? 0;
          const now = inputRef.current;
          const ids = now.indexToId;
          const cl = propsRef.current.cluster;
          const groupOf = (i: number) => cl?.(ids[i]);
          const settled = Float32Array.from(cosmos.getPointPositions());
          // On a board, what is linked to nothing is set aside in a block
          // under the rest, as Flow does: left to the forces it drifts far
          // off, and the fit spends the canvas on the gap.
          const unlinked: number[] = [];
          if (now.total < SMALL_GRAPH && now.pointDegrees.some((d) => d > 0))
            for (let i = 0; i < now.total; i += 1)
              if (now.pointDegrees[i] === 0) unlinked.push(i);
          unlinked.sort(
            (a, b) =>
              (groupOf(a) ?? Number.POSITIVE_INFINITY) -
                (groupOf(b) ?? Number.POSITIVE_INFINITY) || a - b,
          );
          const aside = new Set(unlinked);
          const room = 1 - 2 * FIT_PADDING;
          const perRow = Math.max(1, Math.floor((w * room) / ASIDE_SPACING_PX));
          const blockPx =
            unlinked.length === 0
              ? 0
              : (Math.ceil(unlinked.length / perRow) + 2.5) * ASIDE_SPACING_PX;
          let shaped: Float32Array = settled;
          if (w > 0 && h > blockPx) {
            const rest = spreadToShape(
              settled,
              groupOf,
              w / (h - blockPx),
              (i) => !aside.has(i),
            );
            // The block's spacing on screen, at the scale the rest is fitted to.
            const linked = boundsOf(
              rest,
              Array.from({ length: now.total }, (_, i) => i).filter(
                (i) => !aside.has(i),
              ),
            );
            const k =
              linked === null
                ? 0
                : Math.min(
                    (w * room) / (linked.right - linked.left || 1),
                    ((h - blockPx) * room) / (linked.bottom - linked.top || 1),
                  );
            shaped =
              k > 0
                ? setAside(
                    rest,
                    unlinked,
                    ASIDE_SPACING_PX / k,
                    flipRef.current === -1 ? -1 : 1,
                  ).positions
                : rest;
          }
          cosmos.setPointPositions(shaped, true);
          cosmos.render(undefined, MOVE_MS);
          settledLayout.set(graph, shaped);
          cosmos.fitViewByPointPositions(
            Array.from(shaped),
            MOVE_MS,
            FIT_PADDING,
          );
        }
        fittedRef.current = true;
        fitAskedRef.current = false;
        dirtyRef.current = true;
        propsRef.current.onLayout?.(false);
      }
      settleRef.current = settle;

      /** Wheels sent on here in place of one that would pass the ceiling. */
      const capped = new WeakSet<Event>();
      // A zoom-in that would land past the ceiling never reaches cosmos.gl's
      // zoom. A wheel goes on in its place that lands on the ceiling itself,
      // at the same pointer, so one big wheel or a fast pinch still zooms in
      // as far as it may. Zooming out always passes.
      const ceiling = (e: Event) => {
        if (capped.has(e)) return;
        const k = cosmos.getZoomLevel();
        if (e instanceof WheelEvent) {
          const step = wheelStep(e);
          if (step <= 0 || k * 2 ** step <= MAX_ZOOM) return;
          e.preventDefault();
          e.stopPropagation();
          if (!(k > 0) || k >= MAX_ZOOM) return;
          const rest = new WheelEvent("wheel", {
            bubbles: true,
            cancelable: true,
            clientX: e.clientX,
            clientY: e.clientY,
            screenX: e.screenX,
            screenY: e.screenY,
            ctrlKey: e.ctrlKey,
            shiftKey: e.shiftKey,
            altKey: e.altKey,
            metaKey: e.metaKey,
            deltaMode: 0,
            deltaY: -Math.log2(MAX_ZOOM / k) / (0.002 * (e.ctrlKey ? 10 : 1)),
          });
          capped.add(rest);
          e.target?.dispatchEvent(rest);
          return;
        }
        // A double-click doubles the zoom; with Shift it halves it.
        if (
          e.type === "dblclick" &&
          !(e as MouseEvent).shiftKey &&
          k * 2 > MAX_ZOOM
        ) {
          e.preventDefault();
          e.stopPropagation();
        }
      };
      host.addEventListener("wheel", ceiling, {
        capture: true,
        passive: false,
      });
      host.addEventListener("dblclick", ceiling, { capture: true });

      void cosmos.ready.then(() => {
        if (!alive) return;
        const a = cosmos.spaceToScreenPosition([0, 0]);
        const b = cosmos.spaceToScreenPosition([0, 100]);
        // Layout y grows downward; flip it when the space's y grows upward.
        flipRef.current = b[1] < a[1] ? -1 : 1;
        const now = inputRef.current;
        const kept = look === "dots" ? settledLayout.get(graph) : undefined;
        // A copy: the input is kept for the graph's next showing.
        cosmos.setPointPositions(
          Float32Array.from(kept ?? now.pointPositions),
          true,
        );
        cosmos.setLinks(now.links);
        const cl = propsRef.current.cluster;
        if (cl !== undefined && look === "dots") {
          const of = now.indexToId.map((id) => cl(id));
          cosmos.setPointClusters(of);
        }
        cosmos.render(undefined, 0);
        setReady(true);
        // A tuning handle for this test page: the look is iterated live in the
        // real app, then the values that read best are written back here.
        (window as unknown as { __graphproto?: unknown }).__graphproto = {
          cosmos,
          relayout(config: Record<string, unknown>) {
            cosmos.setConfigPartial({ ...config, enableSimulation: true });
            cosmos.setPointPositions(
              Float32Array.from(inputRef.current.pointPositions),
              true,
            );
            cosmos.render(undefined, 0);
            cosmos.unpause();
            cosmos.start(1);
            propsRef.current.onLayout?.(true);
            if (settleTimer.current !== null)
              window.clearTimeout(settleTimer.current);
            settleTimer.current = window.setTimeout(settle, SETTLE_BUDGET_MS);
          },
          settle: () => settle(),
        };
      });

      // A board drawn whole stays whole when its room changes (the pinned panel
      // opening or closing), with the fit's margin kept on every side. The
      // renderer takes the new size on its next frame, so the fit waits for it.
      // A framed chain stays framed the same way when its room changes (on a
      // phone the pinned panel opens under the graph just after the frame),
      // and a box pinned in a Flow window stays in view.
      let refit = 0;
      sizeSeen.current = { w: host.clientWidth, h: host.clientHeight };
      const resized = new ResizeObserver(() => {
        window.cancelAnimationFrame(refit);
        refit = window.requestAnimationFrame(() => {
          refit = window.requestAnimationFrame(() => {
            const was = sizeSeen.current;
            const now = { w: host.clientWidth, h: host.clientHeight };
            sizeSeen.current = now;
            if (!cosmos.isReady || settleTimer.current !== null) return;
            if (look === "boxes" && !placedRef.current) return;
            const framed = framedRef.current;
            const flowing =
              look === "boxes" && propsRef.current.mode === "flow";
            if (flowing && (framed !== null || !fittedRef.current)) {
              // cosmos.gl keeps the view's centre when the canvas changes
              // size. A Flow window keeps its top-left corner instead, so
              // the boxes stay where the reader saw them and the panel
              // covers, or gives back, only the side it opens on.
              revealRef.current(framed?.ids ?? [], {
                dx: (was.w - now.w) / 2,
                dy: (was.h - now.h) / 2,
              });
              return;
            }
            const view =
              framed !== null
                ? frameViewRef.current(framed.ids, framed.focus)
                : !fittedRef.current
                  ? null
                  : flowing && !fitAskedRef.current
                    ? flowViewRef.current(cosmos.getPointPositions())
                    : {
                        positions: Array.from(cosmos.getPointPositions()),
                        padding: FIT_PADDING,
                      };
            if (view === null) return;
            cosmos.fitViewByPointPositions(
              view.positions,
              MOVE_MS,
              view.padding,
            );
            dirtyRef.current = true;
          });
        });
      });
      resized.observe(host);

      let frame = 0;
      const loop = () => {
        if (dirtyRef.current && cosmos.isReady) {
          dirtyRef.current = false;
          paintRef.current();
        }
        frame = window.requestAnimationFrame(loop);
      };
      frame = window.requestAnimationFrame(loop);

      return () => {
        alive = false;
        host.removeEventListener("wheel", ceiling, { capture: true });
        host.removeEventListener("dblclick", ceiling, { capture: true });
        resized.disconnect();
        window.cancelAnimationFrame(refit);
        window.cancelAnimationFrame(frame);
        if (settleTimer.current !== null)
          window.clearTimeout(settleTimer.current);
        settleTimer.current = null;
        cosmosRef.current = null;
        placedRef.current = false;
        setPlaced(false);
        setReady(false);
        cosmos.destroy();
      };
    }, [graph, look]);

    // Colours and sizes: theme, hue, and how big each point is drawn.
    useEffect(() => {
      const cosmos = cosmosRef.current;
      if (!ready || cosmos === null) return;
      const n = input.total;
      const pc = new Float32Array(n * 4);
      const ps = new Float32Array(n);
      // A node with no category (code: a name graphify could not resolve) is
      // context, not structure: drawn small and faint, and its lines pull weakly
      // so shared names like `Error` do not knot every crate into one ball.
      const context = (i: number) => faces[i].hue === null;
      // A codebase's dot sizes leave a board of a hundred specks; a small
      // graph draws each dot big enough to see and point at.
      const small = n < SMALL_GRAPH;
      const dot = (deg: number) =>
        small
          ? 7 + Math.min(Math.sqrt(deg) * 3, 12)
          : 3 + Math.min(Math.sqrt(deg) * 1.6, 14);
      for (let i = 0; i < n; i += 1) {
        const [r, g, b] = hueRgba(colors, faces[i].hue);
        pc.set(
          [r, g, b, look === "boxes" ? 0 : context(i) ? 0.45 : 0.95],
          i * 4,
        );
        ps[i] =
          look === "boxes"
            ? mode === "flow"
              ? BOX_H
              : CIRCLE_D
            : context(i)
              ? 2.5
              : dot(input.pointDegrees[i]);
      }
      cosmos.setPointColors(pc);
      cosmos.setPointSizes(ps);
      const links = input.links.length / 2;
      const lc = new Float32Array(links * 4);
      const strength = new Float32Array(links);
      const [mr, mg, mb] = colors.muted;
      // Grey lines read heavier on a light canvas than on a dark one.
      const alpha = colors.mode === "dark" ? 0.3 : 0.16;
      for (let l = 0; l < links; l += 1) {
        const weak =
          context(input.links[l * 2]) || context(input.links[l * 2 + 1]);
        lc.set([mr, mg, mb, weak ? alpha / 3 : alpha], l * 4);
        strength[l] = weak ? 0.08 : 1;
      }
      cosmos.setLinkColors(lc);
      baseLinkColors.current = lc;
      if (look === "dots") cosmos.setLinkStrength(strength);
      cosmos.setConfigPartial({
        backgroundColor: colors.background,
        hoveredPointRingColor: colors.primary,
        focusedPointRingColor: colors.primary,
      });
      cosmos.render(undefined, 0);
      dirtyRef.current = true;
    }, [ready, colors, faces, input, look, mode]);

    // Layout: flow places every point; graph lets the forces run from where they are.
    useEffect(() => {
      const cosmos = cosmosRef.current;
      if (!ready || cosmos === null) return;
      if (settleTimer.current !== null)
        window.clearTimeout(settleTimer.current);
      settleTimer.current = null;
      const settle = settleRef.current;
      if (mode === "flow") {
        if (flow === null) return;
        cosmos.stop();
        cosmos.setConfigPartial({ enableSimulation: false });
        let w = 0;
        let h = 0;
        for (const p of flow.positions.values()) {
          w = Math.max(w, p.x + BOX_W / 2);
          h = Math.max(h, p.y + BOX_H / 2);
        }
        const ox = SPACE_SIZE / 2 - w / 2;
        const oy = SPACE_SIZE / 2 - (flipRef.current * h) / 2;
        flowOrigin.current = { x: ox, y: oy };
        const pos = new Float32Array(input.total * 2);
        input.indexToId.forEach((id, i) => {
          const p = flow.positions.get(id) ?? { x: 0, y: 0 };
          pos[i * 2] = ox + p.x;
          pos[i * 2 + 1] = oy + flipRef.current * p.y;
        });
        // The first placement snaps: animating out of the seed scatter shows a
        // tangle that means nothing. Later switches animate, so the eye follows.
        const move = placedRef.current ? MOVE_MS : 0;
        placedRef.current = true;
        setPlaced(true);
        cosmos.setPointPositions(pos, true);
        cosmos.render(undefined, move);
        const view = flowViewRef.current(pos);
        cosmos.fitViewByPointPositions(view.positions, move, view.padding);
        fittedRef.current = true;
        fitAskedRef.current = false;
        dirtyRef.current = true;
        propsRef.current.onLayout?.(false);
        return;
      }
      setPlaced(true);
      if (look === "dots" && settledLayout.has(graph)) {
        // Placed from the layout it settled to last time: nothing to run.
        cosmos.fitView(0, FIT_PADDING);
        fittedRef.current = true;
        dirtyRef.current = true;
        propsRef.current.onLayout?.(false);
        return;
      }
      cosmos.setConfigPartial({ enableSimulation: true });
      cosmos.unpause();
      cosmos.start(1);
      propsRef.current.onLayout?.(true);
      settleTimer.current = window.setTimeout(settle, SETTLE_BUDGET_MS);
    }, [ready, mode, flow, input, graph, look]);

    // What is lit. Boxes read it from attributes; dots from cosmos.gl's highlight.
    useEffect(() => {
      const cosmos = cosmosRef.current;
      if (!ready || cosmos === null) return;
      const members = lit?.members ?? null;
      const preview = lit?.preview ?? null;
      if (look === "dots") {
        const on: number[] = [];
        if (members !== null)
          for (const id of members.keys()) {
            const i = input.idToIndex.get(id);
            if (i !== undefined) on.push(i);
          }
        const links: number[] = [];
        if (members !== null)
          edges.forEach(([a, b], li) => {
            if (edgeLit(input.indexToId[a], input.indexToId[b], members))
              links.push(li);
          });
        // A lit line takes the theme's accent and some weight, so the chain
        // reads as a path and not as the faint wiring around it.
        const base = baseLinkColors.current;
        if (base !== null) {
          const lc = Float32Array.from(base);
          const widths = new Float32Array(base.length / 4).fill(1);
          const [pr, pg, pb] = colors.primary;
          for (const li of links) {
            lc.set([pr, pg, pb, 0.95], li * 4);
            widths[li] = 2.5;
          }
          cosmos.setLinkColors(lc);
          cosmos.setLinkWidths(widths);
        }
        const focusId = pinned ?? cursor;
        cosmos.setConfigPartial({
          pointGreyoutOpacity:
            input.total < SMALL_GRAPH || pinned !== null
              ? CONTEXT_GREYOUT
              : FAR_GREYOUT,
          highlightedPointIndices: members === null ? undefined : on,
          highlightedLinkIndices: members === null ? undefined : links,
          focusedPointIndex:
            focusId === null ? undefined : input.idToIndex.get(focusId),
        });
        cosmos.render(undefined, 0);
      } else {
        input.indexToId.forEach((id, i) => {
          const el = boxRefs.current[i];
          if (!el) return;
          const role = members?.get(id);
          el.dataset.state =
            preview !== null
              ? preview.has(id)
                ? "touched"
                : id === pinned
                  ? "focus"
                  : "dim"
              : (role ?? (members === null ? "none" : "dim"));
          el.dataset.cursor = id === cursor ? "true" : "false";
          el.dataset.pinned = id === pinned ? "true" : "false";
        });
        edges.forEach(([a, b], li) => {
          const el = edgeRefs.current[li];
          if (!el) return;
          const from = input.indexToId[a];
          const to = input.indexToId[b];
          el.dataset.state =
            preview !== null
              ? "dim"
              : members === null
                ? "none"
                : edgeLit(from, to, members)
                  ? "lit"
                  : "dim";
          // SVG paints in document order: a lit line goes last so nothing crosses over it.
          if (el.dataset.state === "lit") el.parentNode?.appendChild(el);
        });
      }
      dirtyRef.current = true;
      // Colours re-run this: a theme change repaints the base lines first.
    }, [ready, lit, cursor, pinned, input, edges, look, colors]);

    const paint = () => {
      const cosmos = cosmosRef.current;
      const host = hostRef.current;
      if (cosmos === null || host === null || !cosmos.isReady) return;
      const pos = cosmos.getPointPositions();
      const p = propsRef.current;
      if (look === "boxes") {
        const k = screenScale(cosmos);
        // A circle follows the zoom only down to a size its tag can be read at;
        // its name is set in rem, so it reads the same at every zoom.
        const d = Math.min(CIRCLE_D, Math.max(MIN_CIRCLE_PX, CIRCLE_D * k));
        radiusRef.current = d / 2;
        const scr: [number, number][] = [];
        for (let i = 0; i < input.total; i += 1) {
          const s = cosmos.spaceToScreenPosition([pos[i * 2], pos[i * 2 + 1]]);
          scr.push(s);
          const el = boxRefs.current[i];
          if (!el) continue;
          if (p.mode === "flow")
            el.style.transform = `translate3d(${s[0]}px, ${s[1]}px, 0) scale(${k}) translate(-50%, -50%)`;
          else {
            el.style.width = `${d}px`;
            el.style.height = `${d}px`;
            el.style.transform = `translate3d(${s[0]}px, ${s[1]}px, 0) translate(-50%, -50%)`;
          }
        }
        placeBlockLabel(scr, p.mode === "flow" ? (BOX_H / 2) * k : d / 2, k);
        edges.forEach(([a, b], li) => {
          const el = edgeRefs.current[li];
          if (!el) return;
          // Lines run from the foundation (b) to what relies on it (a).
          const [fx, fy] = scr[b];
          const [tx, ty] = scr[a];
          if (p.mode === "flow") {
            const x0 = fx + (BOX_W / 2) * k;
            const x1 = tx - (BOX_W / 2) * k - 3 * k;
            const dx = Math.max(Math.abs(x1 - x0) / 2, 24 * k);
            el.setAttribute(
              "d",
              `M${x0},${fy} C${x0 + dx},${fy} ${x1 - dx},${ty} ${x1},${ty}`,
            );
          } else {
            const r = d / 2;
            const len = Math.hypot(tx - fx, ty - fy) || 1;
            const ux = (tx - fx) / len;
            const uy = (ty - fy) / len;
            el.setAttribute(
              "d",
              `M${fx + ux * r},${fy + uy * r} L${tx - ux * (r + 3)},${ty - uy * (r + 3)}`,
            );
          }
        });
        if (p.mode === "graph") nameWithoutOverlap(scr, d / 2);
        else boxesCovering(scr, k);
        return;
      }
      // Dots: name the best-connected points in view, plus what the user asked for.
      const bounds = host.getBoundingClientRect();
      // A board's block of unlinked decisions is named once it is set aside.
      const block = blockLabelRef.current;
      let blockRect: Rect | null = null;
      if (block !== null) {
        let left = Number.POSITIVE_INFINITY;
        let top = Number.POSITIVE_INFINITY;
        if (settledLayout.has(graph))
          for (let i = 0; i < input.total; i += 1) {
            if (input.pointDegrees[i] > 0) continue;
            const [x, y] = cosmos.spaceToScreenPosition([
              pos[i * 2],
              pos[i * 2 + 1],
            ]);
            left = Math.min(left, x);
            top = Math.min(top, y);
          }
        const shown = Number.isFinite(left) && Number.isFinite(top);
        block.style.display = shown ? "" : "none";
        if (shown) {
          block.style.transform = `translate3d(${left - 10}px, ${top - 16}px, 0) translate(0, -100%)`;
          blockRect = {
            left: left - 10,
            top: top - 16 - block.offsetHeight,
            right: left - 10 + block.offsetWidth,
            bottom: top - 16,
          };
        }
      }
      const members = p.lit?.members ?? null;
      const strong = new Set<number>();
      for (const id of [p.pinned, p.cursor]) {
        const i = id === null ? undefined : input.idToIndex.get(id);
        if (i !== undefined) strong.add(i);
      }
      const remPx = rootRemPx();
      // `.gp-label`: 0.71875rem type on a 1.35 line, 1px padding above and below.
      const nameHeight = remPx * 0.71875 * 1.35 + 2;
      const family = getComputedStyle(host).fontFamily;
      // On a board every dot is a decision a name must not hide; across a
      // codebase the dots are a texture, and only names keep off names.
      const small = input.total < SMALL_GRAPH;
      const sites: DotName[] = [];
      const points: { index: number; circle: Circle }[] = [];
      for (let i = 0; i < input.total; i += 1) {
        const id = input.indexToId[i];
        const inChain = members?.has(id) ?? false;
        const named = members === null || inChain || strong.has(i);
        if (!named && !small) continue;
        const [x, y] = cosmos.spaceToScreenPosition([
          pos[i * 2],
          pos[i * 2 + 1],
        ]);
        if (
          x < -40 ||
          y < -40 ||
          x > bounds.width + 40 ||
          y > bounds.height + 40
        )
          continue;
        const r = cosmos.spaceToScreenRadius(
          (cosmos.getPointRadiusByIndex(i) ?? 0) / 2,
        );
        const circle = { x, y, r: Number.isFinite(r) ? r : 0 };
        // While a chain is lit, its names may lie over the greyed rest.
        if (small && named) points.push({ index: i, circle });
        if (!named) continue;
        const text = input.pointLabels[i] ?? "";
        if (text === "") continue;
        const isStrong = strong.has(i);
        // Measured on a board; across a codebase, every frame, an estimate.
        const measured = small
          ? measureText(
              widthCache.current,
              family === ""
                ? ""
                : `${isStrong ? 650 : 400} ${0.71875 * remPx}px ${family}`,
              text,
            )
          : undefined;
        // Only the focus outranks the no-overlap rule; the rest of a lit chain
        // competes for room like any other name.
        sites.push({
          index: i,
          text,
          width:
            (measured ?? text.length * NAME_CHAR_PX * (isStrong ? 1.1 : 1)) +
            2 * NAME_PAD_PX,
          circle,
          must: isStrong,
          rank: input.pointDegrees[i],
        });
      }
      const picked = pickDotNames(
        sites,
        points,
        members === null ? LABEL_BUDGET : LIT_LABELS,
        { left: 0, top: 0, right: bounds.width, bottom: bounds.height },
        nameHeight,
        NAME_EDGE_PX,
        blockRect === null ? [] : [blockRect],
      );
      setLabels(
        sites.flatMap((s) => {
          const at = picked.get(s.index);
          return at === undefined
            ? []
            : [
                {
                  index: s.index,
                  text: s.text,
                  x: (at.left + at.right) / 2,
                  y: at.top,
                  strong: s.must,
                },
              ];
        }),
      );
    };
    /**
     * Only names that sit on no other name, and on no circle that is drawn
     * strong, are written: what the reader points at, has the cursor on or
     * pinned first, on whichever side of its circle is clear (or as far out
     * as the canvas allows, joined to its circle by a leader line), then the
     * best connected. While a chain is lit only its members compete; otherwise every
     * node does, up to the Graph view's budget.
     */
    const nameWithoutOverlap = (scr: [number, number][], r: number) => {
      const p = propsRef.current;
      const lit = p.lit;
      const remPx = rootRemPx();
      const font = nameFont(boxRefs.current[0]);
      const sites: NameSite[] = [];
      const avoid: Circle[] = [];
      input.indexToId.forEach((id, i) => {
        const [x, y] = scr[i];
        const asked = id === p.cursor || id === p.pinned;
        const strong =
          lit === null ||
          asked ||
          (lit.preview !== null ? lit.preview.has(id) : lit.members.has(id));
        if (!strong) return;
        const circle = { x, y, r };
        avoid.push(circle);
        sites.push({
          index: i,
          text: faces[i].title,
          width: measureText(widthCache.current, font, faces[i].title),
          circle,
          must: asked || lit?.members.get(id) === "focus",
          rank: input.pointDegrees[i],
        });
      });
      const host = hostRef.current;
      if (host === null) return;
      const pick = pickNames(
        sites,
        avoid,
        lit === null ? LABEL_BUDGET : LIT_LABELS,
        remPx,
        { left: 0, top: 0, right: host.clientWidth, bottom: host.clientHeight },
      );
      spotRef.current = pick.spots;
      boxRefs.current.forEach((el, i) => {
        if (!el) return;
        const spot = pick.spots.get(i);
        el.dataset.name = spot === undefined ? "off" : "on";
        el.dataset.side = spot?.side ?? "below";
        if (spot !== undefined && spot.out > 0) {
          el.dataset.out = "true";
          el.style.setProperty("--gp-out", `${spot.out}px`);
        } else {
          delete el.dataset.out;
          el.style.removeProperty("--gp-out");
        }
      });
      // Read by the real-app check: asked-for names that found no clear spot.
      if (rootRef.current !== null)
        rootRef.current.dataset.namesCovering = String(pick.covering);
    };

    /**
     * Flow writes each title inside its own box, so a title covers another
     * lit node only where the boxes themselves meet: count the asked-for ones
     * that do, and drop what Graph's names left on the nodes.
     */
    const boxesCovering = (scr: [number, number][], k: number) => {
      const p = propsRef.current;
      const lit = p.lit;
      const hw = (BOX_W / 2) * k;
      const hh = (BOX_H / 2) * k;
      const box = (i: number): Rect => ({
        left: scr[i][0] - hw,
        top: scr[i][1] - hh,
        right: scr[i][0] + hw,
        bottom: scr[i][1] + hh,
      });
      const strong: number[] = [];
      const asked: number[] = [];
      input.indexToId.forEach((id, i) => {
        const isAsked =
          id === p.cursor ||
          id === p.pinned ||
          lit?.members.get(id) === "focus";
        if (
          isAsked ||
          lit === null ||
          (lit.preview !== null ? lit.preview.has(id) : lit.members.has(id))
        )
          strong.push(i);
        if (isAsked) asked.push(i);
      });
      const covering = asked.filter((a) =>
        strong.some((s) => s !== a && overlaps(box(a), box(s))),
      ).length;
      spotRef.current = new Map();
      boxRefs.current.forEach((el) => {
        if (!el) return;
        delete el.dataset.name;
        delete el.dataset.side;
        delete el.dataset.out;
        el.style.removeProperty("--gp-out");
      });
      if (rootRef.current !== null)
        rootRef.current.dataset.namesCovering = String(covering);
    };

    /**
     * The block of nodes linked to nothing gets its name above it, in both
     * views. In Flow it is full size while the titles read, and shrinks with
     * the boxes once the Flow is drawn smaller than that, so it keeps inside
     * the gap between the block and the rows above it however small the Flow
     * is drawn.
     */
    const placeBlockLabel = (scr: [number, number][], r: number, k: number) => {
      const el = blockLabelRef.current;
      if (el === null) return;
      const p = propsRef.current;
      let at: [number, number] | null = null;
      let scale = 1;
      if (p.mode === "flow") {
        const b = p.flow?.blocks[0];
        if (b !== undefined) {
          const cosmos = cosmosRef.current;
          const o = flowOrigin.current;
          const s = cosmos?.spaceToScreenPosition([
            o.x + b.x,
            o.y + flipRef.current * b.y,
          ]);
          scale = Math.min(1, k / flowReadScale());
          if (s) at = [s[0], s[1] - 8 * scale];
        }
      } else {
        let left = Number.POSITIVE_INFINITY;
        let top = Number.POSITIVE_INFINITY;
        input.pointDegrees.forEach((deg, i) => {
          if (deg > 0) return;
          left = Math.min(left, scr[i][0] - r);
          top = Math.min(top, scr[i][1] - r);
        });
        if (Number.isFinite(left)) at = [left, top - 8];
      }
      el.style.display = at === null ? "none" : "";
      if (at !== null)
        el.style.transform = `translate3d(${at[0]}px, ${at[1]}px, 0) scale(${scale}) translate(0, -100%)`;
    };

    const paintRef = useRef(paint);
    paintRef.current = paint;

    /**
     * Where Flow's camera goes on its own: the whole lineage while its titles
     * read whole (see `FLOW_TITLE_MIN_PX`), else a window at that size on the
     * pinned box, or on the first box of the lineage.
     */
    flowViewRef.current = (pos) => {
      const all = {
        positions: Array.from(pos),
        padding: FIT_PADDING,
        whole: true,
      };
      const host = hostRef.current;
      const w = host?.clientWidth ?? 0;
      const h = host?.clientHeight ?? 0;
      const n = pos.length / 2;
      const every = Array.from({ length: n }, (_, i) => i);
      const b = boundsOf(pos, every);
      if (w <= 0 || h <= 0 || b === null) return all;
      const room = 1 - 2 * FIT_PADDING;
      const k = Math.min(
        (w * room) / (b.right - b.left || 1),
        (h * room) / (b.bottom - b.top || 1),
      );
      const read = flowReadScale();
      if (k >= read) return all;
      // The content, boxes and all, that a window may show.
      const box = {
        left: b.left - BOX_W / 2 - FLOW_WINDOW_MARGIN,
        right: b.right + BOX_W / 2 + FLOW_WINDOW_MARGIN,
        top: b.top - BOX_H / 2 - FLOW_WINDOW_MARGIN,
        bottom: b.bottom + BOX_H / 2 + FLOW_WINDOW_MARGIN,
      };
      const ww = w / read;
      const wh = h / read;
      const pinnedAt =
        propsRef.current.pinned === null
          ? undefined
          : input.idToIndex.get(propsRef.current.pinned);
      // The lineage starts at its leftmost box; of several, the one on top.
      const top = (i: number) => flipRef.current * pos[i * 2 + 1];
      const first = every.reduce((a, i) =>
        pos[i * 2] < pos[a * 2] ||
        (pos[i * 2] === pos[a * 2] && top(i) < top(a))
          ? i
          : a,
      );
      const at = pinnedAt ?? first;
      const ax = pos[at * 2];
      const ay = pos[at * 2 + 1];
      const [x0, x1] =
        pinnedAt === undefined
          ? [box.left, box.left + ww]
          : spanWithin(ax, ww, box.left, box.right);
      const [y0, y1] = spanWithin(ay, wh, box.top, box.bottom);
      return { positions: [x0, y0, x1, y1], padding: 0, whole: false };
    };

    /**
     * What the camera shows to frame a chain. A board is shown whole, cut
     * around the chain only as far as its shape must be to fill the canvas
     * (see `SHAPE_FILL`). Across a codebase the chain sits in the middle of a
     * window reaching past the nodes nearest it: counted in nodes, not in
     * space, so a chain in an empty stretch still gets the picture around it.
     */
    frameViewRef.current = (ids, focus) => {
      const cosmos = cosmosRef.current;
      const host = hostRef.current;
      if (cosmos === null || !cosmos.isReady) return null;
      const f = input.idToIndex.get(focus);
      // An unresolved name in the chain can sit far off, and framing it
      // would shrink the chain the camera came to show; the pinned node
      // itself is framed whatever it is.
      const at = ids
        .map((id) => input.idToIndex.get(id))
        .filter(
          (i): i is number =>
            i !== undefined && (i === f || faces[i].hue !== null),
        );
      if (f !== undefined && !at.includes(f)) at.push(f);
      if (at.length === 0) return null;
      const pos = cosmos.getPointPositions();
      const chain = boundsOf(pos, at);
      if (chain === null) return null;
      const w = host?.clientWidth ?? 0;
      const h = host?.clientHeight ?? 0;
      // Never so small a window that the fit would zoom past the ceiling.
      const perUnit = screenScale(cosmos) / (cosmos.getZoomLevel() || 1);
      const least =
        perUnit > 0 && Number.isFinite(perUnit)
          ? (Math.max(w, h) * (1 - 2 * FIT_PADDING)) / (2 * perUnit * MAX_ZOOM)
          : 0;
      const cx = (chain.left + chain.right) / 2;
      const cy = (chain.top + chain.bottom) / 2;
      const atLeast = (b: Bounds): Bounds => ({
        left: Math.min(b.left, cx - least),
        right: Math.max(b.right, cx + least),
        top: Math.min(b.top, cy - least),
        bottom: Math.max(b.bottom, cy + least),
      });
      if (input.total < SMALL_GRAPH) {
        const every = Array.from({ length: input.total }, (_, i) => i);
        const view = atLeast(
          cropToShape(
            union(chain, boundsOf(pos, every)),
            chain,
            h > 0 ? w / h : 0,
            SHAPE_FILL,
          ),
        );
        return {
          positions: [view.left, view.top, view.right, view.bottom],
          padding: FIT_PADDING,
        };
      }
      const inChain = new Set(at);
      const around = nearest(
        pos,
        input.total,
        cx,
        cy,
        FRAME_CONTEXT_NODES,
        (i) => !inChain.has(i) && faces[i].hue !== null,
      );
      let reach = 0;
      for (const i of around)
        reach = Math.max(
          reach,
          Math.hypot(pos[i * 2] - cx, pos[i * 2 + 1] - cy),
        );
      const hx = Math.max((chain.right - chain.left) / 2, reach * CONTEXT_ROOM);
      const hy = Math.max((chain.bottom - chain.top) / 2, reach * CONTEXT_ROOM);
      const view = atLeast({
        left: cx - hx,
        right: cx + hx,
        top: cy - hy,
        bottom: cy + hy,
      });
      return {
        positions: [view.left, view.top, view.right, view.bottom],
        padding: FIT_PADDING,
      };
    };

    revealRef.current = (ids, pending = { dx: 0, dy: 0 }) => {
      const cosmos = cosmosRef.current;
      const host = hostRef.current;
      if (cosmos === null || host === null || !cosmos.isReady) return false;
      const pos = cosmos.getPointPositions();
      const k = screenScale(cosmos);
      // The whole node, not its centre: a box a fit left near the edge is in
      // view, and moving the camera for it shifts the whole picture.
      const rects: Rect[] = [];
      for (const id of ids) {
        const i = input.idToIndex.get(id);
        if (i === undefined) continue;
        const [x, y] = cosmos.spaceToScreenPosition([
          pos[i * 2],
          pos[i * 2 + 1],
        ]);
        const r =
          look === "boxes"
            ? radiusRef.current
            : cosmos.spaceToScreenRadius(
                (cosmos.getPointRadiusByIndex(i) ?? 0) / 2,
              );
        const [hw, hh] =
          look === "boxes" && mode === "flow"
            ? [(BOX_W / 2) * k, (BOX_H / 2) * k]
            : [r, r];
        const cx = x + pending.dx;
        const cy = y + pending.dy;
        rects.push({
          left: cx - hw,
          top: cy - hh,
          right: cx + hw,
          bottom: cy + hh,
        });
      }
      const w = host.clientWidth;
      const h = host.clientHeight;
      let dx = pending.dx;
      let dy = pending.dy;
      if (rects.length > 0) {
        const all = rects.reduce((a, b) => ({
          left: Math.min(a.left, b.left),
          top: Math.min(a.top, b.top),
          right: Math.max(a.right, b.right),
          bottom: Math.max(a.bottom, b.bottom),
        }));
        const room = 2 * REVEAL_MARGIN_PX;
        const target =
          all.right - all.left <= w - room && all.bottom - all.top <= h - room
            ? all
            : rects[0];
        dx += intoView(target.left, target.right, w);
        dy += intoView(target.top, target.bottom, h);
      }
      if (Math.abs(dx) < 0.5 && Math.abs(dy) < 0.5) return false;
      fittedRef.current = false;
      fitAskedRef.current = false;
      // The same view moved by (dx, dy): its size, and so the zoom, kept.
      const a = cosmos.screenToSpacePosition([-dx, -dy]);
      const b = cosmos.screenToSpacePosition([w - dx, h - dy]);
      cosmos.fitViewByPointPositions([a[0], a[1], b[0], b[1]], REVEAL_MS, 0);
      dirtyRef.current = true;
      return true;
    };

    // Unpinned, the camera stays where it is, and a resize does not re-frame
    // (a Flow window keeps its top-left corner). A Flow too big to read whole
    // pans a newly pinned box, with the boxes it links to where they fit, into
    // view only as far as it must, so the board does not slide under the
    // reader's click; and keeps them in view when the pinned panel takes room
    // from the canvas.
    useEffect(() => {
      framedRef.current = null;
      const cosmos = cosmosRef.current;
      if (
        pinned === null ||
        !ready ||
        cosmos === null ||
        look !== "boxes" ||
        mode !== "flow" ||
        !placedRef.current
      )
        return;
      // Every box is already in view, and a resize keeps them so.
      if (fitAskedRef.current) return;
      const view = flowViewRef.current(cosmos.getPointPositions());
      if (view.whole) return;
      const at = input.idToIndex.get(pinned);
      const linked = new Set<string>();
      for (const [a, b] of edges) {
        if (a === at) linked.add(input.indexToId[b]);
        if (b === at) linked.add(input.indexToId[a]);
      }
      linked.delete(pinned);
      const ids = [pinned, ...linked];
      framedRef.current = { ids, focus: pinned };
      // When the panel this pin opens has just changed the canvas's size,
      // the renderer has not taken it yet; the resize brings them into view.
      const host = hostRef.current;
      if (
        host !== null &&
        (host.clientWidth !== sizeSeen.current.w ||
          host.clientHeight !== sizeSeen.current.h)
      )
        return;
      revealRef.current(ids);
    }, [pinned, ready, look, mode, input, edges]);

    useImperativeHandle(
      ref,
      () => ({
        screenOf(id) {
          const cosmos = cosmosRef.current;
          const i = input.idToIndex.get(id);
          if (cosmos === null || i === undefined || !cosmos.isReady)
            return null;
          const pos = cosmos.getPointPositions();
          const [x, y] = cosmos.spaceToScreenPosition([
            pos[i * 2],
            pos[i * 2 + 1],
          ]);
          const k = screenScale(cosmos);
          const r =
            look === "boxes"
              ? mode === "flow"
                ? (BOX_H / 2) * k
                : radiusRef.current
              : cosmos.spaceToScreenRadius(
                  (cosmos.getPointRadiusByIndex(i) ?? 0) / 2,
                );
          return { x, y, r };
        },
        footprints(ids) {
          const cosmos = cosmosRef.current;
          const out: Rect[] = [];
          if (cosmos === null || !cosmos.isReady) return out;
          const pos = cosmos.getPointPositions();
          const k = screenScale(cosmos);
          const remPx = rootRemPx();
          const font = nameFont(boxRefs.current[0]);
          for (const id of ids) {
            const i = input.idToIndex.get(id);
            if (i === undefined) continue;
            const [x, y] = cosmos.spaceToScreenPosition([
              pos[i * 2],
              pos[i * 2 + 1],
            ]);
            if (look === "boxes" && mode === "flow") {
              const hw = (BOX_W / 2) * k;
              const hh = (BOX_H / 2) * k;
              out.push({
                left: x - hw,
                top: y - hh,
                right: x + hw,
                bottom: y + hh,
              });
              continue;
            }
            const r =
              look === "boxes"
                ? radiusRef.current
                : cosmos.spaceToScreenRadius(
                    (cosmos.getPointRadiusByIndex(i) ?? 0) / 2,
                  );
            out.push(circleRect(x, y, r));
            if (look === "boxes") {
              const spot: NameSpot = spotRef.current.get(i) ?? {
                side: "below",
                out: 0,
              };
              out.push(
                nameRectAt(
                  faces[i].title,
                  x,
                  y,
                  r,
                  remPx,
                  spot.side,
                  measureText(widthCache.current, font, faces[i].title),
                  spot.out,
                ),
              );
              if (spot.out > 0)
                out.push(leaderRect({ x, y, r }, spot.side, spot.out));
            }
          }
          return out;
        },
        size() {
          const host = hostRef.current;
          return { w: host?.clientWidth ?? 0, h: host?.clientHeight ?? 0 };
        },
        screenOfMany(ids) {
          const out = new Map<string, { x: number; y: number }>();
          const cosmos = cosmosRef.current;
          if (cosmos === null || !cosmos.isReady) return out;
          const pos = cosmos.getPointPositions();
          for (const id of ids) {
            const i = input.idToIndex.get(id);
            if (i === undefined) continue;
            const [x, y] = cosmos.spaceToScreenPosition([
              pos[i * 2],
              pos[i * 2 + 1],
            ]);
            out.set(id, { x, y });
          }
          return out;
        },
        frame(ids, focus) {
          const cosmos = cosmosRef.current;
          const view = frameViewRef.current(ids, focus);
          if (cosmos === null || view === null) return;
          framedRef.current = { ids, focus };
          fittedRef.current = false;
          fitAskedRef.current = false;
          cosmos.fitViewByPointPositions(view.positions, MOVE_MS, view.padding);
        },
        reveal(id) {
          // The camera leaves any chain it framed.
          if (revealRef.current([id])) framedRef.current = null;
        },
        fit() {
          const cosmos = cosmosRef.current;
          if (cosmos === null) return;
          cosmos.fitView(MOVE_MS, FIT_PADDING);
          fittedRef.current = true;
          fitAskedRef.current = true;
          framedRef.current = null;
        },
      }),
      [input, look, mode, faces],
    );

    const isolatedCount = useMemo(
      () => input.pointDegrees.filter((d) => d === 0).length,
      [input],
    );
    const isolatedText =
      look === "boxes" && mode === "flow"
        ? (flow?.blocks[0]?.label ?? null)
        : isolatedCount > 0 &&
            isolatedCount < input.total &&
            props.isolatedLabel !== undefined &&
            (look === "boxes" || input.total < SMALL_GRAPH)
          ? props.isolatedLabel(isolatedCount)
          : null;
    // A label that just appeared is placed on the next frame.
    useEffect(() => {
      if (isolatedText !== null) dirtyRef.current = true;
    }, [isolatedText]);

    // A wheel over a box, a name or a label zooms the graph under it. React
    // listens for wheels passively and cannot stop the page scrolling too, so
    // this listens natively: stacked on a short screen, the page scrolls.
    useEffect(() => {
      const root = rootRef.current;
      if (root === null) return;
      const toCanvas = (e: WheelEvent) => {
        const host = hostRef.current;
        if (host === null || !(e.target instanceof Node)) return;
        // The renderer handles a wheel on its own canvas, the copy sent on included.
        if (host.contains(e.target)) return;
        const canvas = host.querySelector("canvas");
        if (canvas === null) return;
        e.preventDefault();
        canvas.dispatchEvent(new WheelEvent("wheel", e));
      };
      root.addEventListener("wheel", toCanvas, { passive: false });
      return () => root.removeEventListener("wheel", toCanvas);
    }, []);

    /** The pointer moved, so what is under it is what the reader points at again. */
    const pointerMoved = (e: React.PointerEvent) => {
      if (!hoverHeld.current) return;
      hoverHeld.current = false;
      if (look !== "boxes" || !(e.target instanceof Element)) return;
      const id = e.target
        .closest("[data-node-id]")
        ?.getAttribute("data-node-id");
      if (id != null) propsRef.current.onHover(id);
    };

    return (
      <div
        ref={rootRef}
        className="relative h-full w-full overflow-hidden"
        onPointerMove={pointerMoved}
      >
        <div
          ref={hostRef}
          className="absolute inset-0 bg-background"
          aria-hidden="true"
        />
        {look === "boxes" ? (
          <div
            // Its own stacking context: a lit node's z-index orders it among the
            // nodes and never lifts it over the legend or the controls.
            className="pointer-events-none absolute inset-0 isolate"
            style={{ visibility: placed ? "visible" : "hidden" }}
          >
            <svg
              className="pointer-events-none absolute inset-0 h-full w-full"
              aria-hidden="true"
            >
              <defs>
                <marker
                  id="gp-arrow"
                  viewBox="0 0 10 10"
                  refX="8"
                  refY="5"
                  markerWidth="7"
                  markerHeight="7"
                  orient="auto-start-reverse"
                >
                  <path d="M0,1 L9,5 L0,9 z" className="gp-arrow" />
                </marker>
                <marker
                  id="gp-arrow-lit"
                  viewBox="0 0 10 10"
                  refX="8"
                  refY="5"
                  markerWidth="7"
                  markerHeight="7"
                  orient="auto-start-reverse"
                >
                  <path d="M0,1 L9,5 L0,9 z" className="gp-arrow-lit" />
                </marker>
              </defs>
              {edges.map(([a, b], li) => (
                <path
                  // biome-ignore lint/suspicious/noArrayIndexKey: the edge list is fixed for a graph; a pair may repeat
                  key={`${a}-${b}-${li}`}
                  ref={(el) => {
                    edgeRefs.current[li] = el;
                  }}
                  className="gp-edge"
                  data-state="none"
                />
              ))}
            </svg>
            <div
              className="pointer-events-none absolute inset-0"
              aria-hidden="true"
            >
              {input.indexToId.map((id, i) => {
                const f = faces[i];
                return (
                  // biome-ignore lint/a11y/useKeyWithClickEvents: keys reach every box through the graph region's arrow keys
                  // biome-ignore lint/a11y/noStaticElementInteractions: a box is a pointer target inside the one keyboard stop
                  <div
                    key={id}
                    ref={(el) => {
                      boxRefs.current[i] = el;
                    }}
                    data-node-id={id}
                    data-state="none"
                    className={cn(
                      "gp-node pointer-events-auto absolute top-0 left-0 cursor-pointer select-none",
                      mode === "flow" ? "gp-box" : "gp-circle",
                    )}
                    // A circle's size is set each frame, from the zoom.
                    style={{
                      width: mode === "flow" ? BOX_W : undefined,
                      height: mode === "flow" ? BOX_H : undefined,
                      ["--gp-hue" as string]:
                        f.hue === null
                          ? "var(--muted-foreground)"
                          : colors.hue[f.hue],
                    }}
                    onPointerEnter={() => {
                      if (!hoverHeld.current) propsRef.current.onHover(id);
                    }}
                    onPointerLeave={() => propsRef.current.onHover(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      propsRef.current.onPick(id);
                    }}
                  >
                    {mode === "flow" ? (
                      <>
                        <span className="gp-tag">{f.tag}</span>
                        <span className="gp-title">{f.title}</span>
                        {f.flag !== null ? (
                          <span className="gp-flag">{f.flag}</span>
                        ) : null}
                      </>
                    ) : (
                      <>
                        <span className="gp-tag">{f.tag}</span>
                        <span className="gp-under">{f.title}</span>
                      </>
                    )}
                  </div>
                );
              })}
            </div>
            {isolatedText !== null ? (
              <div
                ref={blockLabelRef}
                className="gp-block-label absolute top-0 left-0"
                aria-hidden="true"
              >
                {isolatedText}
              </div>
            ) : null}
          </div>
        ) : (
          <div
            className="pointer-events-none absolute inset-0"
            aria-hidden="true"
          >
            {isolatedText !== null ? (
              <div
                ref={blockLabelRef}
                className="gp-block-label absolute top-0 left-0"
                style={{ display: "none" }}
              >
                {isolatedText}
              </div>
            ) : null}
            {labels.map((l) => (
              <span
                key={l.index}
                className={cn(
                  "gp-label absolute top-0 left-0",
                  l.strong && "gp-label-strong",
                )}
                style={{
                  transform: `translate3d(${l.x}px, ${l.y}px, 0) translate(-50%, 0)`,
                }}
              >
                {l.text}
              </span>
            ))}
          </div>
        )}
      </div>
    );
  },
);
