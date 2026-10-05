/**
 * One cosmos.gl renderer for both prototype tabs.
 *
 * cosmos.gl owns the camera, the force layout and, for the code graph, every
 * point and line. It draws no text, so a small graph ("boxes") is drawn as DOM
 * boxes and SVG lines placed over the canvas from cosmos.gl's own positions
 * each frame; a large graph ("dots") is drawn by cosmos.gl with a few names
 * placed over it.
 */

import {
  LABEL_BUDGET,
  type LabelSite,
  pickLabelSites,
  SPACE_SIZE,
  toCosmos,
} from "@/features/graph/toCosmos";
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
  leaderRect,
  type NameSite,
  type NameSpot,
  nameRectAt,
  overlaps,
  pickNames,
  type Rect,
} from "./placement";
import { roomForNames } from "./separate";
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
  /** Moves the camera to show these nodes, and only these, filling the view. */
  frame(ids: readonly string[]): void;
  /** Pans so the node is on screen, keeping the zoom. */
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
    const baseLinkColors = useRef<Float32Array | null>(null);
    const placedRef = useRef(false);
    const [placed, setPlaced] = useState(false);
    const propsRef = useRef(props);
    propsRef.current = props;
    const [ready, setReady] = useState(false);
    const [labels, setLabels] = useState<
      { index: number; text: string; x: number; y: number; strong: boolean }[]
    >([]);

    const input = useMemo(() => toCosmos(graph), [graph]);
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
    // biome-ignore lint/correctness/useExhaustiveDependencies: a new graph needs a new renderer
    useEffect(() => {
      const host = hostRef.current;
      if (host === null) return;
      let alive = true;
      const p = propsRef.current;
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
        pointGreyoutOpacity: 0.1,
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
        simulationGravity: 0.12,
        simulationRepulsion: look === "dots" ? 1.3 : 1,
        simulationLinkSpring: look === "dots" ? 0.9 : 1,
        simulationLinkDistance: 10,
        simulationFriction: 0.86,
        simulationDecay: look === "dots" ? 5000 : 3000,
        simulationCluster: look === "dots" ? 0.6 : 0,
        simulationCollision: look === "dots" ? 1 : 0,
        simulationCollisionPadding: 0.5,
        onZoom: (_e, userDriven) => {
          if (userDriven) fittedRef.current = false;
          dirtyRef.current = true;
          propsRef.current.onCamera();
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
          if (look !== "dots") return;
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
          cosmos.fitView(MOVE_MS, FIT_PADDING);
        }
        fittedRef.current = true;
        dirtyRef.current = true;
        propsRef.current.onLayout?.(false);
      }
      settleRef.current = settle;

      void cosmos.ready.then(() => {
        if (!alive) return;
        const a = cosmos.spaceToScreenPosition([0, 0]);
        const b = cosmos.spaceToScreenPosition([0, 100]);
        // Layout y grows downward; flip it when the space's y grows upward.
        flipRef.current = b[1] < a[1] ? -1 : 1;
        const now = inputRef.current;
        cosmos.setPointPositions(now.pointPositions, true);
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
            cosmos.setPointPositions(inputRef.current.pointPositions, true);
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
      let refit = 0;
      const resized = new ResizeObserver(() => {
        if (look !== "boxes") return;
        window.cancelAnimationFrame(refit);
        refit = window.requestAnimationFrame(() => {
          refit = window.requestAnimationFrame(() => {
            if (
              !cosmos.isReady ||
              !fittedRef.current ||
              !placedRef.current ||
              settleTimer.current !== null
            )
              return;
            cosmos.fitViewByPointPositions(
              Array.from(cosmos.getPointPositions()),
              MOVE_MS,
              FIT_PADDING,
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
              : 3 + Math.min(Math.sqrt(input.pointDegrees[i]) * 1.6, 14);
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
        cosmos.fitViewByPointPositions(Array.from(pos), move, FIT_PADDING);
        fittedRef.current = true;
        dirtyRef.current = true;
        propsRef.current.onLayout?.(false);
        return;
      }
      cosmos.setConfigPartial({ enableSimulation: true });
      cosmos.unpause();
      cosmos.start(1);
      setPlaced(true);
      propsRef.current.onLayout?.(true);
      settleTimer.current = window.setTimeout(settle, SETTLE_BUDGET_MS);
    }, [ready, mode, flow, input]);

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
        const k = cosmos.spaceToScreenRadius(1);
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
        placeBlockLabel(scr, p.mode === "flow" ? (BOX_H / 2) * k : d / 2);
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
      const members = p.lit?.members ?? null;
      const strong = new Set<number>();
      for (const id of [p.pinned, p.cursor]) {
        const i = id === null ? undefined : input.idToIndex.get(id);
        if (i !== undefined) strong.add(i);
      }
      const sites: LabelSite[] = [];
      for (let i = 0; i < input.total; i += 1) {
        const id = input.indexToId[i];
        const inChain = members?.has(id) ?? false;
        if (members !== null && !inChain && !strong.has(i)) continue;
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
        // Only the focus outranks the no-overlap rule; the rest of a lit chain
        // competes for room like any other name.
        sites.push({
          index: i,
          degree: input.pointDegrees[i],
          text: input.pointLabels[i] ?? "",
          x,
          y,
          pinned: strong.has(i),
        });
      }
      setLabels(
        pickLabelSites(sites, members === null ? undefined : LIT_LABELS).map(
          (s) => {
            const r = cosmos.spaceToScreenRadius(
              (cosmos.getPointRadiusByIndex(s.index) ?? 0) / 2,
            );
            return {
              index: s.index,
              text: s.text,
              x: s.x,
              y: s.y + (Number.isFinite(r) ? r : 0) + 4,
              strong: strong.has(s.index),
            };
          },
        ),
      );
    };
    /**
     * Only names that sit on no other name, and on no circle that is drawn
     * strong, are written: what the reader points at, has the cursor on or
     * pinned first, on whichever side of its circle is clear (or a little
     * further out, joined to its circle by a leader line), then the best
     * connected. While a chain is lit only its members compete; otherwise every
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
      const pick = pickNames(
        sites,
        avoid,
        lit === null ? LABEL_BUDGET : LIT_LABELS,
        remPx,
        host === null
          ? undefined
          : {
              left: 0,
              top: 0,
              right: host.clientWidth,
              bottom: host.clientHeight,
            },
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

    /** The block of nodes linked to nothing gets its name above it, in both views. */
    const placeBlockLabel = (scr: [number, number][], r: number) => {
      const el = blockLabelRef.current;
      if (el === null) return;
      const p = propsRef.current;
      let at: [number, number] | null = null;
      if (p.mode === "flow") {
        const b = p.flow?.blocks[0];
        if (b !== undefined) {
          const cosmos = cosmosRef.current;
          const o = flowOrigin.current;
          const s = cosmos?.spaceToScreenPosition([
            o.x + b.x,
            o.y + flipRef.current * b.y,
          ]);
          if (s) at = [s[0], s[1] - 8];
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
        el.style.transform = `translate3d(${at[0]}px, ${at[1]}px, 0) translate(0, -100%)`;
    };

    const paintRef = useRef(paint);
    paintRef.current = paint;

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
          const k = cosmos.spaceToScreenRadius(1);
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
          const k = cosmos.spaceToScreenRadius(1);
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
        frame(ids) {
          const cosmos = cosmosRef.current;
          if (cosmos === null || !cosmos.isReady) return;
          // A context node (an unresolved name) can sit far off; framing it
          // would shrink the chain the camera came to show.
          const at = ids
            .map((id) => input.idToIndex.get(id))
            .filter(
              (i): i is number => i !== undefined && faces[i].hue !== null,
            );
          if (at.length === 0) return;
          fittedRef.current = false;
          cosmos.fitViewByPointIndices(at, MOVE_MS, 0.25);
        },
        reveal(id) {
          const cosmos = cosmosRef.current;
          const host = hostRef.current;
          const i = input.idToIndex.get(id);
          if (cosmos === null || host === null || i === undefined) return;
          const pos = cosmos.getPointPositions();
          const [x, y] = cosmos.spaceToScreenPosition([
            pos[i * 2],
            pos[i * 2 + 1],
          ]);
          const b = host.getBoundingClientRect();
          const margin = 80;
          if (
            x > margin &&
            y > margin &&
            x < b.width - margin &&
            y < b.height - margin
          )
            return;
          fittedRef.current = false;
          cosmos.zoomToPointByIndex(i, 400, cosmos.getZoomLevel(), true);
        },
        fit() {
          const cosmos = cosmosRef.current;
          if (cosmos === null) return;
          cosmos.fitView(MOVE_MS, FIT_PADDING);
          fittedRef.current = true;
        },
      }),
      [input, look, mode, faces],
    );

    const isolatedCount = useMemo(
      () => input.pointDegrees.filter((d) => d === 0).length,
      [input],
    );
    const isolatedText =
      look !== "boxes"
        ? null
        : mode === "flow"
          ? (flow?.blocks[0]?.label ?? null)
          : isolatedCount > 0 && props.isolatedLabel !== undefined
            ? props.isolatedLabel(isolatedCount)
            : null;
    // A label that just appeared is placed on the next frame.
    useEffect(() => {
      if (isolatedText !== null) dirtyRef.current = true;
    }, [isolatedText]);

    const wheelToCanvas = (e: React.WheelEvent) => {
      const canvas = hostRef.current?.querySelector("canvas");
      if (!canvas) return;
      canvas.dispatchEvent(new WheelEvent("wheel", e.nativeEvent));
    };

    return (
      <div ref={rootRef} className="relative h-full w-full overflow-hidden">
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
                    onPointerEnter={() => propsRef.current.onHover(id)}
                    onPointerLeave={() => propsRef.current.onHover(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      propsRef.current.onPick(id);
                    }}
                    onWheel={wheelToCanvas}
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
