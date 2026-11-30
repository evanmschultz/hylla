/**
 * Draws a laid-out flow graph: boxes, the edges between them, the shared
 * trunks and the blocks, from the level layout's result.
 *
 * Only what is in view, with a margin, is in the page: a spatial index built
 * once per layout finds it (flowIndex.ts), so a pan or a zoom costs what is
 * in view. Boxes are buttons, positioned in layout units under one camera
 * transform, so their text is the page's own text: it wraps, clamps and stays
 * sharp at every zoom. Edges and trunks are SVG paths under the same
 * transform. Zoomed so far out that more boxes are in view than the page can
 * hold as elements, the view draws them on one canvas instead, as marks.
 *
 * The view state (what is lit, dimmed, selected and pinned) comes in as
 * props, and clicks go out as callbacks: the surface keeps no selection.
 * Nothing happens when a pointer passes over anything. A change of view is a
 * jump, never an animation.
 */
import "./flow.css";

import {
  type CSSProperties,
  type ReactElement,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  canvasResolver,
  type FlowTone,
  flowThemeSignature,
  flowThemeVars,
  rootColorMode,
} from "./flowColors";
import {
  buildFlowIndex,
  edgeRun,
  type FlowIndex,
  type FlowLayout,
  queryVisible,
  type Visible,
} from "./flowIndex";
import {
  type Camera,
  contains,
  fitCamera,
  type Rect,
  visibleRect,
  type ZoomBand,
  zoomAround,
  zoomBand,
  zoomLimits,
} from "./flowView";
import { curvePieces, EdgeRoute } from "./layout/levelLayout";

export type { FlowTone } from "./flowColors";

/** What one box says, by the layout's node index. */
export interface FlowNodeContent {
  readonly id: string;
  readonly title: string;
  /** A short kind mark, drawn as a chip before the title. */
  readonly mark?: string;
  /** The kind's colour: one of the theme's terminal hues. */
  readonly tone?: FlowTone;
  /** A second line, shown only when the whole box is readable. */
  readonly detail?: string;
}

/** One edge, by the layout's edge index. A wait edge is drawn in its own style. */
export interface FlowEdgeContent {
  readonly id: string;
  readonly kind: "level" | "wait";
}

export interface FlowSurfaceProps {
  readonly layout: FlowLayout;
  /** Box sizes by node index, as given to the layout. */
  readonly boxWidth: ArrayLike<number>;
  readonly boxHeight: ArrayLike<number>;
  readonly nodes: readonly FlowNodeContent[];
  readonly edges: readonly FlowEdgeContent[];
  /** Each block's header text, by block index; none when left out. */
  readonly blockHeaders?: readonly string[];
  /** The boxes lit, by id; null when nothing is. */
  readonly lit?: ReadonlySet<string> | null;
  /** The edges lit, by id. */
  readonly litEdges?: ReadonlySet<string> | null;
  /** Dim what is not lit. */
  readonly dimmed?: boolean;
  readonly selected?: string | null;
  readonly pinned?: string | null;
  readonly onNodeClick: (id: string) => void;
  readonly onNodeDoubleClick: (id: string) => void;
  readonly onBackgroundClick: () => void;
  /** The surface's accessible name. */
  readonly label: string;
}

/** Room round the drawing when it is fitted, in screen px. */
const FIT_PAD = 32;
/** The view's margin: what is rendered reaches this share of the view past each side. */
const MARGIN = 0.5;
/** A rendered window more than this many times the margined view's area is made again. */
const WINDOW_SLACK = 4;
/** Past this many boxes or runs in the window, the view draws on a canvas. */
const DOM_NODE_LIMIT = 1500;
const DOM_RUN_LIMIT = 4000;
/** How far a pointer moves before a press becomes a pan, in screen px. */
const DRAG_SLOP_PX = 4;
/** One arrow key's pan, in screen px. */
const KEY_PAN_PX = 80;
const KEY_ZOOM = 1.25;
/** A wheel's line, in px, for a wheel that counts in lines. */
const WHEEL_LINE_PX = 16;
/** An arrowhead's length, in layout px. */
const ARROW = 9;

const NO_VISIBLE: Visible = { nodes: [], edges: [], trunks: [], blocks: [] };

interface ViewState {
  readonly cam: Camera;
  /** The part of the layout rendered now. */
  readonly win: Rect;
}

const area = (r: Rect) => Math.max(0, r.x1 - r.x0) * Math.max(0, r.y1 - r.y0);

/** The window for a camera: kept while it still holds the view and is not far bigger. */
function nextWindow(old: Rect | null, cam: Camera, w: number, h: number): Rect {
  const view = visibleRect(cam, w, h, 0);
  if (
    old !== null &&
    contains(old, view) &&
    area(old) <= WINDOW_SLACK * area(visibleRect(cam, w, h, MARGIN))
  ) {
    return old;
  }
  return visibleRect(cam, w, h, MARGIN);
}

const round = (v: number) => Math.round(v * 10) / 10;

/** An SVG path through a run of points, its gap steps as S curves. */
function runPath(
  points: ArrayLike<number>,
  from: number,
  to: number,
  layout: FlowLayout,
): string {
  const pieces = curvePieces(
    points,
    from,
    to,
    layout.direction,
    layout.bend.control,
  );
  if (pieces.length === 0) return "";
  let d = `M${round(pieces[0])} ${round(pieces[1])}`;
  for (let p = 0; p < pieces.length; p += 8) {
    d += `C${round(pieces[p + 2])} ${round(pieces[p + 3])} ${round(pieces[p + 4])} ${round(pieces[p + 5])} ${round(pieces[p + 6])} ${round(pieces[p + 7])}`;
  }
  return d;
}

/** Keeps the theme's computed colours current while the surface is open. */
function useThemeVars(): { vars: Record<string, string>; version: number } {
  const [state, setState] = useState({
    vars: {} as Record<string, string>,
    version: 0,
  });
  useEffect(() => {
    const root = document.documentElement;
    let last: string | null = null;
    const update = () => {
      const style = window.getComputedStyle(root);
      const read = (name: string) => style.getPropertyValue(name).trim();
      const mode = rootColorMode(root);
      const signature = flowThemeSignature(read, mode);
      if (signature === last) return;
      last = signature;
      const vars = flowThemeVars(read, mode, canvasResolver() ?? undefined);
      setState((s) => ({ vars, version: s.version + 1 }));
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(root, {
      attributes: true,
      attributeFilter: ["style", "class"],
    });
    const scheme = window.matchMedia?.("(prefers-color-scheme: dark)");
    scheme?.addEventListener("change", update);
    return () => {
      observer.disconnect();
      scheme?.removeEventListener("change", update);
    };
  }, []);
  return state;
}

/** The colours the canvas draws with, read from the surface's own style. */
interface CanvasColors {
  readonly line: string;
  readonly lit: string;
  readonly wait: string;
  readonly box: string;
  readonly tone: Readonly<Record<string, string>>;
}

function readCanvasColors(host: HTMLElement): CanvasColors {
  const style = window.getComputedStyle(host);
  const read = (name: string, behind: string) =>
    style.getPropertyValue(name).trim() ||
    style.getPropertyValue(behind).trim();
  const tone: Record<string, string> = {};
  for (const hue of ["blue", "magenta", "yellow", "green", "cyan", "red"]) {
    tone[hue] = read(`--flow-tone-${hue}`, `--terminal-ansi-${hue}`);
  }
  return {
    line: read("--muted-foreground", "--foreground"),
    lit: read("--primary", "--foreground"),
    wait: read("--flow-wait", "--terminal-ansi-yellow"),
    box: read("--muted-foreground", "--foreground"),
    tone,
  };
}

export function FlowSurface({
  layout,
  boxWidth,
  boxHeight,
  nodes,
  edges,
  blockHeaders,
  lit = null,
  litEdges = null,
  dimmed = false,
  selected = null,
  pinned = null,
  onNodeClick,
  onNodeDoubleClick,
  onBackgroundClick,
  label,
}: FlowSurfaceProps): ReactElement {
  const hostRef = useRef<HTMLElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const markerId = useId().replace(/[^a-zA-Z0-9]/g, "");
  const helpId = `flow-help-${markerId}`;
  const theme = useThemeVars();

  const index: FlowIndex = useMemo(
    () => buildFlowIndex(layout, boxWidth, boxHeight),
    [layout, boxWidth, boxHeight],
  );
  const heights = useMemo(() => {
    let lo = Number.POSITIVE_INFINITY;
    let hi = 0;
    for (let i = 0; i < layout.x.length; i += 1) {
      lo = Math.min(lo, boxHeight[i]);
      hi = Math.max(hi, boxHeight[i]);
    }
    return { lo: Number.isFinite(lo) ? lo : 0, hi };
  }, [layout, boxHeight]);
  const edgeIndex = useMemo(() => {
    const map = new Map<string, number>();
    edges.forEach((e, k) => {
      map.set(e.id, k);
    });
    return map;
  }, [edges]);

  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const sizeRef = useRef(size);
  sizeRef.current = size;
  const [view, setView] = useState<ViewState | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;
  const fitRef = useRef<{ index: FlowIndex; k: number } | null>(null);

  useLayoutEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const measure = (w: number, h: number) =>
      setSize((s) => (s !== null && s.w === w && s.h === h ? s : { w, h }));
    measure(host.clientWidth, host.clientHeight);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (box) measure(box.width, box.height);
    });
    observer.observe(host);
    return () => observer.disconnect();
  }, []);

  const fitView = useCallback(() => {
    const s = sizeRef.current;
    if (s === null || s.w === 0 || s.h === 0) return;
    const cam = fitCamera(layout.width, layout.height, s.w, s.h, FIT_PAD);
    fitRef.current = { index, k: cam.k };
    setView({ cam, win: nextWindow(null, cam, s.w, s.h) });
  }, [index, layout]);

  // A new layout opens fitted, before the first paint.
  useLayoutEffect(() => {
    if (size === null || size.w === 0 || size.h === 0) return;
    if (fitRef.current?.index === index) {
      setView((v) =>
        v === null
          ? v
          : { cam: v.cam, win: nextWindow(v.win, v.cam, size.w, size.h) },
      );
      return;
    }
    fitView();
  }, [index, size, fitView]);

  const limits = zoomLimits(fitRef.current?.k ?? 1);
  const move = useCallback((next: (cam: Camera) => Camera) => {
    const s = sizeRef.current;
    if (s === null) return;
    setView((v) => {
      if (v === null) return v;
      const cam = next(v.cam);
      return { cam, win: nextWindow(v.win, cam, s.w, s.h) };
    });
  }, []);
  const limitsRef = useRef(limits);
  limitsRef.current = limits;
  const zoomBy = useCallback(
    (factor: number, sx?: number, sy?: number) => {
      const s = sizeRef.current;
      if (s === null) return;
      move((cam) =>
        zoomAround(
          cam,
          factor,
          sx ?? s.w / 2,
          sy ?? s.h / 2,
          limitsRef.current,
        ),
      );
    },
    [move],
  );

  // The wheel: two fingers pan, a pinch (ctrl with the wheel) zooms about the
  // pointer. Attached by hand so it can stop the page from scrolling.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? WHEEL_LINE_PX : 1;
      if (e.ctrlKey || e.metaKey) {
        const box = host.getBoundingClientRect();
        zoomBy(
          Math.exp(-e.deltaY * unit * 0.01),
          e.clientX - box.left,
          e.clientY - box.top,
        );
      } else {
        move((cam) => ({
          ...cam,
          x: cam.x - e.deltaX * unit,
          y: cam.y - e.deltaY * unit,
        }));
      }
    };
    host.addEventListener("wheel", onWheel, { passive: false });
    return () => host.removeEventListener("wheel", onWheel);
  }, [move, zoomBy]);

  const win = view?.win ?? null;
  const visible = useMemo(
    () => (win === null ? NO_VISIBLE : queryVisible(index, win)),
    [index, win],
  );
  const overview =
    visible.nodes.length > DOM_NODE_LIMIT ||
    visible.edges.length + visible.trunks.length > DOM_RUN_LIMIT;

  const k = view?.cam.k ?? 1;
  // Every box draws the same at any k inside one band, so the boxes are
  // drawn again on a zoom only when a band changes; when the tallest and the
  // shortest box differ in band, on every zoom.
  const bandLo = zoomBand(k, heights.lo);
  const bandKey = bandLo === zoomBand(k, heights.hi) ? bandLo : k;
  const [focused, setFocused] = useState<number | null>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: bandKey stands for k, see above.
  const content = useMemo(() => {
    if (win === null || overview) return null;
    const shown = lit !== null && dimmed;
    const litTrunk = new Set<number>();
    if (litEdges !== null) {
      for (const id of litEdges) {
        const e = edgeIndex.get(id);
        if (e !== undefined && layout.trunkOf[e] >= 0)
          litTrunk.add(layout.trunkOf[e]);
      }
    }
    const lines: {
      key: string;
      d: string;
      cls: string;
      on: boolean;
      dim: boolean;
      arrow: string | null;
    }[] = [];
    for (const t of visible.trunks) {
      const on = litTrunk.has(t);
      lines.push({
        key: `t${t}`,
        d: runPath(
          layout.trunkPoints,
          layout.trunkStart[t],
          layout.trunkStart[t + 1],
          layout,
        ),
        cls: "flow-line flow-trunk",
        on,
        dim: shown && !on,
        arrow: null,
      });
    }
    for (const e of visible.edges) {
      const run = edgeRun(layout, e);
      if (run === null) continue;
      const route = layout.route[e];
      const wait = route === EdgeRoute.wait || edges[e]?.kind === "wait";
      const on = litEdges?.has(edges[e]?.id ?? "") ?? false;
      let cls = "flow-line";
      if (wait) cls += " flow-line--wait";
      if (route === EdgeRoute.reversed) cls += " flow-line--reversed";
      lines.push({
        key: `e${e}`,
        d: runPath(layout.points, run[0], run[1], layout),
        cls,
        on,
        dim: shown && !on,
        arrow: wait ? "wait" : on ? "lit" : "rest",
      });
    }
    // Lit lines last, so they sit on top.
    lines.sort((a, b) => Number(a.on) - Number(b.on));

    const ids =
      visible.nodes.includes(focused ?? -1) ||
      focused === null ||
      focused >= nodes.length
        ? visible.nodes
        : [...visible.nodes, focused];
    const boxes = ids.map((i) => {
      const node = nodes[i];
      if (node === undefined) return null;
      const band: ZoomBand = zoomBand(k, boxHeight[i]);
      const on = lit?.has(node.id) ?? false;
      return (
        <button
          type="button"
          key={node.id}
          className="flow-box"
          data-flow-node={i}
          data-band={band}
          data-tone={node.tone}
          data-lit={on && lit !== null ? "" : undefined}
          data-dim={shown && !on ? "" : undefined}
          data-selected={selected === node.id ? "" : undefined}
          data-pinned={pinned === node.id ? "" : undefined}
          aria-label={node.title}
          style={{
            left: layout.x[i],
            top: layout.y[i],
            width: boxWidth[i],
            height: boxHeight[i],
          }}
        >
          {band === "full" && node.mark !== undefined && (
            <span className="flow-box-mark" aria-hidden="true">
              {node.mark}
            </span>
          )}
          {band !== "mark" && (
            <span className="flow-box-text" aria-hidden="true">
              <span className="flow-box-title">{node.title}</span>
              {band === "full" && node.detail !== undefined && (
                <span className="flow-box-detail">{node.detail}</span>
              )}
            </span>
          )}
        </button>
      );
    });

    const headers =
      blockHeaders === undefined || layout.blockHeader.length === 0
        ? []
        : visible.blocks.map((b) =>
            blockHeaders[b] === undefined ? null : (
              <div
                key={`h${b}`}
                className="flow-block-header"
                style={{
                  left: layout.blockHeader[4 * b],
                  top: layout.blockHeader[4 * b + 1],
                  width: layout.blockHeader[4 * b + 2],
                  height: layout.blockHeader[4 * b + 3],
                }}
              >
                <span>{blockHeaders[b]}</span>
              </div>
            ),
          );

    const w = win.x1 - win.x0;
    const h = win.y1 - win.y0;
    return (
      <>
        <svg
          className="flow-edges"
          aria-hidden="true"
          style={{ left: win.x0, top: win.y0, width: w, height: h }}
          viewBox={`${win.x0} ${win.y0} ${w} ${h}`}
        >
          <defs>
            {(["rest", "lit", "wait"] as const).map((kind) => (
              <marker
                key={kind}
                id={`${markerId}-${kind}`}
                viewBox="0 0 10 10"
                refX={9}
                refY={5}
                markerUnits="userSpaceOnUse"
                markerWidth={ARROW}
                markerHeight={ARROW}
                orient="auto"
              >
                <path
                  className={
                    kind === "rest"
                      ? "flow-arrow"
                      : `flow-arrow flow-arrow--${kind}`
                  }
                  d="M0,1 L10,5 L0,9 z"
                />
              </marker>
            ))}
          </defs>
          {blockHeaders !== undefined &&
            visible.blocks.map((b) => (
              <rect
                key={`b${b}`}
                className="flow-block"
                x={layout.blockBox[4 * b] - 8}
                y={layout.blockBox[4 * b + 1] - 8}
                width={layout.blockBox[4 * b + 2] + 16}
                height={layout.blockBox[4 * b + 3] + 16}
                rx={12}
              />
            ))}
          {lines.map((line) => (
            <path
              key={line.key}
              className={line.cls}
              d={line.d}
              data-lit={line.on ? "" : undefined}
              data-dim={line.dim ? "" : undefined}
              markerEnd={
                line.arrow === null || line.dim
                  ? undefined
                  : `url(#${markerId}-${line.arrow})`
              }
            />
          ))}
        </svg>
        {headers}
        {boxes}
      </>
    );
  }, [
    win,
    overview,
    bandKey,
    visible,
    layout,
    nodes,
    edges,
    edgeIndex,
    blockHeaders,
    lit,
    litEdges,
    dimmed,
    selected,
    pinned,
    focused,
    boxWidth,
    boxHeight,
    markerId,
  ]);

  // The canvas, when zoomed far out: boxes as marks, lines as polylines.
  // biome-ignore lint/correctness/useExhaustiveDependencies: theme.version: the colours are read from the surface's style, which a theme change moves.
  useEffect(() => {
    const canvas = canvasRef.current;
    const host = hostRef.current;
    if (
      !overview ||
      canvas === null ||
      host === null ||
      view === null ||
      size === null
    )
      return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const colors = readCanvasColors(host);
    const dpr = window.devicePixelRatio || 1;
    const pw = Math.round(size.w * dpr);
    const ph = Math.round(size.h * dpr);
    if (canvas.width !== pw) canvas.width = pw;
    if (canvas.height !== ph) canvas.height = ph;
    const { cam } = view;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, pw, ph);
    ctx.setTransform(dpr * cam.k, 0, 0, dpr * cam.k, dpr * cam.x, dpr * cam.y);
    const now = queryVisible(index, visibleRect(cam, size.w, size.h, 0));
    const shown = lit !== null && dimmed;
    const polyline = (pts: ArrayLike<number>, from: number, to: number) => {
      ctx.moveTo(pts[2 * from], pts[2 * from + 1]);
      for (let p = from + 1; p < to; p += 1)
        ctx.lineTo(pts[2 * p], pts[2 * p + 1]);
    };
    const stroke = (
      color: string,
      alpha: number,
      width: number,
      dash: number[],
      pick: (e: number) => boolean,
      trunks: boolean,
    ) => {
      ctx.beginPath();
      for (const e of now.edges) {
        if (!pick(e)) continue;
        const run = edgeRun(layout, e);
        if (run !== null) polyline(layout.points, run[0], run[1]);
      }
      if (trunks) {
        for (const t of now.trunks)
          polyline(
            layout.trunkPoints,
            layout.trunkStart[t],
            layout.trunkStart[t + 1],
          );
      }
      ctx.strokeStyle = color;
      ctx.globalAlpha = alpha;
      ctx.lineWidth = width / cam.k;
      ctx.setLineDash(dash.map((d) => d / cam.k));
      ctx.stroke();
    };
    const isWait = (e: number) =>
      layout.route[e] === EdgeRoute.wait || edges[e]?.kind === "wait";
    const isLit = (e: number) => litEdges?.has(edges[e]?.id ?? "") ?? false;
    stroke(
      colors.line,
      shown ? 0.14 : 0.5,
      1,
      [],
      (e) => !isWait(e) && !isLit(e),
      true,
    );
    stroke(
      colors.wait,
      shown ? 0.3 : 1,
      1.5,
      [2, 4],
      (e) => isWait(e) && !isLit(e),
      false,
    );
    stroke(colors.lit, 1, 2, [], isLit, false);
    ctx.setLineDash([]);
    for (const i of now.nodes) {
      const node = nodes[i];
      const on = node !== undefined && (lit?.has(node.id) ?? false);
      ctx.globalAlpha = shown && !on ? 0.25 : 1;
      ctx.fillStyle =
        on && lit !== null
          ? colors.lit
          : (node?.tone && colors.tone[node.tone]) || colors.box;
      ctx.fillRect(layout.x[i], layout.y[i], boxWidth[i], boxHeight[i]);
    }
    ctx.globalAlpha = 1;
  }, [
    overview,
    view,
    size,
    index,
    layout,
    nodes,
    edges,
    lit,
    litEdges,
    dimmed,
    boxWidth,
    boxHeight,
    theme.version,
  ]);

  // Presses: a press that moves past the slop is a pan, and its click is
  // dropped; two pointers pinch.
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const drag = useRef<{
    x: number;
    y: number;
    cam: Camera;
    moved: boolean;
  } | null>(null);
  const pinch = useRef<{
    dist: number;
    cam: Camera;
    cx: number;
    cy: number;
  } | null>(null);

  const nodeAt = (
    target: EventTarget | null,
    clientX: number,
    clientY: number,
  ): string | null => {
    const el =
      target instanceof Element ? target.closest("[data-flow-node]") : null;
    if (el !== null)
      return nodes[Number(el.getAttribute("data-flow-node"))]?.id ?? null;
    const host = hostRef.current;
    const v = viewRef.current;
    if (!overview || host === null || v === null) return null;
    const box = host.getBoundingClientRect();
    const lx = (clientX - box.left - v.cam.x) / v.cam.k;
    const ly = (clientY - box.top - v.cam.y) / v.cam.k;
    const r = 2 / v.cam.k;
    const hit = queryVisible(index, {
      x0: lx - r,
      y0: ly - r,
      x1: lx + r,
      y1: ly + r,
    });
    return hit.nodes.length > 0 ? (nodes[hit.nodes[0]]?.id ?? null) : null;
  };

  const endPointer = (e: React.PointerEvent) => {
    pointers.current.delete(e.pointerId);
    if (pointers.current.size < 2) pinch.current = null;
  };

  const style = {
    ...theme.vars,
  } as CSSProperties;

  return (
    <section
      ref={hostRef}
      className="flow-surface"
      aria-label={label}
      aria-describedby={helpId}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the surface takes the keys that pan and zoom it.
      tabIndex={0}
      style={style}
      onFocus={(e) => {
        const el = e.target.closest("[data-flow-node]");
        setFocused(
          el === null ? null : Number(el.getAttribute("data-flow-node")),
        );
      }}
      onKeyDown={(e) => {
        const step = KEY_PAN_PX;
        const pan = (dx: number, dy: number) =>
          move((cam) => ({ ...cam, x: cam.x + dx, y: cam.y + dy }));
        switch (e.key) {
          case "ArrowLeft":
            pan(step, 0);
            break;
          case "ArrowRight":
            pan(-step, 0);
            break;
          case "ArrowUp":
            pan(0, step);
            break;
          case "ArrowDown":
            pan(0, -step);
            break;
          case "+":
          case "=":
            zoomBy(KEY_ZOOM);
            break;
          case "-":
          case "_":
            zoomBy(1 / KEY_ZOOM);
            break;
          case "0":
            fitView();
            break;
          default:
            return;
        }
        e.preventDefault();
      }}
      onPointerDown={(e) => {
        if (e.pointerType === "mouse" && e.button !== 0) return;
        const v = viewRef.current;
        if (v === null) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (pointers.current.size === 2) {
          const [a, b] = [...pointers.current.values()];
          const box = e.currentTarget.getBoundingClientRect();
          pinch.current = {
            dist: Math.hypot(a.x - b.x, a.y - b.y),
            cam: v.cam,
            cx: (a.x + b.x) / 2 - box.left,
            cy: (a.y + b.y) / 2 - box.top,
          };
          if (drag.current !== null) drag.current.moved = true;
          return;
        }
        drag.current = { x: e.clientX, y: e.clientY, cam: v.cam, moved: false };
      }}
      onPointerMove={(e) => {
        if (!pointers.current.has(e.pointerId)) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pz = pinch.current;
        if (pz !== null && pointers.current.size >= 2) {
          const [a, b] = [...pointers.current.values()];
          const factor =
            Math.hypot(a.x - b.x, a.y - b.y) / Math.max(1, pz.dist);
          move(() =>
            zoomAround(pz.cam, factor, pz.cx, pz.cy, limitsRef.current),
          );
          return;
        }
        const d = drag.current;
        if (d === null) return;
        const dx = e.clientX - d.x;
        const dy = e.clientY - d.y;
        if (!d.moved) {
          if (Math.hypot(dx, dy) < DRAG_SLOP_PX) return;
          d.moved = true;
          e.currentTarget.setPointerCapture?.(e.pointerId);
        }
        move(() => ({ ...d.cam, x: d.cam.x + dx, y: d.cam.y + dy }));
      }}
      onPointerUp={endPointer}
      onPointerCancel={endPointer}
      onClick={(e) => {
        const moved = drag.current?.moved ?? false;
        drag.current = null;
        if (moved) return;
        const id = nodeAt(e.target, e.clientX, e.clientY);
        if (id !== null) onNodeClick(id);
        else onBackgroundClick();
      }}
      onDoubleClick={(e) => {
        const id = nodeAt(e.target, e.clientX, e.clientY);
        if (id !== null) onNodeDoubleClick(id);
      }}
    >
      <p id={helpId} className="sr-only">
        Arrow keys pan, plus and minus zoom, and 0 fits the whole flow.
        {overview ? " Zoomed far out: zoom in to reach the boxes." : ""}
      </p>
      {overview ? (
        <canvas ref={canvasRef} className="flow-overview" />
      ) : (
        view !== null && (
          <div
            className="flow-world"
            style={
              {
                transform: `translate(${view.cam.x}px, ${view.cam.y}px) scale(${view.cam.k})`,
                "--flow-k": view.cam.k,
              } as CSSProperties
            }
          >
            {content}
          </div>
        )
      )}
    </section>
  );
}
