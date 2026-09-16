import { BUCKET_ANSI, EDGE_ANSI, NEUTRAL_ANSI, onThemeChange, resolveVar } from "./theme.js";
import { seedDisc } from "./layout.js";
import { parseGraphData } from "./types.js";
import type { GraphData, GraphEdge, GraphHandlers, GraphNode } from "./types.js";

// ---------------------------------------------------------------------------
// cosmos.gl UMD surface. Typed from the shipped dist/index.d.ts, narrowed to what
// this module calls, because index.html loads the self-contained bundle as a global.
// ---------------------------------------------------------------------------

type RGBA = [number, number, number, number];

interface CosmosConfig {
  backgroundColor?: string;
  spaceSize?: number;
  enableSimulation?: boolean;
  rescalePositions?: boolean;
  fitViewOnInit?: boolean;
  fitViewPadding?: number;
  pointDefaultSize?: number;
  pointOpacity?: number;
  pointSizeScale?: number;
  pointGreyoutOpacity?: number;
  pointGreyoutColor?: string | RGBA;
  scalePointsOnZoom?: boolean;
  renderLinks?: boolean;
  linkDefaultArrows?: boolean;
  linkArrowsSizeScale?: number;
  linkOpacity?: number;
  linkGreyoutOpacity?: number;
  linkWidthScale?: number;
  linkVisibilityDistanceRange?: number[];
  linkVisibilityMinTransparency?: number;
  scaleLinksOnZoom?: boolean;
  linkBlending?: boolean;
  curvedLinks?: boolean;
  highlightedPointIndices?: number[];
  highlightedLinkIndices?: number[];
  outlinedPointIndices?: number[];
  outlinedPointRingColor?: string | RGBA;
  focusedPointIndex?: number;
  hoveredPointCursor?: string;
  renderHoveredPointRing?: boolean;
  hoveredPointRingColor?: string | RGBA;
  enableDrag?: boolean;
  enableZoom?: boolean;
  simulationDecay?: number;
  simulationGravity?: number;
  simulationCenter?: number;
  simulationRepulsion?: number;
  simulationRepulsionTheta?: number;
  simulationLinkSpring?: number;
  simulationLinkDistance?: number;
  simulationLinkDistRandomVariationRange?: number[];
  simulationFriction?: number;
  simulationCluster?: number;
  simulationCollision?: number;
  simulationCollisionRadius?: number | undefined;
  simulationCollisionPadding?: number;
  onPointClick?: (index: number, pointPosition: [number, number], event: MouseEvent) => void;
  onBackgroundClick?: (event: MouseEvent) => void;
  onPointMouseOver?: (index: number, pointPosition: [number, number]) => void;
  onPointMouseOut?: () => void;
  onZoom?: () => void;
  onSimulationEnd?: () => void;
}

declare class CosmosGraph {
  constructor(div: HTMLDivElement, config?: CosmosConfig);
  setConfigPartial(config: CosmosConfig): void;
  setPointPositions(pointPositions: Float32Array, dontRescale?: boolean): void;
  setPointColors(pointColors: Float32Array): void;
  setPointSizes(pointSizes: Float32Array): void;
  setPointClusters(pointClusters: (number | undefined)[]): void;
  setClusterPositions(clusterPositions: (number | undefined)[]): void;
  setLinks(links: Float32Array): void;
  setLinkColors(linkColors: Float32Array): void;
  setLinkWidths(linkWidths: Float32Array): void;
  setLinkArrows(linkArrows: boolean[]): void;
  render(simulationAlpha?: number, transitionDuration?: number): void;
  start(alpha?: number): void;
  pause(): void;
  getPointPositions(): number[];
  zoomToPointByIndex(
    index: number,
    duration?: number,
    scale?: number,
    canZoomOut?: boolean,
    enableSimulation?: boolean,
  ): void;
  fitView(duration?: number, padding?: number, enableSimulation?: boolean): void;
  zoom(value: number, duration?: number, enableSimulation?: boolean): void;
  getZoomLevel(): number;
  getNeighboringPointIndices(pointIndices: number | number[]): number[];
  getConnectedLinkIndices(pointIndices: number | number[]): number[];
  spaceToScreenPosition(spacePosition: [number, number]): [number, number];
  destroy(): void;
}

declare global {
  interface Window {
    Cosmos?: { Graph: typeof CosmosGraph };
  }
}

// ---------------------------------------------------------------------------
// Encoding. Every colour resolves from the active theme at paint time, so a theme
// switch recolours the canvas; a literal here would survive the switch and lie.
// ---------------------------------------------------------------------------

/** These four are what a human has to act on; they get size and an outline as well as hue. */
const ATTENTION_BUCKETS: ReadonlySet<string> = new Set(["stuck", "capped", "repair", "investigate"]);

/** A failed node wants a human whether or not a bucket claimed it yet. */
const ATTENTION_STATUS: ReadonlySet<string> = new Set(["failed"]);

/**
 * Bucket answers "what does this need from you", and most of a cascade needs nothing — measured
 * at 198 of 203 in one scope, which is a grey drawing if bucket is the only hue. So the SECOND
 * type axis paints the rest: kind is what the node IS, and it varies everywhere bucket does not.
 * Bucketed nodes keep the board's hue, so the two views never disagree about a node a human owes
 * work to. Slots are chosen off the bright ramp that BUCKET_ANSI leaves free, and where the two
 * do meet (seal) they mean the same thing.
 */
const KIND_ANSI: Readonly<Record<string, string>> = {
  build: "--terminal-ansi-white",
  plan: "--terminal-ansi-bright-magenta",
  "qa-proof": "--terminal-ansi-bright-green",
  "qa-falsification": "--terminal-ansi-bright-red",
  seal: "--terminal-ansi-bright-blue",
};

/** Only an edge that means something directional earns an arrowhead. */
const DIRECTED_EDGE_KINDS: ReadonlySet<string> = new Set(["blocked_by", "parent", "supersedes"]);

const NO_BUCKET = "(none)";
/** Successive multiples never repeat an angle, so cluster targets never stack. */
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const SPACE_SIZE = 4096;
const DEFAULT_DEPTH = 2;
const MAX_DEPTH = 8;
const DOUBLE_CLICK_MS = 320;

/**
 * Edges are the RELATION, never the subject. `blocked_by` outnumbers every other kind here, so a
 * ramp that rewards direction alone paints the whole drawing in one hue and buries the node
 * colours the rulings put the meaning in.
 */
const EDGE_ALPHA_DIRECTED = 0.5;
const EDGE_ALPHA_PLAIN = 0.4;
const LINK_OPACITY = 0.62;
/**
 * Length separates a relation a reader can follow from the wash: a short edge joins two nodes
 * that are on screen together, one spanning the viewport joins nothing visible.
 *
 * The band is a FRACTION OF THE VIEWPORT, resolved at each fit, because cosmos measures it in
 * SCREEN pixels while the thing being judged is a fixed length in space. The fit makes those two
 * agree — it frames the same drawing into whatever viewport it has — so a phone and a desktop see
 * the same edges survive, which a pair of fixed pixel bounds cannot deliver.
 */
const LINK_FADE_VIEWPORT_FRACTION: readonly [number, number] = [0.06, 0.55];
const LINK_FADE_FLOOR = 0.1;

/**
 * Repulsion spreads, the link spring pulls a neighbourhood back together, and collision stops
 * the two cancelling into a blob — that trio is what makes the settled drawing round and
 * clustered rather than a tower or a hairball. Nothing here pins an axis.
 *
 * EXTENT IS THE POINT OF THESE NUMBERS, not aesthetics. `fitView` solves
 * `zoom = width * (1 - 2 * padding) / extent`, and a point's drawn diameter is its size times that
 * zoom, so a drawing that settles into a small patch of the space is fitted to a deep zoom and
 * every node renders the size of a coin. The spring is what collapses it: a link distance far
 * below the mean spacing makes every edge pull hard at rest, and gravity plus centring then hold
 * the result in the middle.
 *
 * EXTENT MUST COME FROM REPULSION AND COLLISION, NEVER FROM THE LINK DISTANCE, and the difference
 * is what an even drawing rests on. The spring term clamps at the distance, so raising it does not
 * push a crowded core apart — it only lets a leaf drift that far from its parent, and a handful of
 * leaves then set the bounds the fit frames, cramping the body that a reader came to read. So the
 * distance stays near the spacing that is wanted, repulsion against gravity sets how far the whole
 * settles, and gravity keeps the authority it needs to rein a stray back in.
 */
const SIMULATION: CosmosConfig = {
  simulationDecay: 3000,
  simulationGravity: 0.006,
  simulationCenter: 0.02,
  simulationRepulsion: 2.6,
  simulationRepulsionTheta: 1.15,
  simulationLinkSpring: 0.55,
  simulationLinkDistance: 140,
  simulationFriction: 0.89,
  // Collision is the floor on node-to-node spacing, so it is what keeps a dense core legible.
  simulationCollision: 0.5,
  simulationCollisionPadding: 12,
  // Enough to pull a cascade to its own island, not enough to crush it into a disc: above ~0.1
  // the cluster force outruns repulsion at this density and every cascade renders as one dot.
  simulationCluster: 0.07,
};

/** What the forces above are tuned to produce; the seed starts near it so less of the settle is travel. */
const SETTLED_EXTENT_UNITS = 900;
const FIT_PADDING = 0.08;

/**
 * The size ceiling and the extent are ONE problem, and neither constant alone can hold it: the
 * same drawing fitted into 390px and into 1280px lands at zooms three apart, so any fixed size is
 * right at one breakpoint and wrong at the other. Calibrating against the zoom the fit actually
 * chose is what makes the opening view readable at both.
 *
 * It is applied ONCE PER FIT, never per zoom event, so zooming in still enlarges nodes the way a
 * reader expects rather than pinning them to a constant screen size.
 */
const TARGET_MEDIAN_POINT_PX = 9;
const POINT_SCALE_MIN = 0.02;
const POINT_SCALE_MAX = 40;

/** Below 1 the whole drawing is smaller than the viewport; above it a reader is inside one cluster. */
const ZOOM_MIN = 0.05;
const ZOOM_MAX = 40;
const ZOOM_STEP = 1.6;
const ZOOM_MS = 220;

function clamp(value: number, low: number, high: number): number {
  return Math.min(high, Math.max(low, value));
}

/** Last resort when a theme declares neither the slot nor a neutral: visible, and never a hue. */
const UNRESOLVED: RGBA = [0.62, 0.62, 0.62, 1];

function parseHex(raw: string): RGBA | null {
  const hex = raw.trim();
  if (!hex.startsWith("#")) return null;
  const body = hex.slice(1);
  const expand = body.length === 3 || body.length === 4;
  if (!expand && body.length !== 6 && body.length !== 8) return null;
  const width = expand ? 1 : 2;
  const channel = (i: number): number => {
    const part = body.slice(i * width, i * width + width);
    const n = Number.parseInt(expand ? part + part : part, 16);
    return Number.isNaN(n) ? -1 : n / 255;
  };
  const r = channel(0);
  const g = channel(1);
  const b = channel(2);
  if (r < 0 || g < 0 || b < 0) return null;
  return [r, g, b, 1];
}

/** A theme may leave a slot unset; the neutral slot answers before anything invented does. */
function themeColor(varName: string, alpha: number): RGBA {
  const direct = parseHex(resolveVar(varName)) ?? parseHex(resolveVar(NEUTRAL_ANSI)) ?? UNRESOLVED;
  return [direct[0], direct[1], direct[2], alpha];
}

function cssColor(varName: string): string {
  const value = resolveVar(varName);
  return value === "" ? resolveVar(NEUTRAL_ANSI) : value;
}

/** advance.classify leaves an unactionable node with an empty bucket; empty is a name, not a gap. */
function bucketOf(node: GraphNode): string {
  const bucket = node.bucket;
  if (bucket === null || bucket === "") return NO_BUCKET;
  return bucket;
}

function bucketVar(bucket: string): string {
  return BUCKET_ANSI[bucket] ?? NEUTRAL_ANSI;
}

function edgeVar(kind: string): string {
  return EDGE_ANSI[kind] ?? NEUTRAL_ANSI;
}

/** Largest cascade that still has actionable work. Opening on all of them reads as a hairball. */
function defaultCascade(all: readonly GraphNode[]): string | null {
  const total = new Map<string, number>();
  const actionable = new Set<string>();
  for (const node of all) {
    total.set(node.cascade, (total.get(node.cascade) ?? 0) + 1);
    if (bucketOf(node) !== NO_BUCKET) actionable.add(node.cascade);
  }
  let best: string | null = null;
  let bestCount = -1;
  for (const [name, count] of total) {
    if (!actionable.has(name)) continue;
    if (count > bestCount) {
      best = name;
      bestCount = count;
    }
  }
  if (best !== null) return best;
  for (const [name, count] of total) {
    if (count > bestCount) {
      best = name;
      bestCount = count;
    }
  }
  return best;
}

// ---------------------------------------------------------------------------
// Server truncation. The payload the shell hands us carries no limit fields, so the
// control owns its own request and reads them off the response.
// ---------------------------------------------------------------------------

interface GraphMeta {
  readonly limit: number;
  readonly defaultLimit: number;
  readonly truncated: number;
  readonly truncatedEdges: number;
}

function readNumber(source: unknown, key: string): number | null {
  if (typeof source !== "object" || source === null) return null;
  const value = (source as Record<string, unknown>)[key];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function parseMeta(body: unknown): GraphMeta | null {
  const limit = readNumber(body, "limit");
  const defaultLimit = readNumber(body, "default_limit");
  if (limit === null || defaultLimit === null) return null;
  return {
    limit,
    defaultLimit,
    truncated: readNumber(body, "truncated") ?? 0,
    truncatedEdges: readNumber(body, "truncated_edges") ?? 0,
  };
}

// ---------------------------------------------------------------------------
// Small DOM helpers. The control panel lives inside the graph host, because the
// shell's seam is mount/update only and these controls belong to this view.
// ---------------------------------------------------------------------------

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  return node;
}

/**
 * A swatch IS its resolved theme colour, and that value is the one thing here no stylesheet can
 * know: it is read out of the live theme at paint time. Every other property of every element
 * this module builds belongs to style.css, so a class is the whole of what gets written.
 */
function swatch(): HTMLSpanElement {
  return el("span", "graph-swatch");
}

interface Toggle {
  readonly row: HTMLLabelElement;
  readonly input: HTMLInputElement;
  readonly dot: HTMLSpanElement | null;
  readonly varName: string | null;
}

function toggle(text: string, varName: string | null, onChange: () => void): Toggle {
  const row = el("label", "graph-toggle");
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = true;
  input.addEventListener("change", onChange);
  const caption = el("span", "graph-toggle__text");
  caption.textContent = text;
  row.append(input);
  let dot: HTMLSpanElement | null = null;
  if (varName !== null) {
    dot = swatch();
    dot.style.background = cssColor(varName);
    row.append(dot);
  }
  row.append(caption);
  return { row, input, dot, varName };
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

let graph: CosmosGraph | null = null;
let canvasHost: HTMLDivElement | null = null;
let panel: HTMLDivElement | null = null;
let zoomBox: HTMLDivElement | null = null;
let scopeLine: HTMLSpanElement | null = null;
let countLine: HTMLSpanElement | null = null;
let statusLine: HTMLParagraphElement | null = null;
let denseNote: HTMLParagraphElement | null = null;
let cascadeSelect: HTMLSelectElement | null = null;
let bucketBox: HTMLDivElement | null = null;
let edgeKindBox: HTMLDivElement | null = null;
let kindBox: HTMLDivElement | null = null;
let depthInput: HTMLInputElement | null = null;
let limitInput: HTMLInputElement | null = null;
let stopTheme: (() => void) | null = null;

let labelHost: HTMLDivElement | null = null;
let labelTitle: HTMLDivElement | null = null;
let labelMeta: HTMLDivElement | null = null;

let infoHost: HTMLDivElement | null = null;
let infoTitle: HTMLDivElement | null = null;
let infoMeta: HTMLDivElement | null = null;
let infoOpen: HTMLButtonElement | null = null;

let zoomReadout: HTMLSpanElement | null = null;

let nodes: readonly GraphNode[] = [];
let edges: readonly GraphEdge[] = [];
let medianPointSize = 1;
/**
 * The renderer is handed the VISIBLE subset, never the whole payload with the rest suppressed.
 * A suppressed point still costs a force calculation and still counts toward the view bounds, so
 * filtering by suppression leaves a scene laid out for nodes nobody asked for.
 */
let view: readonly GraphNode[] = [];
let viewIndexOf = new Map<string, number>();
let maxDegree = 1;
const swatches = new Set<Toggle>();
const legend: { dot: HTMLSpanElement; varName: string }[] = [];
/** Settled coordinates keyed by id, so a filter change moves the survivors rather than reflowing. */
const settled = new Map<string, readonly [number, number]>();

let cascadeFilter: string | null = null;
const bucketFilter = new Set<string>();
const edgeKindFilter = new Set<string>();
let depth = DEFAULT_DEPTH;
let attention: ReadonlySet<string> | null = null;
let meta: GraphMeta | null = null;
let requestedLimit: number | null = null;
let scopeChosen = false;
let visibleEdges = 0;

let selected: number | null = null;
let hovered: { index: number; position: [number, number] } | null = null;
let lastClick: { index: number; at: number } | null = null;

function inScope(node: GraphNode): boolean {
  return cascadeFilter === null || node.cascade === cascadeFilter;
}

function visibleNode(node: GraphNode): boolean {
  return inScope(node) && bucketFilter.has(bucketOf(node));
}

function isAttention(node: GraphNode): boolean {
  if (attention !== null) return attention.has(node.id);
  return ATTENTION_BUCKETS.has(bucketOf(node)) || ATTENTION_STATUS.has(node.status);
}

/** Bucket first: what a node OWES a human outranks what it is. */
function hueVar(node: GraphNode): string {
  const bucket = bucketOf(node);
  if (bucket !== NO_BUCKET) return bucketVar(bucket);
  return KIND_ANSI[node.kind] ?? NEUTRAL_ANSI;
}

/** Coordinates survive a rebuild by id; a reader who filters should not have to relearn the map. */
function captureSettled(g: CosmosGraph): void {
  if (view.length === 0) return;
  const flat = g.getPointPositions();
  view.forEach((node, i) => {
    const x = flat[i * 2];
    const y = flat[i * 2 + 1];
    if (x === undefined || y === undefined) return;
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    settled.set(node.id, [x, y]);
  });
}

function applyPositions(g: CosmosGraph): void {
  const seed = seedDisc(view.length, SPACE_SIZE, SETTLED_EXTENT_UNITS / 2 / SPACE_SIZE);
  const positions = new Float32Array(view.length * 2);
  view.forEach((node, i) => {
    const known = settled.get(node.id);
    positions[i * 2] = known?.[0] ?? seed[i * 2] ?? SPACE_SIZE / 2;
    positions[i * 2 + 1] = known?.[1] ?? seed[i * 2 + 1] ?? SPACE_SIZE / 2;
  });
  g.setPointPositions(positions, true);
}

function applyPoints(g: CosmosGraph): void {
  const sizes = new Float32Array(view.length);
  const colors = new Float32Array(view.length * 4);
  view.forEach((node, i) => {
    const urgent = isAttention(node);
    const done = node.status === "complete";
    // sqrt of the degree ratio, so a hub reads as a hub without a root swallowing its own cascade.
    const weight = Math.sqrt(node.degree / maxDegree);
    // Sizes are SPACE units and scale with zoom, so the ceiling has to stay small relative to the
    // drawing's extent — a generous ramp here reads fine unzoomed and becomes coins once fitted.
    sizes[i] = (1.6 + 6 * weight) * (urgent ? 1.5 : 1) * (done ? 0.85 : 1) * (node.risky ? 1.1 : 1);
    // Alpha is the urgency ramp: what wants a human reads loudest, finished work recedes.
    const alpha = urgent ? 1 : done ? 0.55 : 0.88;
    const [r, g2, b, a] = themeColor(hueVar(node), alpha);
    colors[i * 4] = r;
    colors[i * 4 + 1] = g2;
    colors[i * 4 + 2] = b;
    colors[i * 4 + 3] = a;
  });
  g.setPointSizes(sizes);
  g.setPointColors(colors);
  // MEDIAN, not mean: degree is long-tailed here, and a mean dragged up by a handful of roots
  // calibrates the typical node below the size it was measured for.
  const ordered = Array.from(sizes).sort((a, b) => a - b);
  medianPointSize = ordered[ordered.length >> 1] ?? 1;
}

/**
 * Clusters are cascades: the only grouping in this payload a reader already thinks in, and with
 * every cascade on screen it is what turns one cloud into several.
 *
 * The cluster force alone is NOT enough, and that is measured: left to default each cluster
 * targets its own centermass, gravity drags every centermass to the middle, and 58 cascades
 * settle as one ball. Spreading the targets on a golden-angle spiral is what makes them islands.
 *
 * WITH ONE CLUSTER THE FORCE MUST BE OFF, NOT MERELY UNTARGETED — separating one group from
 * nothing is not a weak effect, it is a pull from every node toward one centermass, which is a
 * second gravity strong enough to crush the drawing below a single link's rest length. That is
 * what made every node render the size of a coin: the fit cannot frame a patch without zooming
 * into it.
 */
function applyClusters(g: CosmosGraph): void {
  const slot = new Map<string, number>();
  const clusters: (number | undefined)[] = view.map((node) => {
    let id = slot.get(node.cascade);
    if (id === undefined) {
      id = slot.size;
      slot.set(node.cascade, id);
    }
    return id;
  });

  if (slot.size < 2) {
    g.setPointClusters(view.map(() => undefined));
    g.setClusterPositions([]);
    g.setConfigPartial({ simulationCluster: 0 });
    return;
  }
  g.setPointClusters(clusters);
  g.setConfigPartial({ simulationCluster: SIMULATION.simulationCluster });
  const centre = SPACE_SIZE / 2;
  const radius = SPACE_SIZE * 0.4;
  const targets: (number | undefined)[] = [];
  for (let i = 0; i < slot.size; i++) {
    const angle = i * GOLDEN_ANGLE;
    const r = radius * Math.sqrt((i + 0.5) / slot.size);
    targets.push(centre + r * Math.cos(angle), centre + r * Math.sin(angle));
  }
  g.setClusterPositions(targets);
}

function applyLinks(g: CosmosGraph): void {
  const pairs: number[] = [];
  const colors: number[] = [];
  const widths: number[] = [];
  const arrows: boolean[] = [];

  for (const edge of edges) {
    if (!edgeKindFilter.has(edge.kind)) continue;
    const s = viewIndexOf.get(edge.source);
    const t = viewIndexOf.get(edge.target);
    if (s === undefined || t === undefined) continue;

    const directed = DIRECTED_EDGE_KINDS.has(edge.kind);
    const [r, g2, b, a] = themeColor(
      edgeVar(edge.kind),
      directed ? EDGE_ALPHA_DIRECTED : EDGE_ALPHA_PLAIN,
    );
    pairs.push(s, t);
    colors.push(r, g2, b, a);
    widths.push(edge.kind === "blocked_by" ? 1.1 : 0.8);
    arrows.push(directed);
  }

  visibleEdges = arrows.length;
  g.setLinks(Float32Array.from(pairs));
  g.setLinkColors(Float32Array.from(colors));
  g.setLinkWidths(Float32Array.from(widths));
  g.setLinkArrows(arrows);
}

function applyAttention(g: CosmosGraph): void {
  const outlined: number[] = [];
  view.forEach((node, i) => {
    if (isAttention(node)) outlined.push(i);
  });
  g.setConfigPartial({
    outlinedPointIndices: outlined.length > 0 ? outlined : undefined,
    outlinedPointRingColor: cssColor(bucketVar("stuck")),
  });
}

/** cosmos.gl greys out everything outside `highlightedPointIndices`; never hand-roll the dimming. */
function applyHighlight(g: CosmosGraph, index: number | null, hops: number): void {
  if (index === null) {
    g.setConfigPartial({
      highlightedPointIndices: undefined,
      highlightedLinkIndices: undefined,
      focusedPointIndex: undefined,
    });
    return;
  }
  const seen = new Set<number>([index]);
  let frontier = [index];
  for (let d = 0; d < hops && frontier.length > 0; d++) {
    const next: number[] = [];
    for (const n of g.getNeighboringPointIndices(frontier)) {
      if (seen.has(n)) continue;
      seen.add(n);
      next.push(n);
    }
    frontier = next;
  }
  const members = [...seen];
  g.setConfigPartial({
    highlightedPointIndices: members,
    highlightedLinkIndices: g.getConnectedLinkIndices(members),
    focusedPointIndex: index,
  });
}

function repositionLabel(): void {
  if (hovered === null || graph === null || labelHost === null) return;
  const [x, y] = graph.spaceToScreenPosition(hovered.position);
  labelHost.style.left = `${Math.round(x) + 14}px`;
  labelHost.style.top = `${Math.round(y) + 14}px`;
}

function showLabel(index: number, position: [number, number]): void {
  const node = view[index];
  if (node === undefined || labelHost === null || labelTitle === null || labelMeta === null) return;
  hovered = { index, position };
  labelTitle.textContent = node.title;
  labelMeta.textContent = `${node.id} · ${node.cascade} · ${bucketOf(node)} · ${node.status}`;
  labelHost.hidden = false;
  repositionLabel();
}

function hideLabel(): void {
  hovered = null;
  if (labelHost !== null) labelHost.hidden = true;
}

/**
 * The card is where the graph hands a reader back to the board. A hover label cannot carry it:
 * a tooltip that survives long enough to be clicked is no longer a tooltip, and one that does not
 * cannot hold a button. So selection gets its own surface, and it is the only persistent text
 * the canvas shows.
 */
function showInfo(node: GraphNode): void {
  if (infoHost === null || infoTitle === null || infoMeta === null || infoOpen === null) return;
  infoTitle.textContent = node.title;
  infoMeta.textContent = `${node.id} · ${node.kind} · ${bucketOf(node)} · ${node.status}`;
  infoOpen.onclick = (): void => {
    window.openCascadeNode?.(node.cascade, node.id);
  };
  infoHost.hidden = false;
}

function hideInfo(): void {
  if (infoHost !== null) infoHost.hidden = true;
}

/**
 * Two gestures, two intents, and the split is the ruling: a first click INSPECTS — highlight the
 * neighbourhood, name the node, offer the way over — and only a deliberate second gesture LEAVES
 * the graph. A single click that navigated would make the graph unbrowsable, because every attempt
 * to read structure would throw the reader into the board.
 */
function handleClick(index: number): void {
  const g = graph;
  const node = view[index];
  if (g === null || node === undefined) return;

  const now = Date.now();
  const isDouble =
    lastClick !== null && lastClick.index === index && now - lastClick.at < DOUBLE_CLICK_MS;
  lastClick = { index, at: now };
  selected = index;

  if (isDouble) {
    navigateTo(node);
    return;
  }
  applyHighlight(g, index, depth);
  showInfo(node);
}

function navigateTo(node: GraphNode): void {
  window.openCascadeNode?.(node.cascade, node.id);
}

function clearSelection(): void {
  selected = null;
  lastClick = null;
  hideInfo();
  if (graph !== null) applyHighlight(graph, null, 0);
}

/** Hover is the live hit test, so the point under the cursor is the point under the menu. */
function onContextMenu(ev: MouseEvent): void {
  if (hovered === null) return;
  const node = view[hovered.index];
  if (node === undefined) return;
  ev.preventDefault();
  navigateTo(node);
}

/** A selection that greys the rest of the drawing owes the keyboard a way out of it. */
function onKeyDown(ev: KeyboardEvent): void {
  if (ev.key !== "Escape") return;
  if (canvasHost === null || canvasHost.offsetParent === null) return;
  hideLabel();
  clearSelection();
}

/**
 * `reheat` reruns the forces. A membership change hands the renderer a different point set, so
 * everything downstream of the position array is rebuilt with it; a colour-only change is not.
 */
function refresh(reheat: boolean): void {
  const g = graph;
  if (g === null) return;
  if (reheat) {
    captureSettled(g);
    const kept = nodes.filter(visibleNode);
    view = kept;
    viewIndexOf = new Map<string, number>();
    kept.forEach((n, i) => {
      if (!viewIndexOf.has(n.id)) viewIndexOf.set(n.id, i);
    });
    selected = null;
    hideLabel();
    // Positions first: the position array is what sizes every other point buffer.
    applyPositions(g);
  }
  applyPoints(g);
  applyClusters(g);
  applyLinks(g);
  applyAttention(g);
  if (selected !== null) applyHighlight(g, selected, depth);
  if (reheat) g.start(0.8);
  g.render(undefined, 0);
  setStatus();
}

/**
 * A HEADER ANSWERS "WHAT AM I LOOKING AT, AND HOW MUCH OF IT" — the scope's name and its size,
 * two short facts a reader takes in without reading.
 *
 * WHAT THE FETCH CAP DROPPED IS A DIFFERENT QUESTION and belongs where a caption belongs: it
 * explains why a number is not the one someone expected, which is asked second or never. Both in
 * one line made the header a paragraph, and a paragraph at the top of a rail is read as noise and
 * then not read at all.
 */
function setHeader(): void {
  if (scopeLine !== null) scopeLine.textContent = cascadeFilter ?? "all cascades";
  // Terse because it shares a 40px row with a name that already wants more room than it has.
  if (countLine !== null) countLine.textContent = `${view.length}·${visibleEdges}`;
  if (denseNote !== null) denseNote.hidden = cascadeFilter !== null;
}

function setCaption(): void {
  if (statusLine === null) return;
  const size = `${view.length} nodes · ${visibleEdges} edges`;
  if (meta === null) {
    statusLine.textContent = size;
    return;
  }
  const source = meta.limit === meta.defaultLimit ? " (default)" : "";
  // The cap applies to the WHOLE fetch, so beside a 203-node scope a bare figure reads as "5872 of
  // this cascade withheld", which is false and alarming. Say where the loss actually fell.
  const dropped =
    meta.truncated > 0
      ? `, dropping ${meta.truncated} nodes and ${meta.truncatedEdges} edges across all cascades`
      : "";
  statusLine.textContent = `${size} · fetch limit ${meta.limit}${source}${dropped}`;
}

function setStatus(): void {
  setHeader();
  setCaption();
}

function rebuildFilterControls(): void {
  if (cascadeSelect === null || bucketBox === null || edgeKindBox === null) return;
  swatches.clear();
  legend.length = 0;

  const cascades = [...new Set(nodes.map((n) => n.cascade))].sort();
  cascadeSelect.replaceChildren();
  const all = document.createElement("option");
  all.value = "";
  all.textContent = `all cascades (${cascades.length})`;
  cascadeSelect.append(all);
  for (const name of cascades) {
    const option = document.createElement("option");
    option.value = name;
    option.textContent = name;
    cascadeSelect.append(option);
  }
  cascadeSelect.value = cascadeFilter ?? "";

  const buckets = [...new Set(nodes.map(bucketOf))].sort();
  bucketFilter.clear();
  for (const b of buckets) bucketFilter.add(b);
  bucketBox.replaceChildren();
  for (const name of buckets) {
    const control = toggle(name, bucketVar(name), () => {
      if (control.input.checked) bucketFilter.add(name);
      else bucketFilter.delete(name);
      refresh(true);
    });
    swatches.add(control);
    bucketBox.append(control.row);
  }

  if (kindBox !== null) {
    kindBox.replaceChildren();
    // Read-only: kind is what the hue means where no bucket claimed the node, never a filter.
    for (const name of [...new Set(nodes.map((n) => n.kind))].sort()) {
      const row = el("div", "graph-legend");
      const varName = KIND_ANSI[name] ?? NEUTRAL_ANSI;
      const dot = swatch();
      dot.style.background = cssColor(varName);
      const caption = el("span", "graph-legend__text");
      caption.textContent = name;
      row.append(dot, caption);
      kindBox.append(row);
      legend.push({ dot, varName });
    }
  }

  const kinds = [...new Set(edges.map((e) => e.kind))].sort();
  edgeKindFilter.clear();
  for (const k of kinds) edgeKindFilter.add(k);
  edgeKindBox.replaceChildren();
  for (const name of kinds) {
    const control = toggle(name, edgeVar(name), () => {
      if (control.input.checked) edgeKindFilter.add(name);
      else edgeKindFilter.delete(name);
      refresh(false);
    });
    swatches.add(control);
    edgeKindBox.append(control.row);
  }
}

async function fetchGraph(limit: number | null): Promise<void> {
  const url = limit === null ? "/api/graph" : `/api/graph?limit=${String(limit)}`;
  const res = await fetch(url);
  const body: unknown = await res.json();
  const parsed = parseGraphData(body);
  if (parsed === null) return;
  meta = parseMeta(body);
  ingest(parsed);
}

function buildPanel(): HTMLDivElement {
  const box = el("div", "graph-panel");

  const heading = (text: string): HTMLDivElement => {
    const h = el("div", "graph-panel__heading");
    h.textContent = text;
    return h;
  };

  statusLine = el("p", "graph-panel__status");

  cascadeSelect = el("select", "graph-panel__cascade");
  cascadeSelect.addEventListener("change", () => {
    const g = graph;
    const value = cascadeSelect?.value ?? "";
    cascadeFilter = value === "" ? null : value;
    clearSelection();
    if (g === null) return;
    refresh(true);
    // A new scope reseeds every position, so a single fit here would frame the seed rather than
    // the drawing; the camera has to follow the whole pass out.
    trackSettle();
  });

  bucketBox = el("div", "graph-panel__buckets graph-panel__list");
  edgeKindBox = el("div", "graph-panel__edges graph-panel__list");
  kindBox = el("div", "graph-panel__kinds graph-panel__list");

  const row = (label: string, field: HTMLElement): HTMLLabelElement => {
    const wrap = el("label", "graph-panel__row");
    const text = el("span", "graph-panel__row-text");
    text.textContent = label;
    wrap.append(text, field);
    return wrap;
  };

  depthInput = document.createElement("input");
  depthInput.type = "number";
  depthInput.min = "1";
  depthInput.max = String(MAX_DEPTH);
  depthInput.step = "1";
  depthInput.value = String(depth);
  depthInput.addEventListener("change", () => {
    const raw = Number.parseInt(depthInput?.value ?? "", 10);
    depth = Number.isFinite(raw) ? Math.min(MAX_DEPTH, Math.max(1, raw)) : DEFAULT_DEPTH;
    if (depthInput !== null) depthInput.value = String(depth);
    if (graph !== null && selected !== null) applyHighlight(graph, selected, depth);
  });

  limitInput = document.createElement("input");
  limitInput.type = "number";
  limitInput.min = "1";
  limitInput.step = "50";
  limitInput.addEventListener("change", () => {
    const raw = Number.parseInt(limitInput?.value ?? "", 10);
    requestedLimit = Number.isFinite(raw) && raw > 0 ? raw : null;
    if (limitInput !== null && requestedLimit !== null) limitInput.value = String(requestedLimit);
    void fetchGraph(requestedLimit);
  });

  const fitButton = el("button", "graph-panel__fit");
  fitButton.type = "button";
  fitButton.textContent = "fit";
  fitButton.addEventListener("click", () => {
    clearSelection();
    releaseCamera();
    fitAndCalibrate(250, false);
  });

  const hint = el("p", "graph-panel__hint");
  hint.textContent = "hover = label · click = select · double-click = open in board";

  denseNote = el("p", "graph-panel__note");
  denseNote.textContent = "every cascade at once is dense — pick one to read structure";
  denseNote.hidden = true;

  // On a phone the controls and the canvas compete for the same screen, and the canvas is the
  // point. Collapsed by default there, open by default where there is room beside it.
  const body = el("div", "graph-panel__body");
  body.append(
    heading("cascade"),
    cascadeSelect,
    denseNote,
    heading("bucket"),
    bucketBox,
    heading("kind"),
    kindBox,
    heading("edge kind"),
    edgeKindBox,
    heading("nodes shown"),
    row("limit", limitInput),
    heading("neighbourhood"),
    row("hops", depthInput),
    fitButton,
    hint,
  );

  // The header IS the disclosure control: one hit target, stating the scope, carrying the chevron
  // that says which way it goes. A separate close button beside a header that is already a button
  // gives a reader two things to aim at for one outcome.
  const header = el("button", "graph-panel__toggle");
  header.type = "button";
  scopeLine = el("span", "graph-panel__scope");
  countLine = el("span", "graph-panel__count");
  const chevron = el("span", "graph-panel__chev");
  header.append(scopeLine, countLine, chevron);

  // Open state is published as DATA — `data-open` drives the geometry in style.css and
  // `aria-expanded` says the same thing to a screen reader. The `display` alongside them is the
  // closed state ITSELF and not a second opinion about the open one: an author `display:flex` on
  // the body outranks the UA rule behind `hidden`, so the attribute alone leaves the sheet
  // standing open. Open removes the declaration entirely, which hands that state back whole.
  let open = window.innerWidth >= NARROW_PX;
  const setOpen = (next: boolean): void => {
    open = next;
    body.hidden = !open;
    body.style.display = open ? "" : "none";
    chevron.textContent = open ? "▾" : "▸";
    header.setAttribute("aria-expanded", String(open));
    header.setAttribute("aria-label", open ? "hide graph filters" : "show graph filters");
    box.dataset["open"] = String(open);
  };
  header.addEventListener("click", () => {
    setOpen(!open);
    // The canvas box is CSS-driven off `data-open`, so the drawing has to be reframed into it.
    refit();
  });
  setOpen(open);
  setPanelOpen = setOpen;

  box.append(header, statusLine, body);
  return box;
}

/** Below this the control sheet would cover the canvas, so it starts closed. */
const NARROW_PX = 760;

let setPanelOpen: ((open: boolean) => void) | null = null;
let wasNarrow = false;

/**
 * Only a CROSSING of the breakpoint moves the sheet, never a resize inside one band. A rail that
 * fits beside the canvas becomes a sheet ON TOP of it at phone width — the same open state means
 * two different things — but a reader who deliberately opened it on a phone is answering a
 * question, and reclosing it under them on every stray resize would take the answer away.
 */
function syncBreakpoint(): void {
  const narrow = window.innerWidth < NARROW_PX;
  if (narrow === wasNarrow) return;
  wasNarrow = narrow;
  setPanelOpen?.(!narrow);
}

function buildLabel(): HTMLDivElement {
  // cosmos.gl ships no label API, and at corpus scale persistent labels are unreadable.
  const box = el("div", "graph-hover-label");
  box.setAttribute("role", "tooltip");
  box.hidden = true;
  labelTitle = el("div", "graph-hover-label__title");
  labelMeta = el("div", "graph-hover-label__meta");
  box.append(labelTitle, labelMeta);
  return box;
}

function buildInfoCard(): HTMLDivElement {
  const box = el("div", "graph-info");
  box.hidden = true;
  infoTitle = el("div", "graph-info__title");
  infoMeta = el("div", "graph-info__meta");
  infoOpen = el("button", "graph-info__open");
  infoOpen.type = "button";
  infoOpen.textContent = "open in board →";
  const close = el("button", "graph-info__close");
  close.type = "button";
  close.textContent = "×";
  close.setAttribute("aria-label", "clear selection");
  close.addEventListener("click", () => {
    clearSelection();
  });
  const actions = el("div", "graph-info__actions");
  actions.append(infoOpen, close);
  box.append(infoTitle, infoMeta, actions);
  return box;
}

/** Every colour in the scene is theme-resolved, so a switch has to repaint all of them. */
function repaintTheme(): void {
  const g = graph;
  if (g === null) return;
  for (const control of swatches) {
    if (control.dot !== null && control.varName !== null) {
      control.dot.style.background = cssColor(control.varName);
    }
  }
  for (const entry of legend) entry.dot.style.background = cssColor(entry.varName);
  g.setConfigPartial({
    backgroundColor: cssColor("--background"),
    pointGreyoutColor: cssColor(NEUTRAL_ANSI),
    hoveredPointRingColor: cssColor("--ring"),
  });
  refresh(false);
}

function ingest(data: GraphData): void {
  const g = graph;
  if (g === null) return;

  nodes = data.nodes;
  edges = data.edges;
  maxDegree = 1;
  for (const node of nodes) if (node.degree > maxDegree) maxDegree = node.degree;
  // A fresh payload is a fresh drawing: coordinates from a superseded node set would pin it.
  settled.clear();
  lastClick = null;

  // First payload picks the opening scope; a later refresh must not yank the reader elsewhere.
  // Latching on an EMPTY payload spends that one chance on nothing and opens every cascade at once,
  // which is the dense drawing the scope exists to avoid.
  if (!scopeChosen && nodes.length > 0) {
    cascadeFilter = defaultCascade(nodes);
    scopeChosen = true;
  }
  if (cascadeFilter !== null && !nodes.some((n) => n.cascade === cascadeFilter)) {
    cascadeFilter = defaultCascade(nodes);
  }
  if (limitInput !== null && meta !== null) limitInput.value = String(meta.limit);

  rebuildFilterControls();
  refresh(true);
  trackSettle();
}

/**
 * THE DRAWING WAS NEVER WONKY; THE CAMERA WAS STALE. A force pass moves every point for seconds
 * after the first frame, so ONE fit — at init, or on a timer, or at `onSimulationEnd` — frames an
 * extent that has already been replaced by the time a reader looks at it. What "it looks right once
 * you move it" measures is the reader supplying the missing camera update by hand.
 *
 * So the camera TRACKS the pass instead of guessing when it ended: reframe and resize on a short
 * interval for as long as the points are still moving. Every tick is `duration: 0`, which is what
 * makes the zoom readable in the same tick and lets the size calibration ride along — a
 * transitioning fit cannot be measured until it lands, which is what forced the old deferred
 * calibrate and what let a mistimed one size every point for a zoom the view was leaving.
 *
 * `enableSimulation: true` on every tracking tick is load-bearing: `false` HALTS the pass
 * mid-contraction and freezes both a ball and a zoom deep enough to draw every point coin-sized.
 */
const TRACK_MS = 110;
/** A pass that never signals its end still has to stop owning the camera. */
const TRACK_MAX_MS = 14000;

let trackTimer: number | null = null;
let trackUntil = 0;
let pendingCalibrate: number | null = null;

function showZoom(): void {
  if (zoomReadout === null || graph === null) return;
  zoomReadout.textContent = `${graph.getZoomLevel().toFixed(2)}×`;
}

function fadeRange(): number[] {
  const side = Math.max(240, Math.min(canvasHost?.clientWidth ?? 0, canvasHost?.clientHeight ?? 0));
  return [side * LINK_FADE_VIEWPORT_FRACTION[0], side * LINK_FADE_VIEWPORT_FRACTION[1]];
}

function calibratePointScale(): void {
  const g = graph;
  if (g === null) return;
  const zoom = g.getZoomLevel();
  if (!Number.isFinite(zoom) || zoom <= 0 || medianPointSize <= 0) return;
  g.setConfigPartial({
    pointSizeScale: clamp(
      TARGET_MEDIAN_POINT_PX / (medianPointSize * zoom),
      POINT_SCALE_MIN,
      POINT_SCALE_MAX,
    ),
    linkVisibilityDistanceRange: fadeRange(),
  });
  g.render(undefined, 0);
  showZoom();
}

function fitAndCalibrate(duration: number, enableSimulation: boolean): void {
  const g = graph;
  if (g === null) return;
  g.fitView(duration, FIT_PADDING, enableSimulation);
  if (pendingCalibrate !== null) window.clearTimeout(pendingCalibrate);
  if (duration === 0) {
    calibratePointScale();
    return;
  }
  // A fit with a duration is a TRANSITION, and the zoom it chose is not readable until it lands.
  pendingCalibrate = window.setTimeout(() => {
    pendingCalibrate = null;
    calibratePointScale();
  }, duration + 80);
}

/** Reframe the current drawing into the current box without disturbing the pass either way. */
function refit(): void {
  fitAndCalibrate(0, trackTimer !== null);
}

/** Absolute, because cosmos's `zoom` sets a level rather than applying a factor. */
function zoomBy(factor: number): void {
  const g = graph;
  if (g === null) return;
  releaseCamera();
  g.zoom(clamp(g.getZoomLevel() * factor, ZOOM_MIN, ZOOM_MAX), ZOOM_MS, true);
}

function stopTracking(): void {
  if (trackTimer !== null) window.clearInterval(trackTimer);
  trackTimer = null;
}

/**
 * The reader's camera outranks ours the moment they MOVE it. Tracking exists to spare them the
 * work of framing the drawing themselves, so continuing to reframe under a pan or a pinch would
 * take back the very control it was meant to make unnecessary.
 *
 * A BARE CLICK IS NOT A CAMERA MOVE, and treating it as one reintroduces the whole defect: someone
 * who selects a node a second in would freeze the camera against a drawing still contracting under
 * it, and be looking at the stale framing again — this time having caused it by using the thing.
 * So a press only counts once it has TRAVELLED.
 */
const DRAG_SLOP_PX = 4;
let pressAt: { x: number; y: number } | null = null;

function releaseCamera(): void {
  stopTracking();
}

function onPointerDown(ev: PointerEvent): void {
  pressAt = { x: ev.clientX, y: ev.clientY };
}

function onPointerMove(ev: PointerEvent): void {
  if (pressAt === null) return;
  if (Math.abs(ev.clientX - pressAt.x) + Math.abs(ev.clientY - pressAt.y) < DRAG_SLOP_PX) return;
  pressAt = null;
  releaseCamera();
}

function onPointerUp(): void {
  pressAt = null;
}

function trackSettle(): void {
  const g = graph;
  if (g === null) return;
  stopTracking();
  g.start(1);
  trackUntil = Date.now() + TRACK_MAX_MS;
  trackTimer = window.setInterval(() => {
    if (graph === null) {
      stopTracking();
      return;
    }
    fitAndCalibrate(0, true);
    if (Date.now() > trackUntil) stopTracking();
  }, TRACK_MS);
  fitAndCalibrate(0, true);
}

/**
 * Pinch reaches the canvas — cosmos sets `touch-action:none` when zoom is enabled — but a gesture
 * nobody can see is not a control. These are the discoverable half, and they are sized for a thumb
 * rather than a cursor because the phone is the primary target.
 */
function buildZoomControls(): HTMLDivElement {
  const box = el("div", "graph-zoom");

  const button = (label: string, title: string, onPress: () => void): HTMLButtonElement => {
    const b = el("button", "graph-zoom__button");
    b.type = "button";
    b.textContent = label;
    b.title = title;
    b.setAttribute("aria-label", title);
    b.addEventListener("click", onPress);
    return b;
  };

  zoomReadout = el("span", "graph-zoom__level");

  box.append(
    button("+", "zoom in", () => {
      zoomBy(ZOOM_STEP);
    }),
    zoomReadout,
    button("−", "zoom out", () => {
      zoomBy(1 / ZOOM_STEP);
    }),
    button("⤢", "fit whole graph", () => {
      clearSelection();
      releaseCamera();
      fitAndCalibrate(300, false);
    }),
  );
  return box;
}

const handlers: GraphHandlers = {
  mount(container: HTMLElement): void {
    if (graph !== null) return;
    const cosmos = window.Cosmos;
    if (cosmos === undefined) {
      throw new Error(
        "window.Cosmos is undefined: index.html must load @cosmos.gl/graph dist/index.min.js before graph.js",
      );
    }

    if (container.style.position === "") container.style.position = "relative";

    // Geometry is style.css's — including the gutter the open rail takes, which it derives from
    // `aria-expanded`. A width written from here could only ever be a second opinion about the
    // same number, and the two disagreed: the canvas kept a rail-width gutter while the rail was
    // collapsed, so the drawing sat centred in a box wider than the one on screen.
    canvasHost = el("div", "graph-canvas");
    labelHost = buildLabel();
    infoHost = buildInfoCard();
    wasNarrow = window.innerWidth < NARROW_PX;
    panel = buildPanel();
    zoomBox = buildZoomControls();
    container.append(canvasHost, labelHost, infoHost, panel, zoomBox);

    graph = new cosmos.Graph(canvasHost, {
      ...SIMULATION,
      backgroundColor: cssColor("--background"),
      spaceSize: SPACE_SIZE,
      enableSimulation: true,
      rescalePositions: false,
      fitViewOnInit: true,
      fitViewPadding: FIT_PADDING,
      renderLinks: true,
      // Direction is an arrowhead, never a position: nothing here pins an axis to encode it.
      linkDefaultArrows: false,
      linkArrowsSizeScale: 1.2,
      linkOpacity: LINK_OPACITY,
      linkWidthScale: 1.1,
      linkGreyoutOpacity: 0.05,
      linkVisibilityDistanceRange: fadeRange(),
      linkVisibilityMinTransparency: LINK_FADE_FLOOR,
      scaleLinksOnZoom: false,
      pointOpacity: 1,
      pointSizeScale: 1,
      // GREYED, not erased: the rest of the drawing is the context that makes a neighbourhood
      // mean something, so it has to stay legible as shape while losing the eye to the selection.
      pointGreyoutOpacity: 0.16,
      pointGreyoutColor: cssColor(NEUTRAL_ANSI),
      // Hit testing measures a point in SPACE units, so a point held at constant screen size
      // stops matching its own hit area away from scale 1 and hover and click silently miss.
      scalePointsOnZoom: true,
      hoveredPointCursor: "pointer",
      renderHoveredPointRing: true,
      hoveredPointRingColor: cssColor("--ring"),
      enableDrag: false,
      enableZoom: true,
      onPointClick: (index) => {
        handleClick(index);
      },
      onBackgroundClick: () => {
        clearSelection();
      },
      onPointMouseOver: (index, position) => {
        showLabel(index, position);
      },
      onPointMouseOut: () => {
        hideLabel();
      },
      onZoom: () => {
        repositionLabel();
        showZoom();
      },
      onSimulationEnd: () => {
        stopTracking();
        fitAndCalibrate(400, false);
      },
    });

    // cosmos consumes the gesture itself, so the intent has to be read on the way down. These are
    // the only signals that separate a reader moving the camera from us moving it.
    canvasHost.addEventListener("wheel", releaseCamera, { passive: true });
    canvasHost.addEventListener("pointerdown", onPointerDown);
    canvasHost.addEventListener("pointermove", onPointerMove);
    canvasHost.addEventListener("pointerup", onPointerUp);
    canvasHost.addEventListener("pointercancel", onPointerUp);
    // The second button is how a pointer says "act on this" and how a phone says it with one
    // finger; over a point that means the same thing the second tap means.
    canvasHost.addEventListener("contextmenu", onContextMenu);
    window.addEventListener("keydown", onKeyDown);

    stopTheme = onThemeChange(repaintTheme);
    // The shell's own payload carries no limit fields, so the control asks for its own copy.
    void fetchGraph(requestedLimit);
  },

  update(data: GraphData): void {
    if (graph === null) return;
    // A live refresh must land at the limit the reader chose, not the server's default.
    if (requestedLimit !== null) {
      void fetchGraph(requestedLimit);
      return;
    }
    ingest(data);
  },

  focus(cascade: string, nodeId: string): void {
    const g = graph;
    if (g === null) return;
    // A node outside the open scope is not in the point set, so move the scope to it first.
    if (cascadeFilter !== null && cascade !== cascadeFilter) {
      cascadeFilter = cascade;
      if (cascadeSelect !== null) cascadeSelect.value = cascade;
      refresh(true);
    }
    const index = viewIndexOf.get(nodeId);
    if (index === undefined) return;
    selected = index;
    applyHighlight(g, index, depth);
    g.zoomToPointByIndex(index, 600, 4, true, false);
  },

  resize(): void {
    // The camera is a fit, not a fixed transform: a viewport change moves the drawing off screen —
    // and it lands at a different zoom, which is why the size calibration has to run again with it.
    syncBreakpoint();
    refit();
    repositionLabel();
  },

  destroy(): void {
    stopTheme?.();
    stopTheme = null;
    canvasHost?.removeEventListener("wheel", releaseCamera);
    canvasHost?.removeEventListener("pointerdown", onPointerDown);
    canvasHost?.removeEventListener("pointermove", onPointerMove);
    canvasHost?.removeEventListener("pointerup", onPointerUp);
    canvasHost?.removeEventListener("pointercancel", onPointerUp);
    canvasHost?.removeEventListener("contextmenu", onContextMenu);
    window.removeEventListener("keydown", onKeyDown);
    graph?.destroy();
    graph = null;
    stopTracking();
    if (pendingCalibrate !== null) window.clearTimeout(pendingCalibrate);
    pendingCalibrate = null;
    labelHost?.remove();
    infoHost?.remove();
    panel?.remove();
    zoomBox?.remove();
    canvasHost?.remove();
    labelHost = null;
    infoHost = null;
    infoTitle = null;
    infoMeta = null;
    infoOpen = null;
    panel = null;
    setPanelOpen = null;
    zoomBox = null;
    zoomReadout = null;
    canvasHost = null;
    scopeLine = null;
    statusLine = null;
    countLine = null;
    denseNote = null;
    cascadeSelect = null;
    bucketBox = null;
    edgeKindBox = null;
    kindBox = null;
    depthInput = null;
    limitInput = null;
    meta = null;
    scopeChosen = false;
    swatches.clear();
  },
};

/** Ids the developer must not miss. Unset means "derive urgency from the bucket". */
export function setAttention(ids: readonly string[] | null): void {
  attention = ids === null ? null : new Set(ids);
  if (graph === null) return;
  refresh(false);
}

export { handlers as graphHandlers };

window.registerGraph?.(handlers);
