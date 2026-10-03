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
import {
  type LabelSite,
  pickLabelSites,
  SPACE_SIZE,
  visiblePointIndex,
} from "./toCosmos";
import type { HyllaGraph } from "./toGraphology";

const SETTLE_BUDGET_MS = 6000;
const FIT_PADDING = 0.12;
/** A framed chain fills the view: room only for the names drawn above points. */
const CHAIN_FIT_PADDING = 0.06;
/** The smallest span a framing zooms to, as a share of the whole graph, so one or two points are not blown up. */
const MIN_FIT_SHARE = 0.15;
const LAYOUT_SEED = "hylla-graph";
const COLLISION_STRENGTH = 0.7;
const COLLISION_PADDING = 1;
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

function loadProjection(
  cosmos: Graph,
  input: PlanCosmosInput,
  clusters: readonly (number | undefined)[] | null,
): void {
  cosmos.setPointPositions(input.pointPositions, true);
  if (clusters !== null) cosmos.setPointClusters([...clusters]);
  updateProjection(cosmos, input);
}

function updateProjection(cosmos: Graph, input: PlanCosmosInput): void {
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  cosmos.setLinks(input.links);
  cosmos.setLinkColors(input.linkColors);
  cosmos.setLinkStyles(input.linkStyles);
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
  /** A section index per point while "group by section" is on; read when the layout starts. */
  clusters: readonly (number | undefined)[] | null;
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
      sites.push({
        index,
        degree:
          current.pointDegrees[index] +
          (favouredRef.current.has(id) ? CHAIN_LABEL_BOOST : 0),
        text: current.pointLabels[index] ?? "",
        x,
        y,
        pinned: namedRef.current.has(id),
      });
    }
    setLabels(
      pickLabelSites(sites, labelBudgetRef.current).map((site) => {
        const radius = cosmos.spaceToScreenRadius(
          (cosmos.getPointRadiusByIndex(site.index) ?? 0) / 2,
        );
        // A name near an edge is moved inward so it is never cut off (a phone
        // is narrow); it still sits over its point where there is room.
        const half = labelWidth(site.text) / 2;
        const x = Math.max(half + 2, Math.min(site.x, bounds.width - half - 2));
        const y = site.y - (Number.isFinite(radius) ? radius : 0) - LABEL_OFFSET_PX;
        return {
          index: site.index,
          text: site.text,
          x,
          y: Math.max(LABEL_H + 2, Math.min(y, bounds.height - 2)),
          pinned: site.pinned,
        };
      }),
    );
  }, []);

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
      callbacks.current.onCamera();
      callbacks.current.onReady();
    }
  }, [paintLabels]);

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
        simulationCluster: clustersRef.current === null ? 0 : CLUSTER_STRENGTH,
        enableSimulation: true,
        enableSimulationDuringZoom: false,
        spaceSize: SPACE_SIZE,
        randomSeed: LAYOUT_SEED,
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
          if (labelLoopRef.current === null) paintLabels();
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
  }, [graph, paintLabels, settle]);

  // Colour, size and filter changes keep the live positions.
  useEffect(() => {
    const cosmos = cosmosRef.current;
    if (!cosmos?.isReady || !readyRef.current || readyGeneration === 0) return;
    updateProjection(cosmos, input);
    paintLabels();
  }, [input, readyGeneration, paintLabels]);

  useEffect(() => {
    paintLabels();
  }, [named, favoured, labelAllow, labelBudget, paintLabels]);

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

  useImperativeHandle(
    ref,
    () => ({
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
      },
      fit(ids, insets = {}) {
        const cosmos = cosmosRef.current;
        const host = hostRef.current;
        if (!cosmos?.isReady || !readyRef.current || host === null) return;
        if (ids === null) {
          cosmos.fitView(0, FIT_PADDING);
          return;
        }
        const positions = cosmos.getPointPositions();
        let x0 = Infinity;
        let x1 = -Infinity;
        let y0 = Infinity;
        let y1 = -Infinity;
        for (const id of ids) {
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
        cosmos.fitViewByPointPositions([ex0, ey0, ex1, ey1], 0, CHAIN_FIT_PADDING, false);
      },
    }),
    [],
  );

  return (
    <>
      <div
        ref={hostRef}
        className="absolute inset-0 bg-background"
        data-testid="cosmos-graph"
      />
      <div
        className="pointer-events-none absolute inset-0 z-[5] overflow-hidden"
        aria-hidden="true"
      >
        {labels.map((label) => (
          <span
            key={label.index}
            data-pinned={label.pinned}
            className="absolute max-w-[16rem] -translate-x-1/2 -translate-y-full truncate rounded bg-background/85 px-1 text-xs leading-tight text-foreground data-[pinned=true]:font-semibold data-[pinned=true]:ring-1 data-[pinned=true]:ring-chain"
            style={{ left: label.x, top: label.y }}
          >
            {label.text}
          </span>
        ))}
      </div>
    </>
  );
}
