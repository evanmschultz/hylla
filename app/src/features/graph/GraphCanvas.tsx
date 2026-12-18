/**
 * Imperative cosmos.gl renderer for the graph window.
 *
 * The graphology model remains the semantic authority; {@link toCosmos} projects
 * it into the stable index-keyed typed arrays consumed by cosmos.gl. This
 * component owns exactly one renderer and destroys it on every cleanup, including
 * React StrictMode's throwaway mount.
 */

import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { Kbd } from "@/components/ui/kbd";
import { hoverTakesEsc } from "@/features/flow/flowHover";
import { HoverBox } from "@/features/flow/HoverBox";
import type { GraphExclusions } from "@/lib/hylla";
import { type GraphReadTiming, graphMark } from "@/lib/hylla/compactGraph";
import { Graph, type GraphConfig } from "@cosmos.gl/graph";
import { luma } from "@luma.gl/core";
import { webgl2Adapter } from "@luma.gl/webgl";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ConceptPane } from "./ConceptPane";
import {
  chainBuildTime,
  chainIndexOf,
  dependencyLevels,
  drawnChainMembers,
  edgeLit,
  walkChain,
} from "./chain";
import {
  barBoxId,
  type GraphLayout,
  InHost,
  inFrameView,
  rootRemPx,
  useGraphBar,
  useGraphDrawn,
  useGraphHosts,
  useGraphLayout,
} from "./graphLayout";
import { isPinnedLabel } from "./labelPin";
import {
  createMapHover,
  type MapHoverPoint,
  mapHoverPlace,
  mapHoverWords,
  moveFromOver,
  type Rect,
} from "./mapHover";
import { motionMs } from "./motion";
import { pointerReachesHost } from "./pointerReach";
import {
  graphRendererConfig,
  linkFade,
  linksDuringGesture,
  sizeDependentForces,
} from "./rendererConfig";
import { SearchPane } from "./SearchPane";
import {
  aimedBox,
  type CameraPlaced,
  clickBackground,
  clickNode,
  edgePoints,
  FREE_MARGIN_REM,
  type FrameView,
  fitAllZoom,
  fitFrame,
  fitPadding,
  fitTarget,
  focusTarget,
  frameKey,
  type GraphKey,
  isComposingKey,
  labelSideMarginPx,
  type NearName,
  type PinReach,
  pickAfterSelect,
  pickShift,
  pickZoom,
  pickZoomFloor,
  pickZoomForNames,
  refitsOnClear,
  reframeFor,
  type SheetView,
  type ShownBox,
  type Stage,
  type StageNav,
  sheetCheck,
  sheetCheckDelay,
  sheetPan,
  sheetUserMoved,
  sheetViewFor,
  stageKey,
} from "./stage";
import { useGraphStore } from "./store";
import {
  canvasResolver,
  type GraphColors,
  HUES,
  readRootGraphColors,
  rootThemeSignature,
  sameGraphColors,
} from "./themeColors";
import {
  type CosmosInput,
  filterByKind,
  foldedLeads,
  hoverLinks,
  LABEL_BUDGET,
  type LabelSite,
  LIT_LABEL_BUDGET,
  pickLabelSites,
  pickRankedLabelSites,
  rankedPointIndices,
  stepItems,
  toCosmos,
  visiblePointIndex,
} from "./toCosmos";
import type { HyllaGraph } from "./toGraphology";
import {
  type FoldControls,
  type SelectedFoldControl,
  selectedFoldLabel,
} from "./useFold";
import { installZoomCeiling, MAX_ZOOM, shouldSnapBack } from "./zoomCeiling";

/** Hard ceiling on one layout run. cosmos.gl cools down on its own and fires
 * `onSimulationEnd`; this only bounds a graph whose forces never settle, so the
 * window can never be held by the layout. */
const SETTLE_BUDGET_MS = 6000;
/** The dots fit leaves 6% clear; fitFrame adds room for names and panels. */
const FIT_PADDING = 0.06;
/** INSTANT, not eased: the fit moves the camera, so an animation still running
 * when the view is announced ready leaves every screen coordinate stale for as
 * long as it lasts. */
const FIT_DURATION_MS = 0;
const FOCUS_DURATION_MS = 500;
/** Room between the hover box and its point, as the flow keeps it. */
const HOVER_GAP_PX = 8;
/** The glide back to the ceiling after a pinch ends past it. */
const CEILING_SNAP_MS = 650;
/** Where typing goes: the graph's keys leave these alone. */
const TYPING_TARGETS =
  "input, textarea, select, [contenteditable='true'], [role='dialog']";

/**
 * Whether the graph's keys leave a key alone because the reader is typing or
 * composing text. Esc still reaches the graph from a field marked
 * `data-graph-esc` (the search box), which keeps Esc for itself only while it
 * has a query to clear.
 */
export function graphIgnoresKey(
  event: GraphKey,
  target: Element | null,
): boolean {
  if (isComposingKey(event)) return true;
  if (target?.closest(TYPING_TARGETS) == null) return false;
  return !(
    event.key === "Escape" && target.closest("[data-graph-esc]") !== null
  );
}

/**
 * Whether the graph's keys take `event`: no Alt, Ctrl or Cmd held, not
 * taken already, from inside the graph's frame while it is in sight
 * (`fromFrame`), and not a key the reader is typing ({@link graphIgnoresKey}).
 * A key from anywhere else is left untouched.
 */
function graphTakesKey(
  event: KeyboardEvent,
  fromFrame: (event: Event) => boolean,
): boolean {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey)
    return false;
  if (!fromFrame(event)) return false;
  const target = event.target instanceof Element ? event.target : null;
  return !graphIgnoresKey(event, target);
}

/** The keys that move or choose in space, on the canvas or in its list. */
function isSpatialKey(key: string): boolean {
  return key === "Enter" || key.startsWith("Arrow");
}

/**
 * Whether the canvas's own key listener acts on `event`: the graph takes the
 * key ({@link graphTakesKey}), and a key that moves or chooses in space (an
 * arrow, Enter) comes from the canvas `host`, the view's own surface around
 * it ({@link inFrameView}), the info box's list, or a press with no element of
 * its own. A bar button or a box keeps those keys for itself.
 */
export function canvasTakesKey(
  event: KeyboardEvent,
  fromFrame: (event: Event) => boolean,
  host: Element | null,
): boolean {
  if (!graphTakesKey(event, fromFrame)) return false;
  if (!isSpatialKey(event.key)) return true;
  const target = event.target instanceof Element ? event.target : null;
  if (target?.closest("[data-stage-list]") != null) return true;
  return (
    target === null ||
    target === document.body ||
    target === document.documentElement ||
    (host !== null && inFrameView(target, host))
  );
}
/** Bounds the DEV pick seam's real-mouse verification list. */
const DEV_PICK_CANDIDATE_LIMIT = 12;
/** Fractions of a point's own pick radius probed for an unoccluded cursor spot. */
const PICK_PROBE_RINGS = [0, 0.35, 0.6] as const;
const PICK_PROBE_DIRECTIONS = 12;
/** Keeps a probe off a neighbouring disc's edge, where sub-pixel cursor
 * quantization decides the pick. */
const PICK_PROBE_CLEARANCE_PX = 1.5;
const DEV_RENDERER_GENERATION_KEY = "__hyllaNextRendererGeneration";
let nextModuleRendererGeneration = 1;

/**
 * Mints a DEV renderer identity. Vite preserves `import.meta.hot.data` while it
 * re-evaluates this module, so HMR replacements cannot reuse a prior generation;
 * runtimes without HMR use the ordinary module-lifetime sequence.
 */
export function mintDevRendererGeneration(
  hotData?: Record<string, unknown>,
): number {
  if (hotData !== undefined) {
    const persisted = hotData[DEV_RENDERER_GENERATION_KEY];
    const generation =
      typeof persisted === "number" &&
      Number.isSafeInteger(persisted) &&
      persisted > 0
        ? persisted
        : 1;
    hotData[DEV_RENDERER_GENERATION_KEY] = generation + 1;
    return generation;
  }
  const generation = nextModuleRendererGeneration;
  nextModuleRendererGeneration += 1;
  return generation;
}

interface CameraState {
  x: number;
  y: number;
  k: number;
}

interface CameraProbe {
  action: string;
  armedAt: number;
  startedAt: number | null;
  firstMoveAt: number | null;
  firstPaintAt: number | null;
  completedAt: number | null;
  durationMs: number | null;
  userDriven: boolean;
}

/** One drawn point in canvas-relative screen space, with its own pick radius. */
interface DrawnPoint {
  index: number;
  x: number;
  y: number;
  radius: number;
}

type Rgba = [number, number, number, number];

interface PointStyleSample {
  id: string;
  index: number;
  color: Rgba;
}

interface LinkStyleSample {
  index: number;
  color: Rgba;
}

interface SelectionStyleProbe {
  pointColorCount: number;
  linkCount: number;
  linkColorCount: number;
  selected: PointStyleSample;
  neighbor: PointStyleSample | null;
  unrelated: PointStyleSample | null;
  incidentLink: LinkStyleSample | null;
  unrelatedLink: LinkStyleSample | null;
}

interface HyllaCosmosSeam {
  readonly ready: boolean;
  /** Changes iff this module successfully constructs a replacement renderer. */
  readonly rendererGeneration: number;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  /** Semantic ID whose index Cosmos most recently accepted as focused. */
  readonly focusedNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: "connected" | "foldable",
  ): readonly { id: string; x: number; y: number }[];
  getCamera(): CameraState;
  getPointIndex(id: string): number | null;
  getPointPosition(id: string): { x: number; y: number } | null;
  getPointScreenPosition(id: string): { x: number; y: number } | null;
  readSelectionStyle(id: string): SelectionStyleProbe | null;
  armCameraProbe(action: string): void;
  readCameraProbe(): CameraProbe | null;
}

type CosmosWindow = Window & { __hyllaCosmos?: HyllaCosmosSeam };

const browserGpu = {
  createDevice: (
    options: NonNullable<Parameters<typeof luma.createDevice>[0]>,
  ) => luma.createDevice(options),
  createGraph: (
    host: HTMLDivElement,
    config: GraphConfig,
    device: ReturnType<typeof luma.createDevice>,
  ) => new Graph(host, config, device),
};

export interface GraphCanvasProps {
  gpu?: typeof browserGpu;
  timing?: GraphReadTiming;
  preparationMs?: number;
  graph: HyllaGraph;
  /** GraphPage-owned view state shared with the responsive inspector action. */
  fold: FoldControls;
  /** Selected-node fold action; the canvas renders its md+ control only. */
  selectedFold: SelectedFoldControl;
  onReady: () => void;
  onUnavailable?: () => void;
  kind?: string | null;
  searchFocus?: React.RefObject<((id: string) => boolean) | null>;
  /** The fixture preview keeps ancillary panels closed without changing product defaults. */
  inspectionComparison?: boolean;
  /** The node's info box, set while it is mounted: below `md` it covers the
   * lower part of the screen, so the camera keeps the selection clear of it.
   * A ref object, so the camera measures a box mounted in the same commit. */
  sheet?: React.RefObject<HTMLElement | null>;
}

/** The info box `info` over the canvas `host`, in the canvas's own pixels; null with no info box. */
function coverOver(
  host: Element,
  info: Element | null | undefined,
): Rect | null {
  if (info === null || info === undefined) return null;
  const hostBox = host.getBoundingClientRect();
  const box = info.getBoundingClientRect();
  return {
    left: box.left - hostBox.left,
    top: box.top - hostBox.top,
    right: box.right - hostBox.left,
    bottom: box.bottom - hostBox.top,
  };
}

function sameRect(a: Rect | null, b: Rect | null): boolean {
  if (a === null || b === null) return a === b;
  return (
    a.left === b.left &&
    a.top === b.top &&
    a.right === b.right &&
    a.bottom === b.bottom
  );
}

/**
 * While `on`, measures the info box `sheet` holds again each time its size
 * changes and tells `onCover` where it now lies over the canvas `host`: a
 * sheet whose detail loads grows over the canvas while the hover box shows.
 */
export function useCoverWhile(
  on: boolean,
  host: React.RefObject<HTMLElement | null>,
  sheet: React.RefObject<React.RefObject<HTMLElement | null> | undefined>,
  onCover: (cover: Rect | null) => void,
): void {
  useEffect(() => {
    const canvas = host.current;
    if (!on || canvas === null || typeof ResizeObserver === "undefined") return;
    let watched: HTMLElement | null = null;
    // A sheet put in the old one's place is the one measured from then on.
    const follow = () => {
      const info = sheet.current?.current ?? null;
      if (info === watched) return;
      if (watched !== null) observer.unobserve(watched);
      watched = info;
      if (info !== null) observer.observe(info);
    };
    const observer = new ResizeObserver(() => {
      follow();
      // A sheet out of the page measures 0 by 0: it covers nothing.
      onCover(
        watched?.isConnected === true ? coverOver(canvas, watched) : null,
      );
    });
    follow();
    return () => observer.disconnect();
  }, [on, host, sheet, onCover]);
}

function loadProjection(cosmos: Graph, input: CosmosInput): void {
  // The renderer was made before this node count was known, and a remount
  // may load a projection with a chain already lit.
  cosmos.setConfigPartial({
    ...sizeDependentForces({ total: input.total }),
    ...linkFade(input.lit !== null),
  });
  cosmos.setPointPositions(input.pointPositions, true);
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  cosmos.setLinks(input.links);
  cosmos.setLinkColors(input.linkColors);
  cosmos.setLinkWidths(input.linkWidths);
  cosmos.render(undefined, 0);
}

/** Fold/style refresh that deliberately preserves Cosmos's live GPU positions. */
export function updateProjection(
  cosmos: Pick<
    Graph,
    | "setPointColors"
    | "setPointSizes"
    | "setLinks"
    | "setLinkColors"
    | "setLinkWidths"
    | "render"
  >,
  input: CosmosInput,
  previous?: CosmosInput,
): void {
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  if (previous?.links !== input.links) cosmos.setLinks(input.links);
  if (input.hasVisibleLinks || previous?.links !== input.links)
    cosmos.setLinkColors(input.linkColors);
  if (previous?.linkWidths !== input.linkWidths)
    cosmos.setLinkWidths(input.linkWidths);
  cosmos.render(undefined, 0);
}

/** Applies visible-only Cosmos focus and returns the semantic id it accepted. */
export function applySelectionFocus(
  cosmos: Pick<Graph, "setConfigPartial">,
  input: CosmosInput,
  selection: string | null,
): string | null {
  const focusedPointIndex = visiblePointIndex(input, selection);
  cosmos.setConfigPartial({ focusedPointIndex });
  return focusedPointIndex === undefined ? null : selection;
}

/** The stage as the store holds it now. */
function currentStage(): Stage {
  const { selection, pinned, list } = useGraphStore.getState();
  return { selection, pinned, list };
}

/** Writes a stage the click and key rules computed, when it changed. */
function applyStage(next: Stage): void {
  const state = useGraphStore.getState();
  if (
    next.selection !== state.selection ||
    next.pinned !== state.pinned ||
    next.list !== state.list
  )
    state.setStage(next);
}

/** Legend rows shown inline, one per hue of the palette, so every named row has
 * its own colour and the remainder shares the theme's "other" colour that the
 * "N more kinds" row carries: no colour on the canvas is off the key. */
const LEGEND_ROWS = HUES.length;
/** Clearance between a label and the point it names. */
const LABEL_OFFSET_PX = 6;
/** Off-canvas slack, so a label is not cut the instant its point leaves. */
const LABEL_VIEWPORT_MARGIN_PX = 40;
/** A name's look over the canvas; a fit measures names in it, so the room it
 * keeps at the edges is the room a name takes. */
const LABEL_CLASS =
  "absolute max-w-[14rem] -translate-x-1/2 -translate-y-full truncate rounded-sm bg-background/85 px-1 text-small leading-tight text-foreground data-[pinned=true]:ring-1 data-[pinned=true]:ring-primary";

/** The size, in pixels, of a point's name drawn over the canvas. */
interface LabelSize {
  readonly index: number;
  readonly width: number;
  readonly height: number;
}

/** The sizes the names of points `indices` take when drawn over the canvas
 * `host`: measured in the names' own layer, in their own look. A point with
 * no name has none. Every probe goes in before any is read, so the sizes
 * cost one layout, however many names there are. */
function labelSizesPx(
  host: HTMLElement,
  input: CosmosInput,
  indices: readonly number[],
): LabelSize[] {
  const layer = host.parentElement?.querySelector<HTMLElement>(
    '[data-testid="graph-labels"]',
  );
  if (layer == null) return [];
  const probes: { readonly index: number; readonly probe: HTMLElement }[] = [];
  const batch = document.createDocumentFragment();
  for (const index of indices) {
    const text = input.pointLabels[index] ?? "";
    if (text === "") continue;
    const probe = document.createElement("span");
    probe.className = LABEL_CLASS;
    probe.style.visibility = "hidden";
    probe.textContent = text;
    batch.appendChild(probe);
    probes.push({ index, probe });
  }
  if (probes.length === 0) return [];
  layer.appendChild(batch);
  const sizes = probes.map(({ index, probe }): LabelSize => {
    const rect = probe.getBoundingClientRect();
    return { index, width: rect.width, height: rect.height };
  });
  for (const { probe } of probes) probe.remove();
  return sizes;
}

/** The most names a pick measures: the most the label pick draws while a
 * chain is lit, as it is once a node is picked. */
export const NEAR_NAME_CAP = LIT_LABEL_BUDGET;

/** The camera a pick moves to: its zoom, the screen pixels per space unit at
 * zoom 1 on each axis (signed by the axis's direction), the screen point the
 * picked point goes to, and the canvas's size. */
export interface PickSight {
  readonly scale: number;
  readonly kx: number;
  readonly ky: number;
  readonly target: { readonly x: number; readonly y: number };
  readonly width: number;
  readonly height: number;
}

/**
 * The names a pick of point `index` keeps in sight: the ones the label pick
 * draws once the camera is at `sight`. That is the picked point's own name
 * and, of the drawn points one edge from it and in view there, those
 * {@link pickLabelSites} keeps within {@link LIT_LABEL_BUDGET}; at most
 * {@link NEAR_NAME_CAP}, whatever the number of neighbours. Each is placed
 * from the picked point in space units, with its size and its height above
 * its point.
 */
export function nearNames(
  cosmos: Graph,
  host: HTMLElement,
  input: CosmosInput,
  graph: HyllaGraph,
  index: number,
  sight: PickSight,
): NearName[] {
  const id = input.indexToId[index];
  if (id === undefined) return [];
  const positions = cosmos.getPointPositions();
  const px = positions[index * 2];
  const py = positions[index * 2 + 1];
  if (!Number.isFinite(px) || !Number.isFinite(py)) return [];
  const { scale, kx, ky, target } = sight;
  const sites: LabelSite[] = [
    {
      index,
      degree: input.pointDegrees[index] ?? 0,
      text: input.pointLabels[index] ?? "",
      x: target.x,
      y: target.y,
      pinned: true,
    },
  ];
  const seen = new Set<number>([index]);
  if (graph.hasNode(id))
    graph.forEachNeighbor(id, (neighbor) => {
      const at = visiblePointIndex(input, neighbor);
      if (at === undefined || seen.has(at)) return;
      seen.add(at);
      const text = input.pointLabels[at] ?? "";
      if (text === "") return;
      const nx = positions[at * 2];
      const ny = positions[at * 2 + 1];
      if (!Number.isFinite(nx) || !Number.isFinite(ny)) return;
      const x = target.x + (nx - px) * kx * scale;
      const y = target.y + (ny - py) * ky * scale;
      if (
        x < -LABEL_VIEWPORT_MARGIN_PX ||
        y < -LABEL_VIEWPORT_MARGIN_PX ||
        x > sight.width + LABEL_VIEWPORT_MARGIN_PX ||
        y > sight.height + LABEL_VIEWPORT_MARGIN_PX
      )
        return;
      sites.push({
        index: at,
        degree: input.pointDegrees[at] ?? 0,
        text,
        x,
        y,
        pinned: false,
      });
    });
  const drawn = pickLabelSites(sites, LIT_LABEL_BUDGET)
    .slice(0, NEAR_NAME_CAP)
    .map((site) => site.index);
  const names: NearName[] = [];
  for (const size of labelSizesPx(host, input, drawn)) {
    const radius = cosmos.spaceToScreenRadius(
      (cosmos.getPointRadiusByIndex(size.index) ?? 0) / 2,
    );
    names.push({
      dx: positions[size.index * 2] - px,
      dy: positions[size.index * 2 + 1] - py,
      widthPx: size.width,
      heightPx:
        size.height + LABEL_OFFSET_PX + (Number.isFinite(radius) ? radius : 0),
      own: size.index === index,
    });
  }
  return names;
}

/** One name drawn over the canvas. */
interface PlacedLabel {
  readonly index: number;
  readonly text: string;
  readonly x: number;
  readonly y: number;
  readonly pinned: boolean;
}

/**
 * Frames what is drawn: the whole graph, or under a pin its chain. Every fit
 * the canvas makes goes through here, so none lands past the zoom ceiling.
 */
function fitDrawn(
  cosmos: Graph,
  host: HTMLElement,
  sheet: ShownBox | null,
  input: CosmosInput,
  positions: ArrayLike<number>,
  durationMs: number,
  padding: number,
  layout: GraphLayout,
): void {
  const [ox, oy] = cosmos.spaceToScreenPosition([0, 0]);
  const [ux] = cosmos.spaceToScreenPosition([1, 0]);
  const [, uy] = cosmos.spaceToScreenPosition([0, 1]);
  const pxPerUnitAtZoom1 = Math.abs(ux - ox) / cosmos.getZoomLevel();
  if (!(pxPerUnitAtZoom1 > 0) || !Number.isFinite(pxPerUnitAtZoom1)) return;
  const bounds = host.getBoundingClientRect();
  // The info box covers the lower part of the canvas (a sheet) or its right
  // edge (the wide box), so what is drawn is framed into the part left free,
  // a margin clear of each of its edges. At the left and right the margin
  // also holds the names of the points there and of the selection.
  const covered = sheetViewOf(host, sheet, layout)?.covered;
  const below = covered?.bottom ?? 0;
  const beside = covered?.right ?? 0;
  const remPx = rootRemPx();
  const marginPx = FREE_MARGIN_REM * remPx;
  const scene = { pointSizes: input.pointSizes, positions };
  const named = edgePoints(scene);
  const selected = visiblePointIndex(input, useGraphStore.getState().selection);
  if (selected !== undefined && !named.includes(selected)) named.push(selected);
  const sideMarginPx = labelSideMarginPx(
    marginPx,
    labelSizesPx(host, input, named).map((size) => size.width),
    bounds.width,
  );
  const frame: FrameView = fitFrame(
    {
      width: bounds.width,
      height: bounds.height,
      pxPerUnitAtZoom1,
      maxZoom: MAX_ZOOM,
      reserveBelow: below > 0 ? (uy > oy ? 1 : -1) : 0,
      reserveShare: below,
      reserveRight: beside > 0 ? (ux > ox ? 1 : -1) : 0,
      reserveRightShare: beside,
      padding,
    },
    marginPx,
    sideMarginPx,
  );
  const box = fitTarget(scene, frame);
  if (box.length === 0) return;
  cosmos.fitViewByPointPositions(
    box,
    durationMs,
    fitPadding(frame.padding ?? 0, frame),
    false,
  );
}

/** The info box as it is measured now, or null while it is not mounted. */
function mountedBox(
  sheet: React.RefObject<HTMLElement | null> | undefined,
): ShownBox | null {
  const element = sheet?.current ?? null;
  if (element === null) return null;
  const rect = element.getBoundingClientRect();
  return {
    pinned: element.dataset.pinned === "true",
    top: rect.top,
    left: rect.left,
  };
}

/**
 * The canvas as info box `box` covers it, where the graph's layout puts the
 * box ({@link sheetViewFor}), with the margin a moved node keeps from the
 * box's edge in the reader's rem.
 */
function sheetViewOf(
  host: HTMLElement,
  box: ShownBox | null,
  layout: GraphLayout,
): SheetView | null {
  const view = sheetViewFor(host.getBoundingClientRect(), box, layout);
  return view === null
    ? null
    : { ...view, marginPx: FREE_MARGIN_REM * rootRemPx() };
}

/**
 * Moves the camera, at zoom `scale`, so point `index` sits `dx`, `dy` screen
 * pixels from the canvas's centre.
 */
function centreWithOffset(
  cosmos: Graph,
  index: number,
  scale: number,
  dx: number,
  dy: number,
  durationMs: number,
): void {
  const positions = cosmos.getPointPositions();
  const zoom = cosmos.getZoomLevel();
  const [ox, oy] = cosmos.spaceToScreenPosition([0, 0]);
  const [ux] = cosmos.spaceToScreenPosition([1, 0]);
  const [, uy] = cosmos.spaceToScreenPosition([0, 1]);
  // Screen pixels per space unit at `scale`, signed by the axis's direction.
  const kx = ((ux - ox) / zoom) * scale;
  const ky = ((uy - oy) / zoom) * scale;
  if (!(Math.abs(kx) > 0 && Math.abs(ky) > 0 && Number.isFinite(kx + ky)))
    return;
  cosmos.setZoomTransformByPointPositions(
    new Float32Array([
      positions[index * 2] - dx / kx,
      positions[index * 2 + 1] - dy / ky,
    ]),
    durationMs,
    scale,
    undefined,
    false,
  );
}

/** The zoom a pick takes the camera to on canvas `host` ({@link pickZoom}). */
function pickScaleOf(host: HTMLElement | null): number {
  const width = host?.getBoundingClientRect().width ?? 0;
  return pickZoom(width, rootRemPx(), MAX_ZOOM);
}

/** What a pick reads to keep the names near its node in sight: the graph
 * drawn and its projection. */
interface PickGraph {
  readonly graph: HyllaGraph;
  readonly input: CosmosInput;
}

/**
 * A focus: point `index` to the canvas's centre at zoom `scale`. A centre
 * under info box `box` ends the least pan out from under it instead
 * ({@link focusTarget}), in the same glide. A pick (`pick` given) keeps the
 * names it draws in the part left free: the zoom eases out until each lies
 * there ({@link pickZoomForNames}), never below {@link pickZoomFloor}, and
 * names still cut at that zoom are centred ({@link pickShift}).
 */
function focusPoint(
  cosmos: Graph,
  host: HTMLElement | null,
  box: ShownBox | null,
  index: number,
  scale: number,
  durationMs: number,
  layout: GraphLayout,
  pick: PickGraph | null = null,
): void {
  const sheet = host === null ? null : sheetViewOf(host, box, layout);
  const target = sheet === null ? null : focusTarget(sheet, sheet);
  let dx = sheet === null || target === null ? 0 : target.x - sheet.width / 2;
  let dy = sheet === null || target === null ? 0 : target.y - sheet.height / 2;
  let zoom = scale;
  if (host !== null && sheet !== null && target !== null && pick !== null) {
    const level = cosmos.getZoomLevel();
    const [ox, oy] = cosmos.spaceToScreenPosition([0, 0]);
    const [ux] = cosmos.spaceToScreenPosition([1, 0]);
    const [, uy] = cosmos.spaceToScreenPosition([0, 1]);
    const kx = (ux - ox) / level;
    const ky = (uy - oy) / level;
    if (Number.isFinite(kx) && Number.isFinite(ky)) {
      const names = nearNames(cosmos, host, pick.input, pick.graph, index, {
        scale,
        kx,
        ky,
        target,
        width: sheet.width,
        height: sheet.height,
      });
      if (names.length > 0) {
        const floor = pickZoomFloor(
          scale,
          level,
          fitAllZoom(
            {
              pointSizes: pick.input.pointSizes,
              positions: cosmos.getPointPositions(),
            },
            sheet,
            kx,
            ky,
          ),
        );
        zoom = pickZoomForNames(scale, target, names, sheet, kx, ky, floor);
        const shift = pickShift(zoom, target, names, sheet, kx, ky);
        dx += shift.x;
        dy += shift.y;
      }
    }
  }
  if (dx === 0 && dy === 0) {
    cosmos.zoomToPointByIndex(index, durationMs, zoom, true, false);
    return;
  }
  centreWithOffset(cosmos, index, zoom, dx, dy, durationMs);
}

/**
 * Pans the camera, keeping the zoom, only when point `index` lies under the
 * info box or off screen ({@link sheetPan}). With no box to aim beside,
 * nothing pans unless `onScreen` asks that the point be kept on screen.
 * Says whether it panned.
 */
function panAboveSheet(
  cosmos: Graph,
  host: HTMLElement,
  box: ShownBox | null,
  index: number,
  durationMs: number,
  layout: GraphLayout,
  onScreen = false,
): boolean {
  if (box === null && !onScreen) return false;
  const sheet = sheetViewOf(host, box, layout);
  if (sheet === null) return false;
  const positions = cosmos.getPointPositions();
  const [x, y] = cosmos.spaceToScreenPosition([
    positions[index * 2],
    positions[index * 2 + 1],
  ]);
  const pan = sheetPan({ x, y }, sheet, durationMs);
  if (pan === null) return false;
  centreWithOffset(
    cosmos,
    index,
    cosmos.getZoomLevel(),
    x + pan.dx - sheet.width / 2,
    y + pan.dy - sheet.height / 2,
    pan.ms,
  );
  return true;
}

/** A tool button's look floating over the canvas, as a card of its own. */
const FLOATING_TOOL_CLASS =
  "pointer-events-auto self-start rounded-md border bg-background/90 px-3 py-1 text-foreground shadow-sm backdrop-blur hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:opacity-60";

/**
 * A tool button of the status box. In a frame's docked column or bar box it
 * is the column's plain outline button, as the other boxes' buttons are;
 * floating over the canvas (the preview, with no frame) it is a card of its
 * own, so it reads over the graph.
 */
function ToolButton({
  floating,
  ...props
}: { floating: boolean } & Omit<
  React.ComponentProps<"button">,
  "className" | "type"
>): React.ReactElement {
  return floating ? (
    <button type="button" className={FLOATING_TOOL_CLASS} {...props} />
  ) : (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="self-start"
      {...props}
    />
  );
}

/**
 * The legend's classes. On the phone the info box is a sheet over the lower
 * part of the screen and the legend sits under it, so the legend is hidden
 * there while the box is shown.
 */
export function legendClassName(underSheet: boolean): string {
  const box =
    "rounded-md border bg-background/90 px-3 py-2 text-foreground shadow-sm backdrop-blur";
  return underSheet ? `${box} hidden` : box;
}

/** `code.function_item` → `function item`: the qualifier is noise in a key a
 * reader scans, and the full kind is on the node detail panel. */
function shortKind(kind: string): string {
  return kind.replace(/^[^.]+\./, "").replace(/_/g, " ");
}

/** Copies one renderer RGBA tuple into the data-only DEV probe. */
function colorAt(colors: Float32Array, index: number): Rgba | null {
  const offset = index * 4;
  if (offset + 3 >= colors.length) return null;
  return [
    colors[offset],
    colors[offset + 1],
    colors[offset + 2],
    colors[offset + 3],
  ];
}

/**
 * The edges the status box counts as not drawn: those this canvas could not
 * draw, and those the core left out with the background kinds (packages and
 * lock files). The client's dropped edges are the wire's two dangling
 * buckets, counted here.
 */
export function notDrawnEdgeCount(
  droppedEdges: number,
  excluded: GraphExclusions | null,
): number {
  return droppedEdges + (excluded?.edges_left_out ?? 0);
}

/** The edges not drawn, one line per reason; the lines add up to
 * {@link notDrawnEdgeCount}. */
export function EdgesByReason({
  excluded,
}: {
  readonly excluded: GraphExclusions;
}): React.ReactElement {
  const reasons: readonly [string, string, number][] = [
    ["filtered", "an end was filtered out", excluded.edges_dangling_filtered],
    ["unresolved", "an end was never read", excluded.edges_dangling_unresolved],
    ["left-out", "to background packages", excluded.edges_left_out ?? 0],
  ];
  return (
    <>
      {reasons.map(([id, words, count]) => (
        <p
          key={id}
          className="flex items-center gap-1.5"
          data-testid={`graph-not-drawn-edges-${id}`}
        >
          <span className="truncate">{words}</span>
          <span className="ml-auto text-muted-foreground">{count}</span>
        </p>
      ))}
    </>
  );
}

/** The background kinds the core left out of the view, most nodes first,
 * each with its count. */
export function KindsNotDrawn({
  byKind,
}: {
  readonly byKind: readonly (readonly [string, number])[];
}): React.ReactElement {
  return (
    <div data-testid="graph-not-drawn-kinds">
      <p>Background kinds:</p>
      <ul className="flex max-h-32 flex-col overflow-y-auto">
        {byKind.map(([kind, count]) => (
          <li key={kind} className="flex items-center gap-1.5">
            <span className="truncate">{shortKind(kind)}</span>
            <span className="ml-auto text-muted-foreground">{count}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

export function GraphCanvas(props: GraphCanvasProps): React.ReactElement {
  // A second loss waits for a person, not an endless GPU allocation loop.
  const [attempt, setAttempt] = useState<0 | 1 | null>(0);
  const { onUnavailable } = props;
  const fail = useCallback(
    (lost: boolean) => {
      onUnavailable?.();
      setAttempt((current) => (lost && current === 0 ? 1 : null));
    },
    [onUnavailable],
  );
  if (attempt === null) {
    return (
      <div
        role="alert"
        className="flex h-full flex-col items-center justify-center gap-3"
      >
        <p>Could not draw the graph.</p>
        <Button onClick={() => setAttempt(0)}>Retry</Button>
      </div>
    );
  }
  return <Drawing key={attempt} {...props} onFailure={fail} />;
}

function Drawing({
  gpu = browserGpu,
  timing,
  preparationMs,
  onFailure,
  kind = null,
  searchFocus,
  graph,
  fold,
  selectedFold,
  onReady,
  inspectionComparison = false,
  sheet,
}: GraphCanvasProps & {
  onFailure: (lost: boolean) => void;
}): React.ReactElement {
  const comparison =
    inspectionComparison &&
    import.meta.env.VITE_GRAPH_INSPECTION_COMPARISON === "true";
  const [comparisonPanels, setComparisonPanels] = useState({
    search: false,
    concepts: false,
    hud: false,
  });
  const hostRef = useRef<HTMLDivElement>(null);
  const { keyFromFrame, open: barBoxOpen } = useGraphBar();
  const keyFromFrameRef = useRef(keyFromFrame);
  keyFromFrameRef.current = keyFromFrame;
  const layout = useGraphLayout();
  /** Read by the camera, which runs outside a render. */
  const layoutRef = useRef(layout);
  layoutRef.current = layout;
  /** Read by the camera, which runs outside a render. */
  const graphRef = useRef(graph);
  graphRef.current = graph;
  /** Drawn in a frame, which places each box by band. */
  const framed = useGraphHosts() !== null;
  // The boxes this canvas fills open from the bar only while it is drawn.
  useGraphDrawn(framed);
  const cosmosRef = useRef<Graph | null>(null);
  const inputRef = useRef<CosmosInput | null>(null);
  const cameraRef = useRef<CameraState>({ x: 0, y: 0, k: 1 });
  const probeRef = useRef<CameraProbe | null>(null);
  const hoveredRef = useRef<string | null>(null);
  const focusedNodeRef = useRef<string | null>(null);
  /** A node picked from outside while it was off the pinned chain: the camera
   * goes to it once the pin is dropped and it is drawn. */
  const pendingFocusRef = useRef<string | null>(null);
  /** The pinned node the camera last framed, so a pin is framed once. */
  const framedPinRef = useRef<string | null>(null);
  /** The unpinned selection the phone's camera last kept clear of the sheet. */
  const sheetCheckedRef = useRef<string | null>(null);
  /** The selection the last selection effect saw: the one the mounted info
   * box shows, until the next selection renders. */
  const shownSelectionRef = useRef<string | null>(null);
  /** A selection's check that waits for the rest of a zoom glide. */
  const sheetTimerRef = useRef<number | null>(null);
  /** When the last zoom-changing glide the canvas started ends, in
   * `performance.now()` time. */
  const zoomGlideEndRef = useRef(0);
  const sheetRef = useRef(sheet);
  sheetRef.current = sheet;
  /** What placed the camera last ({@link CameraPlaced}), so a resize keeps
   * that placement. */
  const placedRef = useRef<CameraPlaced>("fit");
  /** The node the last pick placed the camera on. */
  const pickedRef = useRef<string | null>(null);
  /** The frame ({@link frameKey}) the camera last looked at. */
  const frameKeyRef = useRef<string | null>(null);
  /** The frame the canvas is in now. */
  const frameKeyNow = useCallback((): string | null => {
    const host = hostRef.current;
    if (host === null) return null;
    const { width, height } = host.getBoundingClientRect();
    return frameKey(width, height, layoutRef.current.band);
  }, []);
  /** Frames what is drawn, and notes that the camera is at a fit. */
  const fitNow = useCallback(
    (
      cosmos: Graph,
      host: HTMLElement,
      currentInput: CosmosInput,
      positions: ArrayLike<number>,
      durationMs: number,
      padding: number,
    ): void => {
      fitDrawn(
        cosmos,
        host,
        mountedBox(sheetRef.current),
        currentInput,
        positions,
        durationMs,
        padding,
        layoutRef.current,
      );
      placedRef.current = "fit";
      pickedRef.current = null;
      frameKeyRef.current = frameKeyNow();
    },
    [frameKeyNow],
  );
  /** A node a pick from outside already brought into view. */
  const pickFocusedRef = useRef<string | null>(null);
  /** A node the keys moved to: the camera brings it on screen if it is not. */
  const revealRef = useRef<string | null>(null);
  const foldHiddenRef = useRef(fold.hidden);
  foldHiddenRef.current = fold.hidden;
  const selectedFoldRef = useRef(selectedFold);
  selectedFoldRef.current = selectedFold;
  const keyHintId = useId();
  const settleTimerRef = useRef<number | null>(null);
  const restingPositions = useRef<number[] | null>(null);
  const labelOrder = useRef<Uint32Array | null>(null);
  /** True only once a layout run has finished and the view has been refitted.
   * Points MOVE until then, so a pick taken earlier lands on whatever drifted
   * under the cursor — which is exactly what a user experiences too. */
  const settledRef = useRef(false);
  // Run by the next settle: the chain index build that waits for the layout.
  const afterSettleRef = useRef<(() => void) | null>(null);
  const pendingReadyRef = useRef<(() => void) | null>(null);
  // The renderer effect must not re-run when these identities change, so it
  // reaches them through refs rather than through its dependency array.
  const zoomStartLevelRef = useRef(0);
  const settleLayoutRef = useRef<(() => void) | null>(null);
  const runLayoutRef = useRef<(() => void) | null>(null);
  const readyRaf1Ref = useRef<number | null>(null);
  const readyRaf2Ref = useRef<number | null>(null);
  const probeRaf1Ref = useRef<number | null>(null);
  const probeRaf2Ref = useRef<number | null>(null);
  const projectionReadyRef = useRef(false);
  const uploadedInputRef = useRef<CosmosInput | null>(null);
  const showProjectionLinks = useRef<((visible: boolean) => void) | null>(null);
  const devRendererGenerationRef = useRef<number | null>(null);

  const selection = useGraphStore((state) => state.selection);
  const pinned = useGraphStore((state) => state.pinned);
  const list = useGraphStore((state) => state.list);
  // The kind filter is a REDUCTION, so `graph` holds only what survived it and
  // can never account for what it dropped. That count exists ONLY on the wire;
  // reading it here is what keeps the HUD from understating the corpus by six
  // figures (NO SILENT CAPS).
  const excluded = useGraphStore((state) => state.view?.excluded ?? null);
  // Every colour comes from the theme on the root and is read again when it
  // changes (the observer below).
  const [colors, setColors] = useState<GraphColors>(() =>
    readRootGraphColors(canvasResolver() ?? undefined),
  );
  const colorsRef = useRef(colors);
  colorsRef.current = colors;
  const projection = useMemo(
    () => toCosmos(graph, fold.hidden, selection, colors, pinned),
    [graph, fold.hidden, selection, colors, pinned],
  );
  const input = useMemo(
    () => filterByKind(projection, kind),
    [projection, kind],
  );
  inputRef.current = input;

  // Drawing is keyed by revision and GPU attempt. A retired canvas can never
  // publish its times into a later open, even for the same cached columns.
  const [stages, setStages] = useState<{
    projected?: number;
    first?: number;
    setupMs?: number;
    settled?: number;
  }>({});
  useLayoutEffect(() => {
    if (timing) setStages({ projected: graphMark("projected") });
  }, [timing]);

  // The hover box: a mouse or a pen that rests on a point shows its whole
  // name and kind beside it, and lights its chain's links while nothing is
  // selected. Nothing moves: no point changes size or place, no label
  // changes and the camera stays. The renderer finds the point under the
  // pointer; this adds no read of its own while nothing is hovered.
  const [hoverShown, setHoverShown] = useState<{
    point: MapHoverPoint;
    title: string;
    detail: string;
    /** The point's square on screen, in the canvas's own pixels. */
    target: { left: number; top: number; right: number; bottom: number };
    room: { w: number; h: number };
    /** The info box over the canvas, in the canvas's own pixels, if open. */
    cover: { left: number; top: number; right: number; bottom: number } | null;
  } | null>(null);
  const [mapHover] = useState(() =>
    createMapHover(
      (point) => {
        const cosmos = cosmosRef.current;
        const host = hostRef.current;
        const words =
          point === null ? null : mapHoverWords(graphRef.current, point.id);
        if (point === null || words === null || !cosmos?.isReady || !host) {
          setHoverShown(null);
          return;
        }
        const [x, y] = cosmos.spaceToScreenPosition([
          point.position[0],
          point.position[1],
        ]);
        const r = cosmos.spaceToScreenRadius(
          (cosmos.getPointRadiusByIndex(point.index) ?? 0) / 2,
        );
        const radius = Number.isFinite(r) ? r : 0;
        // A new selection is new data and ends the box; the info box is
        // measured again while the box shows (`useCoverWhile`).
        setHoverShown({
          point,
          ...words,
          target: {
            left: x - radius,
            top: y - radius,
            right: x + radius,
            bottom: y + radius,
          },
          room: { w: host.clientWidth, h: host.clientHeight },
          cover: coverOver(host, sheetRef.current?.current),
        });
      },
      () => projectionReadyRef.current && settledRef.current,
    ),
  );
  useEffect(() => () => mapHover.clear(), [mapHover]);
  const setHoverCover = useCallback((cover: Rect | null) => {
    setHoverShown((s) =>
      s === null || sameRect(s.cover, cover) ? s : { ...s, cover },
    );
  }, []);
  useCoverWhile(hoverShown !== null, hostRef, sheetRef, setHoverCover);

  const [readyGeneration, setReadyGeneration] = useState(0);
  const [layingOut, setLayingOut] = useState(true);
  const [labels, setLabels] = useState<readonly PlacedLabel[]>([]);
  const legendShown = input.legend.slice(0, LEGEND_ROWS);
  const legendRest = input.legend.length - legendShown.length;
  const legendRestCount = input.legend
    .slice(LEGEND_ROWS)
    .reduce((sum, entry) => sum + entry.count, 0);

  const notDrawnNodes = excluded?.nodes ?? 0;
  // The graph attribute is what this canvas actually failed to draw; the wire's
  // two dangling buckets are the same edges counted server-side, and they are
  // carried only as the CAUSE split behind the disclosure. One number on
  // screen, one place it comes from.
  // The core leaves the edges of background kinds (packages and lock files)
  // out of the view; they are not drawn either.
  const notDrawnEdges = notDrawnEdgeCount(
    graph.getAttribute("droppedEdges"),
    excluded,
  );
  const notDrawnByKind = useMemo(
    () =>
      Object.entries(excluded?.nodes_by_kind ?? {}).sort(
        (a, b) => b[1] - a[1] || a[0].localeCompare(b[0]),
      ),
    [excluded],
  );

  /**
   * Re-places the name overlay from wherever the points currently sit.
   *
   * Names wait for the points to stop. A camera move changes their screen
   * coordinates, not their positions in the graph.
   */
  const paintLabels = useCallback(() => {
    const positions = restingPositions.current;
    if (!positions) return;
    const cosmos = cosmosRef.current;
    const currentInput = inputRef.current;
    const host = hostRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      currentInput === null ||
      host === null
    ) {
      setLabels([]);
      return;
    }
    const bounds = host.getBoundingClientRect();
    const selectedIndex = visiblePointIndex(
      currentInput,
      useGraphStore.getState().selection,
    );
    labelOrder.current ??= rankedPointIndices(currentInput.pointDegrees);
    const order = labelOrder.current;
    const sites = function* (): Generator<LabelSite> {
      for (
        let rank = selectedIndex === undefined ? 0 : -1;
        rank < order.length;
        rank++
      ) {
        const index = rank < 0 ? selectedIndex : order[rank];
        if (index === undefined || (rank >= 0 && index === selectedIndex))
          continue;
        if (!(currentInput.pointSizes[index] > 0)) continue;
        // While a chain is lit, only its members are named.
        if (currentInput.lit !== null && currentInput.lit[index] !== 1)
          continue;
        const spaceX = positions[index * 2];
        const spaceY = positions[index * 2 + 1];
        if (!Number.isFinite(spaceX) || !Number.isFinite(spaceY)) continue;
        const [x, y] = cosmos.spaceToScreenPosition([spaceX, spaceY]);
        if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
        if (
          x < -LABEL_VIEWPORT_MARGIN_PX ||
          y < -LABEL_VIEWPORT_MARGIN_PX ||
          x > bounds.width + LABEL_VIEWPORT_MARGIN_PX ||
          y > bounds.height + LABEL_VIEWPORT_MARGIN_PX
        )
          continue;
        yield {
          index,
          degree: currentInput.pointDegrees[index],
          text: currentInput.pointLabels[index] ?? "",
          x,
          y,
          pinned: isPinnedLabel(index, selectedIndex),
        };
      }
    };
    setLabels(
      pickRankedLabelSites(
        sites(),
        currentInput.lit === null ? LABEL_BUDGET : LIT_LABEL_BUDGET,
      ).map((site) => {
        const radius = cosmos.spaceToScreenRadius(
          (cosmos.getPointRadiusByIndex(site.index) ?? 0) / 2,
        );
        return {
          index: site.index,
          text: site.text,
          x: site.x,
          y: site.y - (Number.isFinite(radius) ? radius : 0) - LABEL_OFFSET_PX,
          pinned: site.pinned,
        };
      }),
    );
  }, []);
  const paintLabelsRef = useRef(paintLabels);
  paintLabelsRef.current = paintLabels;

  /**
   * Ends a layout run: freeze the forces, then frame what they produced. The
   * fit is not cosmetic — the simulation moves points far outside the seed
   * bounds the camera was fitted to, so without it a settled graph is off
   * screen.
   */
  const settleLayout = useCallback(() => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    // stop() can synchronously call onSimulationEnd again.
    if (settledRef.current || !projectionReadyRef.current) return;
    settledRef.current = true;
    const cosmos = cosmosRef.current;
    setLayingOut(false);
    try {
      if (cosmos?.isReady) {
        cosmos.stop();
        cosmos.setConfigPartial({ enableSimulation: false });
        const host = hostRef.current;
        const currentInput = inputRef.current;
        // Under a pin this frames the chain, so a layout run after a refetch
        // never undoes the pin's frame.
        if (host !== null && currentInput !== null) {
          restingPositions.current = cosmos.getPointPositions();
          fitNow(
            cosmos,
            host,
            currentInput,
            restingPositions.current,
            FIT_DURATION_MS,
            // Both preview inspectors leave the same central chain visible.
            comparison ? 0.36 : FIT_PADDING,
          );
          zoomGlideEndRef.current = performance.now() + FIT_DURATION_MS;
        }
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      useGraphStore
        .getState()
        .setError(`Failed to settle graph layout: ${message}`, true);
    } finally {
      // Announced here, not at first paint: a consumer told "ready" over a
      // still-moving graph asks the user to click a target that is moving.
      settledRef.current = true;
      const afterSettle = afterSettleRef.current;
      afterSettleRef.current = null;
      afterSettle?.();
      paintLabelsRef.current();
      const announce = pendingReadyRef.current;
      pendingReadyRef.current = null;
      announce?.();
    }
  }, [comparison, fitNow]);
  settleLayoutRef.current = settleLayout;

  /** Reheats the force layout from wherever the points currently sit. */
  const runLayout = useCallback(() => {
    const cosmos = cosmosRef.current;
    // Settle rather than return: readiness is announced FROM the settle, so a
    // silent return here would leave the consumer waiting forever.
    if (!cosmos?.isReady || !projectionReadyRef.current) {
      settleLayout();
      return;
    }
    setLayingOut(true);
    restingPositions.current = null;
    setLabels([]);
    settledRef.current = false;
    // The points move now: a box beside one would be left behind.
    mapHover.clear();
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    try {
      cosmos.setConfigPartial({ enableSimulation: true });
      // setPointPositions leaves the simulation paused by design; without this
      // start() reheats an engine that never ticks.
      cosmos.unpause();
      cosmos.start();
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      useGraphStore
        .getState()
        .setError(`Failed to start graph layout: ${message}`, true);
      settleLayout();
      return;
    }
    settleTimerRef.current = window.setTimeout(() => {
      settleTimerRef.current = null;
      settleLayout();
    }, SETTLE_BUDGET_MS);
  }, [settleLayout, mapHover]);
  runLayoutRef.current = runLayout;

  const cancelCameraProbeFrames = useCallback(() => {
    if (probeRaf1Ref.current !== null) {
      window.cancelAnimationFrame(probeRaf1Ref.current);
      probeRaf1Ref.current = null;
    }
    if (probeRaf2Ref.current !== null) {
      window.cancelAnimationFrame(probeRaf2Ref.current);
      probeRaf2Ref.current = null;
    }
  }, []);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    let active = true;
    projectionReadyRef.current = false;
    uploadedInputRef.current = null;
    focusedNodeRef.current = null;
    let cosmos: Graph;
    let gestureStart: number | null = null;
    let linksVisible = true;
    let projectionLinks = true;
    const showLinks = (elapsed: number | null) => {
      if (!active) return;
      const visible =
        projectionLinks &&
        linksDuringGesture(inputRef.current?.linkCount ?? 0, elapsed);
      if (linksVisible === visible) return;
      linksVisible = visible;
      cosmos.setConfigPartial({ renderLinks: visible });
    };
    // The canvas is the largest surface in the window; a renderer default that
    // ignores the theme puts a black rectangle inside a light shell.
    const background = colorsRef.current.background;
    // Once the user pans or zooms, the camera is theirs: a selection's check
    // that still waits is dropped and the glide it waited for is over.
    const stopSheetWait = (): void => {
      if (sheetTimerRef.current !== null) {
        window.clearTimeout(sheetTimerRef.current);
        sheetTimerRef.current = null;
      }
      zoomGlideEndRef.current = 0;
      // Under a pin too: the user moved the camera, so after the unpin the
      // camera stays where they left it and the node is not checked again.
      sheetCheckedRef.current = sheetUserMoved(
        useGraphStore.getState().selection,
      );
    };
    // The pointer the canvas saw last: the renderer finds the point under it
    // a few frames later, when its own event is gone.
    const lastPointer = { pointerType: "", buttons: 0 };
    const notePointer = (event: PointerEvent): void => {
      if (!event.isPrimary) return;
      lastPointer.pointerType = event.pointerType;
      lastPointer.buttons = event.buttons;
    };
    const fail = (lost = false) => {
      if (!active) return;
      active = false;
      projectionReadyRef.current = false;
      pendingReadyRef.current = null;
      onFailure(lost);
    };
    // Keep both luma pins in step with Cosmos: its renderer consumes this
    // device directly. The pane, not a page-wide shader log, owns errors.
    const canvas = document.createElement("canvas");
    const lost = () => fail(true);
    canvas.addEventListener("webglcontextlost", lost);
    const device = gpu.createDevice({
      type: "webgl",
      adapters: [webgl2Adapter],
      createCanvasContext: {
        canvas,
        autoResize: true,
        useDevicePixels: window.devicePixelRatio,
      },
      debugShaders: "never",
      onError: () => {
        // Linking can fail before the browser delivers the loss event.
        fail(canvas.getContext("webgl2")?.isContextLost());
        return true;
      },
    });
    const dispose = () => {
      canvas.removeEventListener("webglcontextlost", lost);
      canvas.remove();
      void device.then(
        (gpu) => gpu.destroy(),
        () => undefined,
      );
    };
    try {
      const config: GraphConfig = {
        ...(background === null ? {} : { backgroundColor: background }),
        ...graphRendererConfig({ total: inputRef.current?.total ?? 0 }),
        focusedPointRingColor: colorsRef.current.ring,
        onSimulationEnd: () => {
          settleLayoutRef.current?.();
        },
        // Every click counts at once: two quick clicks on a node are a
        // select and then a pin, never a wait to tell them apart.
        onPointClick: (index) => {
          const id = inputRef.current?.indexToId[index];
          if (id === undefined) return;
          applyStage(
            clickNode(currentStage(), id, useGraphStore.getState().isDrawn),
          );
        },
        onBackgroundClick: () => {
          applyStage(clickBackground(currentStage()));
        },
        onPointMouseOver: (index, position) => {
          const id = inputRef.current?.indexToId[index] ?? null;
          hoveredRef.current = id;
          if (id !== null) mapHover.over({ id, index, position }, lastPointer);
        },
        onPointMouseOut: () => {
          hoveredRef.current = null;
          mapHover.clear();
        },
        onZoomStart: (_event, userDriven) => {
          gestureStart = userDriven ? performance.now() : null;
          // The hover box stands beside its point: a camera move ends it.
          mapHover.clear();
          zoomStartLevelRef.current = cosmos.getZoomLevel();
          if (userDriven) stopSheetWait();
          const probe = probeRef.current;
          if (!probe || !userDriven) return;
          if (probe.startedAt === null) probe.startedAt = performance.now();
          probe.userDriven = true;
        },
        onZoom: (event, userDriven) => {
          if (userDriven && gestureStart !== null)
            showLinks(performance.now() - gestureStart);
          mapHover.clear();
          if (userDriven) placedRef.current = "moved";
          cameraRef.current = {
            x: event.transform.x,
            y: event.transform.y,
            k: event.transform.k,
          };
          // A moved camera moves every label; the pick is zoom-dependent BY
          // DESIGN, so the set itself is re-chosen, not merely translated.
          paintLabelsRef.current();
          const probe = probeRef.current;
          if (probe && userDriven) {
            probe.userDriven = true;
            if (probe.firstMoveAt === null) {
              probe.firstMoveAt = performance.now();
              cancelCameraProbeFrames();
              probeRaf1Ref.current = window.requestAnimationFrame(() => {
                probeRaf1Ref.current = null;
                if (probeRef.current !== probe) return;
                probeRaf2Ref.current = window.requestAnimationFrame(() => {
                  probeRaf2Ref.current = null;
                  if (probeRef.current !== probe) return;
                  probe.firstPaintAt = performance.now();
                  probe.durationMs = probe.firstPaintAt - probe.armedAt;
                });
              });
            }
          }
        },
        onZoomEnd: (_event, userDriven) => {
          gestureStart = null;
          showLinks(null);
          // A touch pinch never passes the wheel guard, so a zoom the reader
          // leaves past the ceiling is taken back to it, after the gesture.
          if (
            userDriven &&
            shouldSnapBack(zoomStartLevelRef.current, cosmos.getZoomLevel())
          ) {
            window.setTimeout(() => {
              if (active)
                cosmos.setZoomLevel(MAX_ZOOM, motionMs(CEILING_SNAP_MS), false);
            }, 0);
          }
          const probe = probeRef.current;
          if (!probe || !userDriven || probe.startedAt === null) return;
          probe.completedAt = performance.now();
          probe.userDriven = true;
        },
      };
      cosmos = gpu.createGraph(host, config, device);
    } catch {
      dispose();
      fail();
      return;
    }
    if (import.meta.env.DEV) {
      devRendererGenerationRef.current = mintDevRendererGeneration(
        import.meta.hot?.data,
      );
    }

    // Cosmos installs D3's native dblclick zoom on its child canvas. Two quick
    // clicks are a select and a pin, so a host capture listener blocks that
    // separate event before the canvas target while leaving both click
    // callbacks, pointer pan, and wheel untouched.
    const preventNativeDoubleClick = (event: MouseEvent): void => {
      event.preventDefault();
      event.stopPropagation();
    };
    host.addEventListener("dblclick", preventNativeDoubleClick, {
      capture: true,
    });
    host.addEventListener("pointerdown", stopSheetWait, { capture: true });
    // A press ends the hover box, whatever it then does.
    const endHover = (): void => mapHover.clear();
    host.addEventListener("pointerdown", endHover, { capture: true });
    // The renderer ends a hover on leave for a mouse alone; a pen that
    // leaves takes its box with it too.
    host.addEventListener("pointerleave", endHover);
    for (const type of ["pointermove", "pointerdown", "pointerup"] as const)
      host.addEventListener(type, notePointer, {
        capture: true,
        passive: true,
      });
    // The renderer finds the point under the pointer from moves alone, so a
    // pointer already resting where the map appears is sent on as a move at
    // the spot the browser gives with its arrival (moveFromOver).
    const sendOver = (event: PointerEvent): void => {
      const canvas = event.target;
      if (!(canvas instanceof HTMLCanvasElement)) return;
      const move = moveFromOver(event);
      if (move !== null)
        canvas.dispatchEvent(new PointerEvent("pointermove", move));
    };
    host.addEventListener("pointerover", sendOver, {
      capture: true,
      passive: true,
    });
    host.addEventListener("wheel", stopSheetWait, {
      capture: true,
      passive: true,
    });

    const removeZoomCeiling = installZoomCeiling(host, () =>
      cosmos.getZoomLevel(),
    );

    cosmosRef.current = cosmos;
    showProjectionLinks.current = (visible) => {
      projectionLinks = visible;
      showLinks(
        gestureStart === null ? null : performance.now() - gestureStart,
      );
    };
    void (async () => {
      try {
        await cosmos.ready;
        if (!active) return;
        const currentInput = inputRef.current;
        if (!currentInput) throw new Error("cosmos projection was unavailable");
        showProjectionLinks.current?.(currentInput.hasVisibleLinks);
        loadProjection(cosmos, currentInput);
        if (!active) return;
        // The first frame shows the seed cloud framed; the layout's own
        // settle frames the laid-out graph after.
        fitNow(
          cosmos,
          host,
          currentInput,
          currentInput.pointPositions,
          FIT_DURATION_MS,
          FIT_PADDING,
        );
        zoomGlideEndRef.current = performance.now() + FIT_DURATION_MS;
        uploadedInputRef.current = currentInput;
        readyRaf1Ref.current = window.requestAnimationFrame(() => {
          readyRaf1Ref.current = null;
          if (!active) return;
          // Cosmos schedules its draw before this frame callback. This is
          // submission, not GPU completion: never read pixels to time it.
          if (timing) {
            const first = graphMark("first draw");
            setStages((previous) => ({ ...previous, first }));
          }
          readyRaf2Ref.current = window.requestAnimationFrame(() => {
            readyRaf2Ref.current = null;
            if (!active) return;
            projectionReadyRef.current = true;
            setReadyGeneration((generation) => generation + 1);
            pendingReadyRef.current = () => {
              if (timing) {
                const settled = graphMark("settled");
                setStages((previous) => ({ ...previous, settled }));
              }
              onReady();
            };
            // The resting state is a laid-out graph, never the seed scatter.
            const start = timing && graphMark("layout setup");
            runLayoutRef.current?.();
            if (active && start !== undefined) {
              const setupMs = graphMark("layout started") - start;
              setStages((previous) => ({ ...previous, setupMs }));
            }
          });
        });
      } catch {
        fail();
      }
    })();

    return () => {
      active = false;
      showProjectionLinks.current = null;
      projectionReadyRef.current = false;
      settledRef.current = false;
      pendingReadyRef.current = null;
      uploadedInputRef.current = null;
      focusedNodeRef.current = null;
      cancelCameraProbeFrames();
      probeRef.current = null;
      host.removeEventListener("dblclick", preventNativeDoubleClick, {
        capture: true,
      });
      host.removeEventListener("pointerdown", stopSheetWait, { capture: true });
      host.removeEventListener("pointerdown", endHover, { capture: true });
      host.removeEventListener("pointerleave", endHover);
      for (const type of ["pointermove", "pointerdown", "pointerup"] as const)
        host.removeEventListener(type, notePointer, { capture: true });
      host.removeEventListener("pointerover", sendOver, { capture: true });
      host.removeEventListener("wheel", stopSheetWait, { capture: true });
      mapHover.clear();
      if (sheetTimerRef.current !== null) {
        window.clearTimeout(sheetTimerRef.current);
        sheetTimerRef.current = null;
      }
      removeZoomCeiling();
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
        settleTimerRef.current = null;
      }
      restingPositions.current = null;
      labelOrder.current = null;
      setLabels([]);
      if (readyRaf1Ref.current !== null) {
        window.cancelAnimationFrame(readyRaf1Ref.current);
        readyRaf1Ref.current = null;
      }
      if (readyRaf2Ref.current !== null) {
        window.cancelAnimationFrame(readyRaf2Ref.current);
        readyRaf2Ref.current = null;
      }
      try {
        if (cosmos.isReady) {
          cosmos.setConfigPartial({ enableSimulation: false });
          cosmos.stop();
        }
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        useGraphStore
          .getState()
          .setError(
            `Failed to stop graph renderer during cleanup: ${message}`,
            true,
          );
      } finally {
        if (cosmosRef.current === cosmos) cosmosRef.current = null;
        devRendererGenerationRef.current = null;
        try {
          cosmos.destroy();
        } finally {
          dispose();
        }
      }
    };
  }, [
    cancelCameraProbeFrames,
    onReady,
    onFailure,
    fitNow,
    mapHover,
    gpu,
    timing,
  ]);

  // Apply the mask before Cosmos draws another dense frame under the new count.
  useLayoutEffect(() => {
    const cosmos = cosmosRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      readyGeneration === 0
    )
      return;
    const previous = uploadedInputRef.current;
    if (previous === input) return;
    uploadedInputRef.current = input;
    if (previous?.lit !== input.lit)
      cosmos.setConfigPartial(linkFade(input.lit !== null));
    // The dense edge pass can cost several frames. Let the points appear
    // first when clearing the kind mask, without replacing the link buffers.
    const restore =
      input === projection &&
      previous?.links === input.links &&
      input.hasVisibleLinks;
    const show = showProjectionLinks.current;
    show?.(input.hasVisibleLinks && !restore);
    updateProjection(cosmos, input, previous ?? undefined);
    if (!restore) return;
    const frame = window.requestAnimationFrame(() => show?.(true));
    return () => window.cancelAnimationFrame(frame);
  }, [input, projection, readyGeneration]);

  // New data ends the hover box: its point may be gone or drawn otherwise.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new input is new data.
  useEffect(() => {
    mapHover.clear();
  }, [mapHover, input]);

  // The shown box's chain is lit by its links alone, as a selection lights
  // them, and only while nothing is selected; its end puts back the links
  // of the picture as it stands.
  const hoverLitRef = useRef(false);
  const hoverId = hoverShown?.point.id ?? null;
  useEffect(() => {
    const cosmos = cosmosRef.current;
    const current = inputRef.current;
    if (!cosmos?.isReady || current === null) return;
    if (hoverId !== null) {
      const lit = hoverLinks(
        graphRef.current,
        current,
        hoverId,
        colorsRef.current,
      );
      if (lit === null) return;
      hoverLitRef.current = true;
      cosmos.setConfigPartial(linkFade(true));
      cosmos.setLinkColors(lit.linkColors);
      cosmos.setLinkWidths(lit.linkWidths);
      cosmos.render(undefined, 0);
      return;
    }
    if (!hoverLitRef.current) return;
    hoverLitRef.current = false;
    cosmos.setConfigPartial(linkFade(current.lit !== null));
    cosmos.setLinkColors(current.linkColors);
    cosmos.setLinkWidths(current.linkWidths);
    cosmos.render(undefined, 0);
  }, [hoverId]);

  // The chain index is built once per graph and a hover or a click reads it.
  // Built after the map is drawn, off the first paint and the first hover; a
  // hover that comes sooner builds it itself. The idle callback's timeout runs
  // the build within a second even on a page that is never idle, which is
  // still after the first frames. Without idle callbacks (the Mac app) the
  // build waits for the layout to settle, so its one long task lands on a map
  // at rest, not on the layout's first frames.
  useEffect(() => {
    if (readyGeneration === 0) return;
    const build = (): void => {
      chainIndexOf(graph);
    };
    const when = chainBuildTime(
      typeof window.requestIdleCallback === "function",
      settledRef.current,
    );
    if (when === "idle") {
      const idle = window.requestIdleCallback(build, { timeout: 1000 });
      return () => window.cancelIdleCallback(idle);
    }
    let timer: number | null = null;
    const start = (): void => {
      timer = window.setTimeout(build, 0);
    };
    if (when === "now") start();
    else afterSettleRef.current = start;
    return () => {
      if (afterSettleRef.current === start) afterSettleRef.current = null;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [graph, readyGeneration]);

  // Esc ends the hover box while the keys are on the canvas or on nothing,
  // before the canvas's own keys step back; it is listened for only while a
  // box shows. An open bar box takes Esc first, and a field, a dialog or
  // another tab keeps its own.
  const hoverOpen = hoverShown !== null && barBoxOpen === null;
  useEffect(() => {
    if (!hoverOpen) return;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (!hoverTakesEsc(event, hostRef.current)) return;
      event.preventDefault();
      mapHover.clear();
    };
    window.addEventListener("keydown", onKeyDown, { capture: true });
    return () =>
      window.removeEventListener("keydown", onKeyDown, { capture: true });
  }, [hoverOpen, mapHover]);

  // Every graph colour is read from the theme, so a theme changed under a live
  // renderer is read again: the canvas colour here, the point and link colours
  // through `colors`, which reprojects. A theme switch writes `color-scheme`
  // and the colour variables into the root's `style` and swaps its light/dark
  // `class`; watching `style` also catches a switch between two themes of the
  // same mode, where only the variables change.
  // Any other style write on the root (the app zoom per step, the phone's
  // viewport sizes) leaves the colour variables alone, so it resolves nothing.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null || readyGeneration === 0) return;
    let signature: string | null = null;
    const syncTheme = (): void => {
      const read = rootThemeSignature();
      if (read === signature) return;
      signature = read;
      const next = readRootGraphColors(canvasResolver() ?? undefined);
      setColors((prev) => (sameGraphColors(prev, next) ? prev : next));
      const cosmos = cosmosRef.current;
      if (!cosmos?.isReady) return;
      // The theme's own token, never the host's computed colour: the renderer
      // writes its background inline on the host, so reading it back keeps
      // the old theme's colour.
      const background = next.background;
      if (background === null) return;
      cosmos.setConfigPartial({ backgroundColor: background });
      cosmos.render(undefined, 0);
    };
    const observer = new MutationObserver(syncTheme);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style"],
    });
    syncTheme();
    return () => observer.disconnect();
  }, [readyGeneration]);

  // The focus ring is the theme's foreground, so it follows the theme too.
  useEffect(() => {
    const cosmos = cosmosRef.current;
    if (!cosmos?.isReady || readyGeneration === 0) return;
    cosmos.setConfigPartial({ focusedPointRingColor: colors.ring });
    cosmos.render(undefined, 0);
  }, [colors, readyGeneration]);

  // Selection is a Cosmos config concern, independent from fold data uploads.
  useEffect(() => {
    focusedNodeRef.current = null;
    const shown = shownSelectionRef.current;
    shownSelectionRef.current = selection;
    const hold = pickAfterSelect(
      { placed: placedRef.current, picked: pickedRef.current },
      shown,
      selection,
    );
    placedRef.current = hold.placed;
    pickedRef.current = hold.picked;
    const cosmos = cosmosRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      readyGeneration === 0
    )
      return;
    focusedNodeRef.current = applySelectionFocus(cosmos, input, selection);
    paintLabels();
    const host = hostRef.current;
    // A cleared selection gives the view back: the whole graph, framed in one
    // move into the canvas the closed info box leaves free.
    if (refitsOnClear(shown, selection)) {
      sheetCheckedRef.current = null;
      pickFocusedRef.current = null;
      if (host !== null)
        fitNow(
          cosmos,
          host,
          input,
          cosmos.getPointPositions(),
          motionMs(FOCUS_DURATION_MS),
          FIT_PADDING,
        );
      return;
    }
    // A new selection's info box is measured while it is still loading, or
    // still shows the last selection's detail: a move on it aims above the
    // sheet's cap, and only the same selection checked again uses the box as
    // it is measured.
    const aimFor = (): ShownBox | null =>
      aimedBox({
        mounted: mountedBox(sheetRef.current),
        shown,
        target: selection,
        sheetGiven: sheetRef.current !== undefined,
      });
    const aimed = aimFor();
    let moved = false;
    const pending = pendingFocusRef.current;
    const pendingIndex = visiblePointIndex(input, pending);
    if (pending !== null && pendingIndex !== undefined) {
      pendingFocusRef.current = null;
      focusPoint(
        cosmos,
        host,
        aimed,
        pendingIndex,
        pickScaleOf(host),
        motionMs(FOCUS_DURATION_MS),
        layoutRef.current,
        { graph: graphRef.current, input },
      );
      zoomGlideEndRef.current = performance.now() + motionMs(FOCUS_DURATION_MS);
      placedRef.current = "pick";
      pickedRef.current = pending;
      moved = true;
    }
    // A key move keeps the zoom and pans only when the node is off screen or
    // under the info box: one move, into the part a person sees.
    const revealed = revealRef.current;
    const revealIndex = visiblePointIndex(input, revealed);
    revealRef.current = null;
    if (revealIndex !== undefined && host !== null) {
      const positions = cosmos.getPointPositions();
      const [x, y] = cosmos.spaceToScreenPosition([
        positions[revealIndex * 2],
        positions[revealIndex * 2 + 1],
      ]);
      const view = sheetViewOf(host, aimed ?? null, layoutRef.current);
      if (view !== null && sheetPan({ x, y }, view, 0) !== null) {
        focusPoint(
          cosmos,
          host,
          aimed,
          revealIndex,
          cosmos.getZoomLevel(),
          motionMs(FOCUS_DURATION_MS),
          layoutRef.current,
        );
        placedRef.current = "moved";
        moved = true;
      }
    }
    // The info box covers part of the canvas. A new selection the camera did
    // not just bring into view moves only when its node lies under the box;
    // the camera then pans it out from under the box, so a second tap finds
    // the node where the reader sees it. The pan comes at once, or, while a
    // zoom glide still runs, at its end.
    const picked = pickFocusedRef.current === selection;
    pickFocusedRef.current = null;
    const selectedIndex = visiblePointIndex(input, selection);
    const check = sheetCheck(
      sheetCheckedRef.current,
      selection,
      input.pinned,
      host !== null && selectedIndex !== undefined,
    );
    sheetCheckedRef.current = check.checked;
    if (
      !check.run ||
      moved ||
      picked ||
      host === null ||
      selectedIndex === undefined
    )
      return;
    if (sheetTimerRef.current !== null) {
      window.clearTimeout(sheetTimerRef.current);
      sheetTimerRef.current = null;
    }
    const wait = sheetCheckDelay(performance.now(), zoomGlideEndRef.current);
    if (wait === 0) {
      if (
        panAboveSheet(
          cosmos,
          host,
          aimed,
          selectedIndex,
          motionMs(FOCUS_DURATION_MS),
          layoutRef.current,
        )
      )
        placedRef.current = "moved";
      return;
    }
    const waiting = selection;
    sheetTimerRef.current = window.setTimeout(() => {
      sheetTimerRef.current = null;
      const current = inputRef.current;
      if (
        current === null ||
        current.pinned ||
        useGraphStore.getState().selection !== waiting
      )
        return;
      const index = visiblePointIndex(current, waiting);
      if (index === undefined) return;
      if (
        panAboveSheet(
          cosmos,
          host,
          aimFor(),
          index,
          motionMs(FOCUS_DURATION_MS),
          layoutRef.current,
        )
      )
        placedRef.current = "moved";
    }, wait);
  }, [input, paintLabels, readyGeneration, selection, fitNow]);

  // A pin frames its chain, once per pinned node, never past the zoom ceiling.
  useEffect(() => {
    if (!input.pinned) {
      framedPinRef.current = null;
      return;
    }
    const cosmos = cosmosRef.current;
    const host = hostRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      readyGeneration === 0 ||
      host === null ||
      framedPinRef.current === selection
    )
      return;
    framedPinRef.current = selection;
    fitNow(
      cosmos,
      host,
      input,
      cosmos.getPointPositions(),
      motionMs(FOCUS_DURATION_MS),
      FIT_PADDING,
    );
    zoomGlideEndRef.current = performance.now() + motionMs(FOCUS_DURATION_MS);
  }, [input, readyGeneration, selection, fitNow]);

  // A resized canvas, or a band change, frames the graph again once, at once,
  // as the camera was last placed ({@link reframeFor}): a fit again, a pick
  // placed again for the new size (a fit once its node is no longer drawn), or
  // the view kept with the selection in the part left free.
  const reframe = useCallback(() => {
    const cosmos = cosmosRef.current;
    const host = hostRef.current;
    const currentInput = inputRef.current;
    const now = frameKeyNow();
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      host === null ||
      currentInput === null ||
      now === null
    )
      return;
    const picked = pickedRef.current;
    const pickedIndex = visiblePointIndex(currentInput, picked);
    const move = reframeFor({
      settled: settledRef.current,
      last: frameKeyRef.current,
      now,
      placed: placedRef.current,
      pickedDrawn: pickedIndex !== undefined,
    });
    if (move === "none") return;
    if (move === "pick" && picked !== null && pickedIndex !== undefined) {
      frameKeyRef.current = now;
      focusPoint(
        cosmos,
        host,
        aimedBox({
          mounted: mountedBox(sheetRef.current),
          shown: shownSelectionRef.current,
          target: picked,
          sheetGiven: sheetRef.current !== undefined,
        }),
        pickedIndex,
        pickScaleOf(host),
        0,
        layoutRef.current,
        { graph: graphRef.current, input: currentInput },
      );
      return;
    }
    if (move === "fit") {
      fitNow(
        cosmos,
        host,
        currentInput,
        cosmos.getPointPositions(),
        0,
        FIT_PADDING,
      );
      return;
    }
    frameKeyRef.current = now;
    const index = visiblePointIndex(
      currentInput,
      useGraphStore.getState().selection,
    );
    if (index === undefined) return;
    panAboveSheet(
      cosmos,
      host,
      mountedBox(sheetRef.current),
      index,
      0,
      layoutRef.current,
      true,
    );
  }, [fitNow, frameKeyNow]);
  useEffect(() => {
    const host = hostRef.current;
    if (
      host === null ||
      readyGeneration === 0 ||
      typeof ResizeObserver === "undefined"
    )
      return;
    const observer = new ResizeObserver(() => reframe());
    observer.observe(host);
    return () => observer.disconnect();
  }, [readyGeneration, reframe]);
  // The band is read through `layoutRef`; naming it here runs this once per
  // band change, which may move the info box without resizing the canvas.
  useEffect(() => {
    if (layout.band !== undefined) reframe();
  }, [layout.band, reframe]);

  const focusNode = useCallback((id: string): boolean => {
    const cosmos = cosmosRef.current;
    const currentInput = inputRef.current;
    const index = currentInput?.idToIndex.get(id);
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      currentInput === null ||
      index === undefined
    )
      return false;
    if (!(currentInput.pointSizes[index] > 0)) {
      // A pick off the pinned chain drops the pin, and the point is drawn
      // with the next projection; a folded node stays off the canvas.
      if (!currentInput.pinned || foldHiddenRef.current.has(id)) return false;
      pendingFocusRef.current = id;
      return true;
    }
    // The pick comes before the info box renders for it: the move aims above
    // the box shown now only when it already shows this node, else above the
    // sheet's cap.
    const host = hostRef.current;
    focusPoint(
      cosmos,
      host,
      aimedBox({
        mounted: mountedBox(sheetRef.current),
        shown: shownSelectionRef.current,
        target: id,
        sheetGiven: sheetRef.current !== undefined,
      }),
      index,
      pickScaleOf(host),
      motionMs(FOCUS_DURATION_MS),
      layoutRef.current,
      { graph: graphRef.current, input: currentInput },
    );
    zoomGlideEndRef.current = performance.now() + motionMs(FOCUS_DURATION_MS);
    placedRef.current = "pick";
    pickedRef.current = id;
    pickFocusedRef.current = id;
    return true;
  }, []);

  useLayoutEffect(() => {
    if (!searchFocus) return;
    searchFocus.current = focusNode;
    return () => {
      searchFocus.current = null;
    };
  }, [searchFocus, focusNode]);

  // The store's pick from outside asks the canvas what it draws: while pinned,
  // that is the pinned chain.
  useEffect(() => {
    const { setDrawnTest } = useGraphStore.getState();
    setDrawnTest((id) => {
      const currentInput = inputRef.current;
      return (
        currentInput !== null &&
        visiblePointIndex(currentInput, id) !== undefined
      );
    });
    return () => setDrawnTest(null);
  }, []);

  // Whether a node can hold a pin: a node the filter left out of `graph` has
  // no chain to show; one inside a folded container is pinned and revealed.
  const pinReachOf = useCallback(
    (id: string): PinReach =>
      !graph.hasNode(id)
        ? "filtered"
        : foldHiddenRef.current.has(id)
          ? "folded"
          : "drawn",
    [graph],
  );
  useEffect(() => {
    const { setPinReach } = useGraphStore.getState();
    setPinReach(pinReachOf);
    return () => setPinReach(null);
  }, [pinReachOf]);

  // A pin holds only a selection whose chain is lit, so a pinned selection a
  // fold hides opens the folds above it, before the frame is painted.
  const { hidden: foldHidden, reveal: foldReveal } = fold;
  useLayoutEffect(() => {
    if (pinned && selection !== null && foldHidden.has(selection))
      foldReveal(selection);
  }, [foldHidden, foldReveal, pinned, selection]);

  // The graph's dependency levels, built on the first key that needs them.
  const levelsRef = useRef<{
    graph: HyllaGraph;
    levels: Int32Array;
    byLevel: Map<number, string[]>;
  } | null>(null);
  const levelsOf = useCallback(() => {
    if (levelsRef.current?.graph === graph) return levelsRef.current;
    const index = chainIndexOf(graph);
    const levels = dependencyLevels(index);
    const byLevel = new Map<number, string[]>();
    for (let i = 0; i < index.ids.length; i += 1) {
      const at = byLevel.get(levels[i]);
      if (at === undefined) byLevel.set(levels[i], [index.ids[i]]);
      else at.push(index.ids[i]);
    }
    levelsRef.current = { graph, levels, byLevel };
    return levelsRef.current;
  }, [graph]);

  // Esc has one owner: this window-level handler. The arrows and Enter act
  // when the canvas or the list of next steps has focus; Esc, P and F act
  // anywhere but where the reader is typing, and Esc also from the search box
  // once it has no query to clear ({@link graphIgnoresKey}).
  useEffect(() => {
    const drawn = (id: string): boolean => {
      const currentInput = inputRef.current;
      return (
        currentInput !== null &&
        visiblePointIndex(currentInput, id) !== undefined
      );
    };
    const where = (
      ids: readonly string[],
    ): Map<string, { x: number; y: number }> => {
      const out = new Map<string, { x: number; y: number }>();
      const cosmos = cosmosRef.current;
      const currentInput = inputRef.current;
      if (
        !cosmos?.isReady ||
        !projectionReadyRef.current ||
        currentInput === null
      )
        return out;
      const positions = cosmos.getPointPositions();
      for (const id of ids) {
        const index = currentInput.idToIndex.get(id);
        if (index === undefined) continue;
        const [x, y] = cosmos.spaceToScreenPosition([
          positions[index * 2],
          positions[index * 2 + 1],
        ]);
        if (Number.isFinite(x) && Number.isFinite(y)) out.set(id, { x, y });
      }
      return out;
    };
    const nav: StageNav = {
      // Under a pin, a step may lead to a folded chain member through the
      // stand-in link of the container drawn in its place.
      step: (id, dir) => {
        const currentInput = inputRef.current;
        const leads =
          currentInput?.pinned === true
            ? foldedLeads(currentInput, id)
            : new Set<string>();
        return stepItems(
          graph,
          id,
          dir,
          (step) => drawn(step) || leads.has(step),
        );
      },
      reach: pinReachOf,
      level: (id) => {
        const currentInput = inputRef.current;
        const index = currentInput?.idToIndex.get(id);
        return index === undefined || !drawn(id)
          ? undefined
          : levelsOf().levels[index];
      },
      atLevel: (level) =>
        (levelsOf().byLevel.get(level) ?? []).filter((id) => drawn(id)),
      where,
      // The top of the drawn graph, the highest on screen first.
      start: () => {
        const { byLevel } = levelsOf();
        const top = [...byLevel.keys()].sort((a, b) => b - a);
        for (const level of top) {
          const ids = (byLevel.get(level) ?? []).filter((id) => drawn(id));
          if (ids.length === 0) continue;
          const at = where(ids);
          return [...ids].sort(
            (a, b) =>
              (at.get(a)?.y ?? 0) - (at.get(b)?.y ?? 0) ||
              (at.get(a)?.x ?? 0) - (at.get(b)?.x ?? 0),
          )[0];
        }
        return null;
      },
    };
    const onKeyDown = (event: KeyboardEvent): void => {
      if (!canvasTakesKey(event, keyFromFrameRef.current, hostRef.current))
        return;
      if (event.key === "f" || event.key === "F") {
        const control = selectedFoldRef.current;
        if (!control.canFold) return;
        event.preventDefault();
        control.toggle();
        return;
      }
      const before = currentStage();
      const next = stageKey(before, event.key, nav);
      if (next === null) return;
      event.preventDefault();
      if (next.selection !== before.selection)
        revealRef.current = next.selection;
      applyStage(next);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [graph, levelsOf, pinReachOf]);

  // A list that closes takes focus with it; the canvas gets it back.
  const hadListRef = useRef(false);
  useEffect(() => {
    const had = hadListRef.current;
    hadListRef.current = list !== null;
    if (!had || list !== null) return;
    const active = document.activeElement;
    if (active === null || active === document.body)
      hostRef.current?.focus({ preventScroll: true });
  }, [list]);

  useEffect(() => {
    if (import.meta.env.VITE_GRAPH_INSPECTION_COMPARISON !== "true") return;
    const target = window as Window & {
      __hyllaInspectionCamera?: () => CameraState | null;
    };
    const observe = () =>
      projectionReadyRef.current && settledRef.current
        ? { ...cameraRef.current }
        : null;
    target.__hyllaInspectionCamera = observe;
    return () => {
      if (target.__hyllaInspectionCamera === observe)
        delete target.__hyllaInspectionCamera;
    };
  }, []);

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    const target = window as CosmosWindow;
    const seam: HyllaCosmosSeam = {
      get ready() {
        return projectionReadyRef.current && settledRef.current;
      },
      get rendererGeneration() {
        return devRendererGenerationRef.current ?? -1;
      },
      get nodeCount() {
        return cosmosRef.current?.graph.pointsNumber ?? 0;
      },
      get hoveredNodeId() {
        return hoveredRef.current;
      },
      get focusedNodeId() {
        return focusedNodeRef.current;
      },
      hasChildren(id) {
        return graph.hasNode(id) && graph.getNodeAttribute(id, "hasChildren");
      },
      hasVisibleNeighbor(id) {
        const currentInput = inputRef.current;
        return (
          currentInput !== null &&
          graph.hasNode(id) &&
          graph
            .neighbors(id)
            .some(
              (neighbor) =>
                visiblePointIndex(currentInput, neighbor) !== undefined,
            )
        );
      },
      getVisiblePointCandidates(requirement) {
        const cosmos = cosmosRef.current;
        const currentInput = inputRef.current;
        const host = hostRef.current;
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          currentInput === null ||
          host === null
        )
          return [];
        const bounds = host.getBoundingClientRect();
        const positions = cosmos.getPointPositions();
        // Cosmos hover keeps the LAST point whose own screen radius covers the
        // cursor, and points draw in ascending index order, so the highest index
        // wins every overlap. Descending order therefore reaches the addressable
        // points first.
        const drawn: DrawnPoint[] = [];
        let cell = 1;
        for (let index = currentInput.total - 1; index >= 0; index -= 1) {
          if (!(currentInput.pointSizes[index] > 0)) continue;
          const spaceX = positions[index * 2];
          const spaceY = positions[index * 2 + 1];
          if (!Number.isFinite(spaceX) || !Number.isFinite(spaceY)) continue;
          const [x, y] = cosmos.spaceToScreenPosition([spaceX, spaceY]);
          if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
          // Cosmos hover-tests half the drawn diameter, and spaceToScreenRadius
          // doubles its argument before applying the same zoom clamp.
          const radius = cosmos.spaceToScreenRadius(
            (cosmos.getPointRadiusByIndex(index) ?? 0) / 2,
          );
          if (!Number.isFinite(radius)) continue;
          if (radius > cell) cell = radius;
          drawn.push({ index, x, y, radius });
        }
        // Cell >= the widest occluding reach keeps the 3x3 lookup exhaustive.
        cell += PICK_PROBE_CLEARANCE_PX;
        const buckets = new Map<string, DrawnPoint[]>();
        const keyAt = (x: number, y: number): string =>
          `${Math.floor(x / cell)}:${Math.floor(y / cell)}`;
        for (const point of drawn) {
          const key = keyAt(point.x, point.y);
          const bucket = buckets.get(key);
          if (bucket === undefined) buckets.set(key, [point]);
          else bucket.push(point);
        }
        const overdrawn = (
          point: DrawnPoint,
          x: number,
          y: number,
        ): boolean => {
          const column = Math.floor(x / cell);
          const row = Math.floor(y / cell);
          for (let dx = -1; dx <= 1; dx += 1) {
            for (let dy = -1; dy <= 1; dy += 1) {
              const bucket = buckets.get(`${column + dx}:${row + dy}`);
              if (bucket === undefined) continue;
              for (const other of bucket) {
                if (other.index <= point.index) continue;
                if (
                  Math.hypot(other.x - x, other.y - y) <
                  other.radius + PICK_PROBE_CLEARANCE_PX
                )
                  return true;
              }
            }
          }
          return false;
        };
        // The center is preferred but a later-drawn point may cover it, so the
        // point's own disc is probed until a cursor position resolves back to it.
        const addressable = (point: DrawnPoint): [number, number] | null => {
          for (const ring of PICK_PROBE_RINGS) {
            const reach = point.radius * ring;
            for (let step = 0; step < PICK_PROBE_DIRECTIONS; step += 1) {
              const angle = (step / PICK_PROBE_DIRECTIONS) * Math.PI * 2;
              const x = point.x + Math.cos(angle) * reach;
              const y = point.y + Math.sin(angle) * reach;
              if (
                !overdrawn(point, x, y) &&
                pointerReachesHost(host, bounds.x + x, bounds.y + y)
              )
                return [x, y];
              if (ring === 0) break;
            }
          }
          return null;
        };
        const candidates: { id: string; x: number; y: number }[] = [];
        for (const point of drawn) {
          if (candidates.length >= DEV_PICK_CANDIDATE_LIMIT) break;
          if (
            point.x < bounds.width * 0.18 ||
            point.x > bounds.width * 0.72 ||
            point.y < bounds.height * 0.25 ||
            point.y > bounds.height * 0.78
          )
            continue;
          const id = currentInput.indexToId[point.index];
          if (id === undefined || !graph.hasNode(id)) continue;
          const matches =
            requirement === "foldable"
              ? graph.getNodeAttribute(id, "hasChildren")
              : graph
                  .neighbors(id)
                  .some(
                    (neighbor) =>
                      visiblePointIndex(currentInput, neighbor) !== undefined,
                  );
          if (!matches) continue;
          const cursor = addressable(point);
          if (cursor === null) continue;
          candidates.push({
            id,
            x: bounds.x + cursor[0],
            y: bounds.y + cursor[1],
          });
        }
        return candidates;
      },
      getCamera() {
        return { ...cameraRef.current };
      },
      getPointIndex(id) {
        return inputRef.current?.idToIndex.get(id) ?? null;
      },
      getPointPosition(id) {
        const cosmos = cosmosRef.current;
        const index = inputRef.current?.idToIndex.get(id);
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          index === undefined
        )
          return null;
        const positions = cosmos.getPointPositions();
        const x = positions[index * 2];
        const y = positions[index * 2 + 1];
        return Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
      },
      getPointScreenPosition(id) {
        const cosmos = cosmosRef.current;
        const index = inputRef.current?.idToIndex.get(id);
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          index === undefined
        )
          return null;
        const positions = cosmos.getPointPositions();
        const x = positions[index * 2];
        const y = positions[index * 2 + 1];
        if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
        const [screenX, screenY] = cosmos.spaceToScreenPosition([x, y]);
        if (!Number.isFinite(screenX) || !Number.isFinite(screenY)) return null;
        return { x: screenX, y: screenY };
      },
      readSelectionStyle(id) {
        const cosmos = cosmosRef.current;
        const currentInput = inputRef.current;
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          currentInput === null ||
          !graph.hasNode(id)
        )
          return null;
        const selectedIndex = visiblePointIndex(currentInput, id);
        if (selectedIndex === undefined) return null;
        const pointColors = cosmos.getPointColors();
        const linkColors = cosmos.getLinkColors();
        const selectedColor = colorAt(pointColors, selectedIndex);
        if (selectedColor === null) return null;

        const neighbors = new Set(graph.neighbors(id));
        let neighborId: string | null = null;
        for (const candidate of neighbors) {
          if (visiblePointIndex(currentInput, candidate) !== undefined) {
            neighborId = candidate;
            break;
          }
        }
        // "Unrelated" is off the chain of `id`, the same chain a click on it
        // lights, whether or not it is selected now.
        const chainIndex = chainIndexOf(graph);
        const hiddenMask = new Uint8Array(currentInput.total);
        for (let i = 0; i < currentInput.total; i += 1)
          if (!(currentInput.pointSizes[i] > 0)) hiddenMask[i] = 1;
        const chain = walkChain(chainIndex, selectedIndex);
        const onChain = drawnChainMembers(chainIndex, chain, hiddenMask);
        let unrelatedId: string | null = null;
        for (let i = 0; i < currentInput.total && unrelatedId === null; i += 1)
          if (onChain[i] !== 1 && hiddenMask[i] !== 1)
            unrelatedId = currentInput.indexToId[i];

        const pointSample = (
          sampleId: string | null,
        ): PointStyleSample | null => {
          if (sampleId === null) return null;
          const index = visiblePointIndex(currentInput, sampleId);
          if (index === undefined) return null;
          const color = colorAt(pointColors, index);
          return color === null ? null : { id: sampleId, index, color };
        };

        // Emitted links follow the graph's edge order with hidden ends
        // dropped, and under a pin every link off the pinned chain dropped,
        // so the edge behind each link is found by skipping those.
        const pinnedIndex = currentInput.pinned
          ? visiblePointIndex(currentInput, useGraphStore.getState().selection)
          : undefined;
        const pinChain =
          pinnedIndex === undefined ? null : walkChain(chainIndex, pinnedIndex);
        let incidentLink: LinkStyleSample | null = null;
        let unrelatedLink: LinkStyleSample | null = null;
        let linkIndex = 0;
        for (
          let edgeIndex = 0;
          edgeIndex < chainIndex.edgeUpper.length;
          edgeIndex += 1
        ) {
          const upper = chainIndex.edgeUpper[edgeIndex];
          const lower = chainIndex.edgeLower[edgeIndex];
          if (hiddenMask[upper] === 1 || hiddenMask[lower] === 1) continue;
          if (pinChain !== null && !edgeLit(pinChain, upper, lower)) continue;
          const color = colorAt(linkColors, linkIndex);
          if (color !== null) {
            if (upper === selectedIndex || lower === selectedIndex) {
              incidentLink ??= { index: linkIndex, color };
            } else if (!edgeLit(chain, upper, lower)) {
              unrelatedLink ??= { index: linkIndex, color };
            }
          }
          linkIndex += 1;
          if (incidentLink !== null && unrelatedLink !== null) break;
        }

        return {
          pointColorCount: pointColors.length,
          linkCount: currentInput.linkCount,
          linkColorCount: linkColors.length,
          selected: { id, index: selectedIndex, color: selectedColor },
          neighbor: pointSample(neighborId),
          unrelated: pointSample(unrelatedId),
          incidentLink,
          unrelatedLink,
        };
      },
      armCameraProbe(action) {
        cancelCameraProbeFrames();
        probeRef.current = {
          action,
          armedAt: performance.now(),
          startedAt: null,
          firstMoveAt: null,
          firstPaintAt: null,
          completedAt: null,
          durationMs: null,
          userDriven: false,
        };
      },
      readCameraProbe() {
        return probeRef.current ? { ...probeRef.current } : null;
      },
    };
    target.__hyllaCosmos = seam;
    return () => {
      cancelCameraProbeFrames();
      probeRef.current = null;
      focusedNodeRef.current = null;
      if (target.__hyllaCosmos === seam) delete target.__hyllaCosmos;
    };
  }, [cancelCameraProbeFrames, graph]);

  // In a frame the place a box is put in gives its look, so what it holds
  // drops its own border.
  const floating = !framed;
  const statusBox = (
    <div
      className={
        floating
          ? "rounded-md border bg-background/90 px-3 py-2 text-foreground shadow-sm backdrop-blur"
          : "text-small text-foreground"
      }
      data-testid="graph-hud"
    >
      {/* `role="status"` carries an implicit `aria-atomic="true"`, so the
                WHOLE region is re-announced on any change. The disclosure sits
                OUTSIDE it: opening one must not re-read every count. */}
      <div role="status" aria-label="Graph status">
        <p data-testid="graph-rendered-count">rendered: {input.total}</p>
        <p data-testid="graph-visible-count">visible: {input.visibleCount}</p>
        <p data-testid="graph-folded-count">folded: {fold.foldedCount}</p>
        <p data-testid="graph-hidden-count">hidden: {input.hiddenCount}</p>
        {/* NOT the `hidden` line above: that one counts nodes this view HAS
                  and folded away, and is literally true for what it measures.
                  This counts nodes the view never received at all — merging the
                  two would bury the larger number inside the smaller one's
                  label. */}
        <p data-testid="graph-not-drawn">
          not drawn:{" "}
          <span data-testid="graph-not-drawn-nodes">{notDrawnNodes} nodes</span>
          {" · "}
          <span data-testid="graph-not-drawn-edges">{notDrawnEdges} edges</span>
        </p>
        <p className="truncate" data-testid="graph-selection">
          selected: {selection ?? "none"}
        </p>
        {/* A pin hides what is off its chain; it says so, and how to
                      bring it back. */}
        {input.pinned && (
          <p data-testid="graph-pin">
            pinned: {input.pinnedOutCount} hidden off the chain · Esc shows them
          </p>
        )}
        {layingOut && <p data-testid="graph-layout-state">laying out…</p>}
      </div>
      {timing && timing.header !== undefined && timing.body !== undefined && (
        <Fold title="Load times" className="pointer-events-auto mt-1">
          <p>Time since request</p>
          <p>Header: {Math.round(timing.header - timing.asked)} ms</p>
          <p>
            Body:{" "}
            {timing.cached
              ? "reused"
              : `${Math.round(timing.body - timing.asked)} ms`}
          </p>
          {stages.projected !== undefined && (
            <p>Projected: {Math.round(stages.projected - timing.asked)} ms</p>
          )}
          {stages.first !== undefined && (
            <p>First draw: {Math.round(stages.first - timing.asked)} ms</p>
          )}
          {stages.settled !== undefined && (
            <p>Settled: {Math.round(stages.settled - timing.asked)} ms</p>
          )}
          {stages.setupMs !== undefined && (
            <p className="mt-1">
              Layout setup paused the page for {Math.round(stages.setupMs)} ms.
              You can filter while points move.
            </p>
          )}
          {preparationMs !== undefined && (
            <p className="mt-1">
              Original preparation: {Math.round(preparationMs)} ms
            </p>
          )}
        </Fold>
      )}
      {notDrawnByKind.length > 0 && (
        <Fold
          title="Why not drawn?"
          className="pointer-events-auto relative mt-1"
          labelClassName="text-muted-foreground"
          testId="graph-not-drawn-detail"
        >
          {/* Floating over the canvas (no frame) it opens SIDEWAYS into
                    empty canvas so the box does not grow up over what is above
                    it. In a frame's column or box the body stays in flow. */}
          <div
            className={
              floating
                ? "absolute bottom-0 left-full ml-2 w-56 rounded-md border bg-background/95 px-3 py-2 shadow-sm backdrop-blur"
                : undefined
            }
          >
            <KindsNotDrawn byKind={notDrawnByKind} />
            {excluded !== null && (
              <>
                <p className="mt-1">Edges, by reason:</p>
                <EdgesByReason excluded={excluded} />
              </>
            )}
            {/* The backend counts open windows only, so "in the corpus"
                      here would promise a history neither number covers. */}
            <p className="mt-1 text-muted-foreground">Current nodes only.</p>
          </div>
        </Fold>
      )}
    </div>
  );
  const legend = (
    <div
      className={
        floating
          ? legendClassName(false)
          : "flex flex-col text-small text-foreground"
      }
      data-testid="graph-legend"
    >
      {/* A real heading, not an aria-label on a div: the name a screen
                reader gets is then the same words a reader sees. In a frame
                the box's place draws the one heading. */}
      {floating && (
        <h2 className="font-normal text-muted-foreground">Colour = kind</h2>
      )}
      {legendShown.map((entry) => (
        <p key={entry.kind} className="flex items-center gap-1.5">
          <span
            aria-hidden="true"
            className="inline-block size-2 shrink-0 rounded-full"
            style={{ backgroundColor: entry.color }}
          />
          <span className="truncate">{shortKind(entry.kind)}</span>
          <span className="ml-auto text-muted-foreground">{entry.count}</span>
        </p>
      ))}
      {legendRest > 0 && (
        // The swatch is the point: the remainder is not unlabelled, it
        // is the one colour on the canvas this row names.
        <p
          className="flex items-center gap-1.5 text-muted-foreground"
          data-testid="graph-legend-rest"
        >
          <span
            aria-hidden="true"
            className="inline-block size-2 shrink-0 rounded-full"
            style={{ backgroundColor: colors.other }}
          />
          <span className="truncate">{legendRest} more kinds</span>
          <span className="ml-auto">{legendRestCount}</span>
        </p>
      )}
      <p className="text-muted-foreground">Faded = no summary yet</p>
    </div>
  );
  const layoutButton = (
    <ToolButton
      floating={floating}
      onClick={runLayout}
      // Never disabled: cosmos.gl documents start() on a running
      // simulation as a reheat, so a second press is safe — and a control
      // that goes dead for seconds with no reason given is worse.
      aria-busy={layingOut}
      data-testid="graph-refine-layout"
    >
      {/* Label is STATE-FREE on purpose: progress belongs in the status
        block above, and a label that swaps mid-run re-renders this node —
        which silently undid the a11y control's own mutation. */}
      Lay out again
    </ToolButton>
  );
  const foldButton = (
    <ToolButton
      floating={floating}
      onClick={selectedFold.toggle}
      disabled={!selectedFold.canFold}
      aria-pressed={selectedFold.isFolded}
      aria-label={selectedFoldLabel(selectedFold.isFolded)}
      aria-keyshortcuts="F"
      data-testid="graph-fold-selected"
    >
      {selectedFoldLabel(selectedFold.isFolded)}
      {/* The key, in sight; the name says it already (`aria-keyshortcuts`). */}
      <Kbd aria-hidden="true" className="ml-1.5">
        F
      </Kbd>
    </ToolButton>
  );

  const hoverRef = useRef<HTMLDivElement>(null);
  const [hoverSize, setHoverSize] = useState({ w: 0, h: 0 });
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new box or new words change its size.
  useLayoutEffect(() => {
    const el = hoverRef.current;
    if (el === null) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    setHoverSize((s) => (s.w === w && s.h === h ? s : { w, h }));
  }, [hoverShown]);
  const hoverStyle =
    hoverShown === null
      ? undefined
      : {
          ...mapHoverPlace(
            hoverShown.target,
            hoverSize,
            hoverShown.room,
            HOVER_GAP_PX,
            hoverShown.cover,
          ),
          // Above the names, below the panels.
          zIndex: 6,
        };

  return (
    <>
      <div
        ref={hostRef}
        // The canvas is one keyboard-operated region, and a screen reader
        // passes its keys through.
        role="application"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the keys act on the canvas only once it has focus
        tabIndex={0}
        aria-label="Graph"
        aria-describedby={keyHintId}
        className="absolute inset-0 bg-background focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
        data-testid="cosmos-graph"
      />
      <p id={keyHintId} className="sr-only">
        Click a node to select it, click it again or press Enter to pin it. Left
        arrow goes up one edge, right arrow down one edge, up and down arrows
        stay on the same level. P pins or unpins, F folds, Escape steps back.
      </p>
      {/* Names ride ABOVE the canvas in the DOM: cosmos.gl draws points and
          links and nothing else (Context7 /cosmosgl/graph, `renderFrame`). */}
      <div
        className="pointer-events-none absolute inset-0 z-[5] overflow-hidden"
        aria-hidden="true"
        data-testid="graph-labels"
      >
        {labels.map((label) => (
          <span
            key={label.index}
            data-testid="graph-label"
            data-pinned={label.pinned}
            // Width is a BACKSTOP, not the cut: `labelText` already bounds the
            // string, so a clip here would silently drop the tail that names
            // the node — which is the whole reason the cut lives in code.
            className={LABEL_CLASS}
            style={{ left: label.x, top: label.y }}
          >
            {label.text}
          </span>
        ))}
      </div>
      {hoverShown !== null && hoverStyle !== undefined && (
        <HoverBox
          ref={hoverRef}
          name={hoverShown.title}
          detail={hoverShown.detail}
          style={hoverStyle}
        />
      )}
      {comparison && (
        <fieldset
          className="absolute left-3 top-3 z-20 flex min-w-0 gap-2"
          aria-label="Graph panels"
        >
          {(["search", "concepts", "hud"] as const).map((panel) => (
            <button
              key={panel}
              type="button"
              aria-expanded={comparisonPanels[panel]}
              className="min-h-11 rounded-sm border border-border bg-background px-3 text-foreground focus-visible:outline-2 focus-visible:outline-ring"
              onClick={() =>
                setComparisonPanels((current) => ({
                  ...current,
                  [panel]: !current[panel],
                }))
              }
            >
              {panel === "search"
                ? "Search"
                : panel === "concepts"
                  ? "Concepts"
                  : "HUD"}
            </button>
          ))}
        </fieldset>
      )}
      {!searchFocus && (!comparison || comparisonPanels.search) && (
        <InHost part="search">
          <SearchPane focusNode={focusNode} inBar={framed} />
        </InHost>
      )}
      {framed ? (
        /* In a frame each box is drawn into its host, which the frame puts
          in the wide band's docked column or behind the bar's button. */
        <>
          <ConceptPane focusNode={focusNode} />
          <InHost part="status">
            <div id={barBoxId("status")} className="flex flex-col gap-2">
              {statusBox}
              {layoutButton}
              {layout.band === "wide" && foldButton}
            </div>
          </InHost>
          <InHost part="legend">
            <div id={barBoxId("legend")}>{legend}</div>
          </InHost>
        </>
      ) : (
        /* With no frame (the inspection preview) the concept pane floats at
          the left and the status column at the bottom left, in corners that
          never meet. */
        <>
          {(!comparison || comparisonPanels.concepts) && (
            <ConceptPane focusNode={focusNode} />
          )}
          {(!comparison || comparisonPanels.hud) && (
            <div className="pointer-events-none absolute bottom-3 left-3 z-10 flex max-w-[15rem] flex-col gap-1 text-small">
              {statusBox}
              {legend}
              {layoutButton}
              {foldButton}
            </div>
          )}
        </>
      )}
    </>
  );
}
