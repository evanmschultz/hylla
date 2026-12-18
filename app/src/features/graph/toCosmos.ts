/**
 * Pure {@link HyllaGraph} → cosmos.gl projection — the render-input seam between
 * the graphology semantic model (from `toGraphology`) and the WebGL cosmos.gl
 * renderer (FE3b constructs the `Graph` instance; this module NEVER does).
 *
 * WHY a separate projection (not attrs on the graphology model, cf.
 * `seedLayout`): cosmos.gl consumes FLAT typed arrays keyed by an INTEGER point
 * index, not a graphology `Graph`. Verified against the installed
 * `@cosmos.gl/graph@3.3.0` `dist/index.d.ts`, the `Graph` data setters are:
 *   - `setPointPositions(pointPositions: Float32Array)` — "[x1, y1, x2, y2, …,
 *     xn, yn]" (index `n` = point index).
 *   - `setLinks(links: Float32Array)` — "[source1, target1, source2, target2,
 *     …]" where source/target are POINT INDICES (not ids).
 *   - `setPointColors(pointColors: Float32Array)` — "[r1, g1, b1, a1, …]", RGBA
 *     channels each 0–1.
 *   - `setPointSizes(pointSizes: Float32Array)` — "[size1, size2, …, sizen]".
 *   - `setLinkColors(linkColors: Float32Array)` — one RGBA tuple per emitted
 *     link, in the exact same order as `setLinks`.
 * (dist/config.d.ts: `pointDefaultSize` default `4`, `pointDefaultColor`
 * '#b3b3b3'; layout determinism seed = `randomSeed?: number | string`.)
 *
 * Because those setters are index-keyed, the id↔index map is the load-bearing
 * artifact: selection, pin and fold all round-trip a string id through it. It is
 * BIDIRECTIONAL ({@link CosmosInput.idToIndex} + {@link CosmosInput.indexToId})
 * and STABLE — point index = graphology insertion order (`forEachNode`), which
 * is deterministic for a given model, so two builds of the same input yield
 * identical maps AND identical seed positions (no `Math.random`).
 *
 * SEED POSITIONS ARE A STARTING CONFIGURATION FOR THE FORCE LAYOUT, NEVER THE
 * PICTURE. They must (1) carry no readable trace of array index, because an
 * index-ordered seed renders as radial spokes a viewer mistakes for structure,
 * and (2) live in cosmos.gl SPACE units around {@link SPACE_SIZE}/2 — the
 * simulation does not rescale its input, so a unit-scale seed starts every
 * point in one corner of the space and gravity throws the graph off-camera.
 *
 * FOLD (NO SILENT CAPS): hidden (folded-subtree)
 * nodes are rendered SIZE-0 — kept in every point array so `total` and every
 * point index are preserved (ZERO nodes dropped; index never shifts on a fold
 * toggle). {@link CosmosInput.visibleCount} counts positive sizes after folds,
 * pins and the kind filter. Links with a folded endpoint are
 * omitted from the link array (they'd draw to an invisible point) — that drops
 * EDGES only, never nodes, and the count is reported via `linkCount`.
 */

import type { CompactView } from "@/lib/hylla/compactGraph";
import {
  chainIndexOf,
  chainMembers,
  drawnChainMembers,
  edgeLit,
  oneEdgeAway,
  standIns,
  walkChain,
  walkChainReused,
} from "./chain";
import type { Direction, StepItem } from "./stage";
import {
  FALLBACK_GRAPH_COLORS,
  type GraphColors,
  HUES,
  type Rgba,
} from "./themeColors";
import type { HyllaGraph } from "./toGraphology";

/** cosmos.gl simulation space edge (its `spaceSize` default; larger values
 * crash some devices per the library's own note). Seed positions and the
 * renderer config MUST agree on it, so it is exported rather than restated. */
export const SPACE_SIZE = 4096;
/** Seed disc radius — leaves the force layout room to expand without starting
 * points against the space wall, where they pile up instead of spreading. */
const SEED_RADIUS = SPACE_SIZE * 0.3;
/**
 * Below this many nodes a graph is a board, not a codebase: bigger dots, a
 * stronger pull to the centre and a quicker settle.
 */
export const SMALL_GRAPH = 1000;

/** A dot's size by degree: a small graph draws big dots, a codebase small ones. */
function dotSize(degree: number, small: boolean): number {
  return small
    ? 7 + Math.min(Math.sqrt(degree) * 3, 12)
    : 3 + Math.min(Math.sqrt(degree) * 1.6, 14);
}

/** Vogel spiral turn. Irrational vs 2π, so neighbouring indices never share a
 * ray: the property that stops an index-ordered seed reading as spokes. */
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

/**
 * How strongly a point off the selection's chain still shows. Dimmed, not
 * erased: on a board the rest is the context the reader came to see; across a
 * whole codebase anything more buries the chain under 49,000 other points.
 */
const OFF_CHAIN_POINT_ALPHA = { small: 0.3, large: 0.1 } as const;
/** A lit point is drawn solid and a little larger, so the chain reads as one. */
const LIT_POINT_ALPHA = 1;
const LIT_POINT_SCALE = 1.3;
/** Links rest in the theme's muted colour at low alpha, so kind hue stays the
 * only categorical channel on screen. Grey lines read heavier on a light
 * canvas than on a dark one, so they rest fainter there. */
const LINK_ALPHA = { dark: 0.3, light: 0.16 } as const;
/** Links off the selection's chain, nearly gone so the chain stands alone. */
const OFF_CHAIN_LINK_ALPHA = 0.03;
/** Links on the selection's chain: solid, in the selection colour, and wide,
 * so the chain reads as a path and not as the wiring around it. */
const LIT_LINK_ALPHA = 1;
const LIT_LINK_WIDTH = 3.5;
const LINK_WIDTH = 1;
/** A summarised node is drawn solid and an unsummarised one faded. Enrichment is
 * STATE, and state on a second hue collapses a categorical palette, so it takes
 * its own channel (Tol; Cambridge Intelligence). */
const ENRICHED_ALPHA = 1;
const UNENRICHED_ALPHA = 0.55;

/**
 * Canvas colour per DECLARED kind: the theme's hues over the kinds ranked by
 * COUNT, everything past them the theme's "other" colour, which is never a
 * category, so every colour on the canvas is on the key.
 *
 * Node kinds are user-declared and open-ended — this corpus carries 25 — so no
 * palette can separate them all, and a scheme that tries produces 25 neighbouring
 * hues nobody can tell apart. Ranking by count spends the separable colours on
 * what is actually on screen, and makes the palette agree with the legend, which
 * is also count-ordered: a name-ordered palette hands the six legend rows six
 * arbitrary hues that may be near-identical.
 *
 * Count rank, so a kind crossing another in count DOES swap two colours. Ties
 * break on name, so a given graph always draws the same way.
 */
export function kindPalette(
  kindCounts: ReadonlyMap<string, number>,
  colors: GraphColors = FALLBACK_GRAPH_COLORS,
): Map<string, { readonly css: string; readonly rgba: Rgba }> {
  const palette = new Map<string, { css: string; rgba: Rgba }>();
  const ranked = [...kindCounts].sort(
    (a, b) => b[1] - a[1] || a[0].localeCompare(b[0]),
  );
  for (let rank = 0; rank < ranked.length; rank += 1) {
    const hue = HUES[rank];
    palette.set(
      ranked[rank][0],
      hue === undefined
        ? { css: colors.other, rgba: colors.otherRgba }
        : { css: colors.hue[hue], rgba: colors.hueRgba[hue] },
    );
  }
  return palette;
}

/** One row of the generated colour key: what a colour on the canvas means. */
export interface LegendEntry {
  readonly kind: string;
  readonly count: number;
  readonly color: string;
}

/**
 * Cosmos.gl render inputs projected from a {@link HyllaGraph}, plus the
 * bidirectional id↔index maps and EXACT visible-count math the HUD/nav read.
 * All typed arrays are index-aligned by point index (0..total-1).
 */
export interface CosmosInput {
  /** Each point keeps its index when the reader filters by kind. */
  readonly pointKinds: Uint32Array;
  readonly kindNames: readonly string[];
  /** `setPointPositions` payload — flat `[x0,y0,x1,y1,…]`, length `2*total`. */
  readonly pointPositions: Float32Array;
  /** `setPointColors` payload — flat RGBA `[r0,g0,b0,a0,…]`, length `4*total`. */
  readonly pointColors: Float32Array;
  /** `setPointSizes` payload — `[s0,s1,…]`, length `total`; hidden nodes = 0. */
  readonly pointSizes: Float32Array;
  /** `setLinks` payload — flat index pairs `[src0,tgt0,src1,tgt1,…]`, length
   * `2*linkCount`; links touching a hidden endpoint are excluded. */
  readonly links: Float32Array;
  /** `setLinkColors` payload - one RGBA tuple per emitted link, length
   * `4*linkCount`, index-aligned with {@link links}. */
  readonly linkColors: Float32Array;
  /** `setLinkWidths` payload - one width per emitted link, length
   * `linkCount`, index-aligned with {@link links}. */
  readonly linkWidths: Float32Array;
  /** Per emitted link index that stands for folded chain members, the point
   * indices of the folded nodes behind its source end and behind its target
   * end. Under a pin, a link joins a container that stands for folded chain
   * members to a lit neighbour of theirs, so it leads to each of them; a link
   * absent here stands for nothing folded. */
  readonly linkFoldedEnds: ReadonlyMap<
    number,
    readonly [readonly number[], readonly number[]]
  >;
  /** 1 per point on the selection's chain, the selection included; `null`
   * when nothing visible is selected. Length `total`. */
  readonly lit: Uint8Array | null;
  /** id → point index (the index into every point array above). */
  readonly idToIndex: ReadonlyMap<string, number>;
  /** point index → id (inverse of {@link idToIndex}); `indexToId[i]` is the id
   * at index `i`, length `total`. */
  readonly indexToId: readonly string[];
  /** Total nodes — ALWAYS `graph.order`; equals `pointSizes.length` (no drop). */
  readonly total: number;
  /** Nodes still visible after all filters. */
  readonly visibleCount: number;
  /** Nodes rendered size-0 by fold (hidden ⊆ graph nodes). */
  readonly hiddenCount: number;
  /** Nodes rendered size-0 because a pin shows only its chain; 0 unpinned. */
  readonly pinnedOutCount: number;
  /** The pin filter applied: only the chain's points and links are emitted. */
  readonly pinned: boolean;
  /** Links uploaded, including links hidden by kind — `links.length / 2`. */
  readonly linkCount: number;
  /** A kind mask can hide every edge without changing the topology. */
  readonly hasVisibleLinks: boolean;
  /** Every node kind present with its count and canvas colour, commonest
   * first. COMPLETE — a consumer that shows fewer rows reports the remainder. */
  readonly legend: readonly LegendEntry[];
  /** What a label over that point READS — {@link labelText} of the node's
   * name, so the pick's no-repeat rule and the reader judge the same string. */
  readonly pointLabels: readonly string[];
  /** Edge count per point index. Ranks which points are worth naming when
   * there is room for a handful of labels and not four thousand. */
  readonly pointDegrees: Int32Array;
}

/** Keep point indices and positions stable, even when no links survive. */
export function filterByKind(
  input: CosmosInput,
  kind: string | null,
): CosmosInput {
  if (kind === null) return input;
  const wanted = input.kindNames.indexOf(kind);
  const pointSizes = input.pointSizes.slice();
  const pointColors = input.pointColors.slice();
  let visibleCount = 0;
  for (let i = 0; i < input.total; i++) {
    if (input.pointKinds[i] !== wanted) {
      pointSizes[i] = 0;
      pointColors[i * 4 + 3] = 0;
    } else if (pointSizes[i] > 0) visibleCount++;
  }
  // Replacing links also rebuilds both force tables. Keep the topology and
  // make each link to a filtered point transparent instead.
  const linkColors = input.linkColors.slice();
  let hasVisibleLinks = false;
  for (let i = 0; i < input.linkCount; i++) {
    const from = input.links[i * 2];
    const to = input.links[i * 2 + 1];
    if (!pointSizes[from] || !pointSizes[to]) linkColors[i * 4 + 3] = 0;
    else if (linkColors[i * 4 + 3] > 0) hasVisibleLinks = true;
  }
  const filtered = {
    ...input,
    hasVisibleLinks,
    pointSizes,
    pointColors,
    visibleCount,
    linkColors,
  };
  const table = hoverTables.get(input);
  if (table) hoverTables.set(filtered, table);
  return filtered;
}

/** Labels drawn at once. A screenful of names is a wall of text; this is the
 * count a reader can actually take in (RULE ZERO). */
export const LABEL_BUDGET = 14;
/** Labels drawn while a chain is lit, all of them chain members: the chain is
 * what the reader asked to see, so it may name more than the resting view. */
export const LIT_LABEL_BUDGET = 24;
/** Characters a label may read before it is cut. Sized so a label never
 * overflows its own box, because a box that clips decides WHICH characters
 * survive by pixel accident rather than by what identifies the node. */
export const LABEL_MAX_CHARS = 28;

/**
 * What a name READS as over the canvas.
 *
 * CUT THE END THAT REPEATS, KEEP THE END THAT IDENTIFIES — and which end that is
 * depends on the name. A PATH shares its head with every neighbour, so cutting
 * from the right spends the whole box on what everything else also says:
 * measured on the real corpus, three DIFFERENT script nodes all read
 * `./app/src-tauri/src/modules/pty/s…`. A SYMBOL is the other way round —
 * `test_a_violation_is_present` is found by its head — so it is cut from the
 * right like ordinary prose.
 *
 * A path also keeps its last TWO segments rather than one, because a bare leaf
 * repeats across a tree (`mod.rs`, `tests`) and the parent is what separates
 * them.
 *
 * A name is a path only when it IS the node's id below the artifact — a file.
 * A declared name may hold `/` (`operator/`, `"pkg/sub"`, `Box<4 / 2>`), and
 * ingest escapes it inside the id, so such a name never ends its own id and
 * reads as written.
 */
export function labelText(name: string, id: string): string {
  const isFile = id === name || id.endsWith(`/${name}`);
  if (!isFile) return cutSymbol(name);
  const parts = name.split("/").filter((s) => s !== "" && s !== ".");
  const isPath = parts.length > 1;
  const short = parts.length > 2 ? parts.slice(-2).join("/") : parts.join("/");
  const text = short === "" ? name : short;
  if (text.length <= LABEL_MAX_CHARS || !isPath) return cutSymbol(text);
  return `…${text.slice(text.length - LABEL_MAX_CHARS + 1)}`;
}

/**
 * The name a node is shown by, on the canvas and in the list of next steps:
 * {@link labelText} of its name, or of its id when the name is blank, so no
 * node is ever shown as an empty string.
 */
export function nodeName(label: string, id: string): string {
  return labelText(label.trim() === "" ? id : label, id);
}

/**
 * The nodes one edge from `id` in `dir` that `leads` accepts, as the list of
 * next steps shows them: by {@link nodeName}, sorted by that name, then by id.
 */
export function stepItems(
  graph: HyllaGraph,
  id: string,
  dir: Direction,
  leads: (id: string) => boolean,
): StepItem[] {
  return oneEdgeAway(graph, id, dir)
    .filter((step) => leads(step.id))
    .map(
      (step): StepItem => ({
        id: step.id,
        name: nodeName(graph.getNodeAttribute(step.id, "label"), step.id),
        kind: graph.getNodeAttribute(step.id, "kind"),
        families: step.families,
      }),
    )
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}

/**
 * The folded nodes the stand-in links at `id`'s point lead to: a step from
 * `id` to one of them goes through the container drawn in its place.
 */
export function foldedLeads(input: CosmosInput, id: string): Set<string> {
  const out = new Set<string>();
  const at = input.idToIndex.get(id);
  if (at === undefined) return out;
  for (const [l, ends] of input.linkFoldedEnds) {
    if (input.links[l * 2] !== at && input.links[l * 2 + 1] !== at) continue;
    for (const folded of ends)
      for (const f of folded) if (f !== at) out.add(input.indexToId[f]);
  }
  return out;
}

/** A symbol is found by its head, so it is cut from the right. */
function cutSymbol(text: string): string {
  return text.length <= LABEL_MAX_CHARS
    ? text
    : `${text.slice(0, LABEL_MAX_CHARS - 1)}…`;
}

/** Minimum clearance between two placed labels. The X figure is a FLOOR that a
 * label wider than it raises — a fixed gap sized for a short name lets two long
 * ones sit on top of each other, which is what a screenshot showed. */
export const LABEL_GAP_X = 104;
export const LABEL_GAP_Y = 20;
/** Advance width of one character at the overlay's 11px type. Approximate BY
 * DESIGN: measuring each string costs a layout per label per frame, and the
 * only thing this feeds is a keep-or-drop decision with a pad already on it. */
const LABEL_CHAR_PX = 6.4;
/** Breathing room between two labels that are otherwise exactly adjacent. */
const LABEL_PAD_PX = 12;

/** Half the width a label claims, centred on the point it names. */
function labelHalfWidth(text: string): number {
  return (text.length * LABEL_CHAR_PX) / 2;
}

/** One point the label overlay may name, in canvas-relative screen pixels. */
export interface LabelSite {
  readonly index: number;
  readonly degree: number;
  readonly text: string;
  readonly x: number;
  readonly y: number;
  /** Selected: the user asked for THIS name, so it outranks the
   * budget, the collision rule and the repeat rule rather than competing. */
  readonly pinned: boolean;
}

/**
 * WHICH nodes get a name, given every point currently drawn on screen.
 *
 * THE RULE: the most-connected points in view, up to {@link LABEL_BUDGET}, never
 * two close enough to overlap — measured against what each one actually READS,
 * so a long name claims the room it needs — and never the same text twice, plus
 * whatever the user selected, unconditionally. Zooming shrinks "in view" to
 * one region, so that region's hubs take the labels; no zoom threshold is
 * declared anywhere, because a threshold is a number a reader cannot predict and
 * this rule is one they can.
 *
 * The repeat clause is what a screenshot taught: this corpus has a `tests`
 * module per crate and every one of them is a hub, so rank alone spent half the
 * budget writing `tests` seven times.
 */
export function pickLabelSites(
  sites: readonly LabelSite[],
  budget: number = LABEL_BUDGET,
): LabelSite[] {
  const ranked = [...sites].sort(
    (a, b) =>
      Number(b.pinned) - Number(a.pinned) ||
      b.degree - a.degree ||
      a.index - b.index,
  );
  return pickRankedLabelSites(ranked, budget);
}

/** Degrees do not change with the viewport. Preserve point order within ties. */
export function rankedPointIndices(degrees: Int32Array): Uint32Array {
  let max = 0;
  for (const degree of degrees) max = Math.max(max, degree);
  const offsets = new Uint32Array(max + 1);
  for (const degree of degrees) offsets[degree]++;
  let start = 0;
  for (let degree = max; degree >= 0; degree--) {
    const count = offsets[degree];
    offsets[degree] = start;
    start += count;
  }
  const order = new Uint32Array(degrees.length);
  for (let i = 0; i < degrees.length; i++) order[offsets[degrees[i]]++] = i;
  return order;
}

/** Selected first, then decreasing degree. Stop projecting when the budget fills. */
export function pickRankedLabelSites(
  ranked: Iterable<LabelSite>,
  budget: number,
): LabelSite[] {
  const kept: LabelSite[] = [];
  const spoken = new Set<string>();
  for (const site of ranked) {
    if (!site.pinned) {
      if (kept.length >= budget) break;
      if (spoken.has(site.text)) continue;
      const collides = kept.some((placed) => {
        const clearance = Math.max(
          LABEL_GAP_X,
          labelHalfWidth(placed.text) +
            labelHalfWidth(site.text) +
            LABEL_PAD_PX,
        );
        return (
          Math.abs(placed.x - site.x) < clearance &&
          Math.abs(placed.y - site.y) < LABEL_GAP_Y
        );
      });
      if (collides) continue;
    }
    kept.push(site);
    spoken.add(site.text);
  }
  return kept;
}

/**
 * Deterministic Vogel-spiral seed for point index `i` of `total`, in cosmos.gl
 * space units centred on the space. Even area density and a golden-angle turn,
 * so the force layout starts from an unbiased cloud and no viewer can read
 * insertion order off the first frame.
 */
export function seedPosition(i: number, total: number): [number, number] {
  const n = Math.max(total, 1);
  const angle = i * GOLDEN_ANGLE;
  const radius = SEED_RADIUS * Math.sqrt((i + 0.5) / n);
  const centre = SPACE_SIZE / 2;
  return [centre + Math.cos(angle) * radius, centre + Math.sin(angle) * radius];
}

/** Array methods like map check membership before reading an index. Both
 * operations must see a dense column without decoding it up front. */
function textColumn(
  length: number,
  read: (i: number) => string,
): readonly string[] {
  function index(key: PropertyKey): number {
    if (typeof key !== "string") return -1;
    const i = Number(key);
    return Number.isInteger(i) && i >= 0 && i < length && String(i) === key
      ? i
      : -1;
  }
  return new Proxy(new Array<string>(length), {
    get(target, key, receiver) {
      const i = index(key);
      return i < 0 ? Reflect.get(target, key, receiver) : read(i);
    },
    has(target, key) {
      return index(key) >= 0 || Reflect.has(target, key);
    },
  });
}

function pointLookup(view: CompactView): ReadonlyMap<string, number> {
  const size = view.pointKinds.length;
  function* entries(): MapIterator<[string, number]> {
    for (let i = 0; i < size; i++) yield [view.idAt(i), i];
  }
  return {
    size,
    get: (id) => view.indexOf(id),
    has: (id) => view.indexOf(id) !== undefined,
    entries,
    [Symbol.iterator]: entries,
    *keys(): MapIterator<string> {
      for (let i = 0; i < size; i++) yield view.idAt(i);
    },
    *values(): MapIterator<number> {
      for (let i = 0; i < size; i++) yield i;
    },
    forEach(callback, thisArg) {
      for (let i = 0; i < size; i++)
        callback.call(thisArg, i, view.idAt(i), this);
    },
  };
}

function pointColumns(graph: HyllaGraph) {
  const total = graph.order;
  const pointDegrees = new Int32Array(total);
  if ("columns" in graph) {
    const view = graph.columns;
    for (let i = 0; i < view.links.length; i++) pointDegrees[view.links[i]]++;
    return {
      pointDegrees,
      pointPositions: view.positions,
      pointKinds: view.pointKinds,
      kindNames: view.kindNames,
      flags: view.flags,
      idToIndex: pointLookup(view),
      indexToId: textColumn(total, (i) => view.idAt(i)),
      pointLabels: textColumn(total, (i) =>
        nodeName(view.nameAt(i), view.idAt(i)),
      ),
    };
  }
  const pointPositions = new Float32Array(total * 2);
  const pointKinds = new Uint32Array(total);
  const kinds = new Map<string, number>();
  const flags = new Uint8Array(total);
  const idToIndex = new Map<string, number>();
  const indexToId: string[] = [];
  const pointLabels: string[] = [];
  graph.forEachNode((node, attrs) => {
    const i = indexToId.length;
    idToIndex.set(node, i);
    indexToId.push(node);
    const kind = kinds.get(attrs.kind) ?? kinds.size;
    kinds.set(attrs.kind, kind);
    pointKinds[i] = kind;
    flags[i] = Number(attrs.enriched);
    pointLabels.push(nodeName(attrs.label, node));
    pointPositions.set(seedPosition(i, total), i * 2);
    pointDegrees[i] = graph.degree(node);
  });
  return {
    pointDegrees,
    pointPositions,
    pointKinds,
    kindNames: [...kinds.keys()],
    flags,
    idToIndex,
    indexToId,
    pointLabels,
  };
}

function eachEdge(
  graph: HyllaGraph,
  lookup: ReadonlyMap<string, number>,
  visit: (source: number, target: number, edge: number) => void,
) {
  if ("columns" in graph) {
    const { links } = graph.columns;
    for (let i = 0; i < links.length; i += 2)
      visit(links[i], links[i + 1], i / 2);
    return;
  }
  let edge = 0;
  graph.forEachEdge((_key, _attrs, source, target) => {
    const s = lookup.get(source);
    const t = lookup.get(target);
    if (s !== undefined && t !== undefined) visit(s, t, edge);
    edge++;
  });
}

/**
 * Project a {@link HyllaGraph} into cosmos.gl render inputs.
 *
 * Pure + side-effect-free: constructs NO cosmos `Graph` (that is FE3b), only the
 * arrays its index-keyed setters consume. Point index = `forEachNode` insertion
 * order (deterministic ⇒ stable maps + seed across rebuilds).
 *
 * @param graph  the semantic model (from `toGraphology`/`buildGraphChunked`).
 * @param hidden folded-subtree ids to render size-0 (from `useFold`); ids not in
 *   `graph` are ignored so `hiddenCount` stays a faithful visible-count input.
 * @param selection visible selected id whose whole chain (see `chain.ts`) is
 *   lit while every other point and link dims; hidden/absent ids are neutral.
 * @param colors the theme's graph colours; the fallback only when no theme is read.
 * @param pinned the selection is pinned: points off its chain are rendered
 *   size-0, as a fold hides them, and only the chain's links are emitted, so the
 *   labels, the picker and the chain walk see only the chain.
 */
export function toCosmos(
  graph: HyllaGraph,
  hidden: ReadonlySet<string> = new Set(),
  selection: string | null = null,
  colors: GraphColors = FALLBACK_GRAPH_COLORS,
  pinned = false,
): CosmosInput {
  const total = graph.order;
  const small = total < SMALL_GRAPH;
  const {
    pointDegrees,
    pointPositions,
    pointKinds,
    kindNames,
    flags,
    idToIndex,
    indexToId,
    pointLabels,
  } = pointColumns(graph);
  const pointColors = new Float32Array(total * 4);
  const pointSizes = new Float32Array(total);
  const effectiveSelection =
    selection !== null && !hidden.has(selection)
      ? (idToIndex.get(selection) ?? null)
      : null;
  const hiddenMask = new Uint8Array(total);
  let hiddenCount = 0;
  for (const id of hidden) {
    const i = idToIndex.get(id);
    if (i === undefined) continue;
    hiddenMask[i] = 1;
    hiddenCount++;
  }
  const counts = new Uint32Array(kindNames.length);
  for (let i = 0; i < total; i++) counts[pointKinds[i]]++;
  const kindCounts = new Map<string, number>();
  kindNames.forEach((kind, i) => {
    if (counts[i]) kindCounts.set(kind, counts[i]);
  });

  // The chain index shares this point order (graphology's node order) and
  // edge order, and is built once per graph, so a click costs one walk.
  const chainIndex = effectiveSelection === null ? null : chainIndexOf(graph);
  const chain =
    chainIndex === null || effectiveSelection === null
      ? null
      : walkChain(chainIndex, effectiveSelection);
  // The walk goes through folded nodes; each one is lit as its visible
  // container, so a fold never cuts the chain and a pin keeps that container.
  const lit =
    chain === null || chainIndex === null
      ? null
      : drawnChainMembers(chainIndex, chain, hiddenMask);
  // A pin hides what is off its chain the way a fold hides a subtree: size 0,
  // index kept, counted.
  let pinnedOutCount = 0;
  const isPinned = pinned && lit !== null;
  // What the fold alone hides, before the pin hides more.
  const foldHidden = isPinned ? hiddenMask.slice() : hiddenMask;
  if (isPinned) {
    for (let index = 0; index < total; index += 1) {
      if (lit[index] === 1 || hiddenMask[index] === 1) continue;
      hiddenMask[index] = 1;
      pinnedOutCount += 1;
    }
  }
  const offChainAlpha = small
    ? OFF_CHAIN_POINT_ALPHA.small
    : OFF_CHAIN_POINT_ALPHA.large;

  // Colour is a SECOND pass: the palette ranks kinds against each other, so it
  // cannot be assigned before every kind in the scope has been counted.
  const palette = kindPalette(kindCounts, colors);
  const hues = kindNames.map(
    (kind) => palette.get(kind)?.rgba ?? colors.otherRgba,
  );
  for (let index = 0; index < total; index += 1) {
    const isHidden = hiddenMask[index] === 1;
    if (!isHidden) pointSizes[index] = dotSize(pointDegrees[index], small);
    if (lit?.[index] === 1) pointSizes[index] *= LIT_POINT_SCALE;
    const rgba =
      index === effectiveSelection ? colors.primary : hues[pointKinds[index]];
    const a = flags[index] & 1 ? ENRICHED_ALPHA : UNENRICHED_ALPHA;
    pointColors[index * 4] = rgba[0];
    pointColors[index * 4 + 1] = rgba[1];
    pointColors[index * 4 + 2] = rgba[2];
    // Hidden points also go transparent so a size-0 point never flickers a pixel.
    pointColors[index * 4 + 3] = isHidden
      ? 0
      : lit === null
        ? a
        : lit[index] === 1
          ? LIT_POINT_ALPHA
          : offChainAlpha;
  }

  // Links reference POINT INDICES; drop any with a hidden endpoint (would draw
  // to an invisible point) — drops EDGES only, never nodes.
  // Pinned chains usually keep only a small fraction of a large graph.
  const capacity = isPinned ? Math.min(graph.size, 1024) : graph.size;
  let linkIndices = new Float32Array(capacity * 2);
  let linkColorValues = new Float32Array(capacity * 4);
  let linkWidthValues = new Float32Array(capacity);
  let linkCount = 0;
  const linkFoldedEnds = new Map<number, [number[], number[]]>();
  const [mr, mg, mb] = colors.muted;
  const [pr, pg, pb] = colors.primary;
  const linkNeutral = [mr, mg, mb, LINK_ALPHA[colors.mode]];
  const linkOffChain = [mr, mg, mb, OFF_CHAIN_LINK_ALPHA];
  const linkLit = [pr, pg, pb, LIT_LINK_ALPHA];
  // With no chain, each emitted link's edge number is kept, so a hover can
  // relight the links without walking the graph's edges again.
  const linkEdgeValues = chain === null ? new Int32Array(graph.size) : null;
  function emit(s: number, t: number, onChain: boolean) {
    // Several containers can stand for one folded end, exceeding the edge count.
    if (linkCount === linkWidthValues.length) {
      const grow = (old: Float32Array) => {
        const larger = new Float32Array(old.length * 2);
        larger.set(old);
        return larger;
      };
      linkIndices = grow(linkIndices);
      linkColorValues = grow(linkColorValues);
      linkWidthValues = grow(linkWidthValues);
    }
    linkIndices[linkCount * 2] = s;
    linkIndices[linkCount * 2 + 1] = t;
    const color =
      chain === null ? linkNeutral : onChain ? linkLit : linkOffChain;
    linkColorValues.set(color, linkCount * 4);
    linkWidthValues[linkCount++] = onChain ? LIT_LINK_WIDTH : LINK_WIDTH;
  }
  eachEdge(graph, idToIndex, (s, t, edgeIndex) => {
    if (hiddenMask[s] === 1 || hiddenMask[t] === 1) return;
    if (linkEdgeValues) linkEdgeValues[linkCount] = edgeIndex;
    const onChain =
      chain !== null &&
      chainIndex !== null &&
      edgeLit(
        chain,
        chainIndex.edgeUpper[edgeIndex],
        chainIndex.edgeLower[edgeIndex],
      );
    // A pin shows the chain's own links only, never one across it.
    if (isPinned && !onChain) return;
    emit(s, t, onChain);
  });
  // Under a pin, a chain member a fold hides is drawn as its containers, but
  // its own links are dropped with it, so what lies past it would float. One
  // lit link per drawn pair joins each such container to each lit neighbour
  // of the folded member and carries every folded member it stands for; where
  // a lit link already joins the pair, that link carries them instead.
  if (isPinned && hiddenCount && chain !== null && chainIndex !== null) {
    const members = chainMembers(chain);
    // Cosmos point indices fit in a float, so a pair fits in a JS integer.
    const pair = (a: number, b: number) =>
      Math.min(a, b) * total + Math.max(a, b);
    const linkOf = new Map<number, number>();
    for (let l = 0; l < linkCount; l++) {
      linkOf.set(pair(linkIndices[l * 2], linkIndices[l * 2 + 1]), l);
    }
    const findStandIns = standIns(chainIndex, foldHidden);
    const self: number[] = [];
    const drawnAs = (end: number): readonly number[] => {
      if (foldHidden[end] !== 1) {
        self[0] = end;
        return self;
      }
      return findStandIns(end);
    };
    /** Per stand-in link, the folded nodes each end carries, in first-seen order. */
    const carried = new Map<number, [Set<number>, Set<number>]>();
    /** Adds folded node `f`, if any, to one end's set. */
    const carry = (set: Set<number>, f: number): void => {
      if (f === -1) return;
      set.add(f);
    };
    eachEdge(graph, idToIndex, (s, t, edgeIndex) => {
      if (foldHidden[s] !== 1 && foldHidden[t] !== 1) return;
      if (members[s] !== 1 || members[t] !== 1) return;
      if (
        !edgeLit(
          chain,
          chainIndex.edgeUpper[edgeIndex],
          chainIndex.edgeLower[edgeIndex],
        )
      )
        return;
      for (const a of [...drawnAs(s)]) {
        for (const b of drawnAs(t)) {
          if (a === b || hiddenMask[a] === 1 || hiddenMask[b] === 1) continue;
          const key = pair(a, b);
          let l = linkOf.get(key);
          if (l === undefined) {
            l = linkCount;
            linkOf.set(key, l);
            emit(a, b, true);
          }
          let ends = carried.get(l);
          if (ends === undefined) {
            ends = [new Set(), new Set()];
            carried.set(l, ends);
          }
          const forward = linkIndices[l * 2] === a;
          carry(ends[forward ? 0 : 1], a === s ? -1 : s);
          carry(ends[forward ? 1 : 0], b === t ? -1 : t);
        }
      }
    });
    for (const [l, [from, to]] of carried)
      linkFoldedEnds.set(l, [[...from], [...to]]);
  }
  const links = linkIndices.subarray(0, linkCount * 2);
  const linkColors = linkColorValues.subarray(0, linkCount * 4);
  const linkWidths = linkWidthValues.subarray(0, linkCount);

  const input: CosmosInput = {
    pointKinds,
    kindNames,
    pointPositions,
    pointColors,
    pointSizes,
    links,
    linkColors,
    linkWidths,
    linkFoldedEnds,
    lit,
    idToIndex,
    indexToId,
    total,
    visibleCount: total - hiddenCount - pinnedOutCount,
    hiddenCount,
    pinnedOutCount,
    pinned: isPinned,
    linkCount: links.length / 2,
    hasVisibleLinks: links.length > 0,
    legend: [...kindCounts]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([kind, count]) => ({
        kind,
        count,
        color: palette.get(kind)?.css ?? colors.other,
      })),
    pointLabels,
    pointDegrees,
  };
  if (linkEdgeValues !== null)
    hoverTables.set(input, {
      graph,
      order: graph.order,
      size: graph.size,
      linkEdge: linkEdgeValues.subarray(0, linkCount),
    });
  return input;
}

/** Per input, the graph its links came from and each link's edge number. */
interface HoverTable {
  readonly graph: HyllaGraph;
  readonly order: number;
  readonly size: number;
  /** Link number → edge number in `graph`'s edge order; null where the
   * graph's drawn edges are not exactly the input's links. */
  readonly linkEdge: Int32Array | null;
}

/** Kept per input while the input lives, so a hover is one pass over typed
 * arrays and a new input gets a new table. */
const hoverTables = new WeakMap<CosmosInput, HoverTable>();

/**
 * Each of `input`'s links as an edge number of `graph`: the graph's edges in
 * order, less each one with an end that is not drawn. Null where those edges
 * are not exactly the input's links. Built once per input and graph; a graph
 * whose node or edge count changed since is read again.
 */
function hoverLinkEdges(
  graph: HyllaGraph,
  input: CosmosInput,
): Int32Array | null {
  const kept = hoverTables.get(input);
  if (
    kept !== undefined &&
    kept.graph === graph &&
    kept.order === graph.order &&
    kept.size === graph.size
  )
    return kept.linkEdge;
  const linkEdge = new Int32Array(input.linkCount);
  let link = 0;
  let fits = true;
  eachEdge(graph, input.idToIndex, (s, t, edgeIndex) => {
    // Folded links are absent; a kind filter keeps their slots transparent.
    if (input.links[link * 2] !== s || input.links[link * 2 + 1] !== t) {
      if (!(input.pointSizes[s] > 0) || !(input.pointSizes[t] > 0)) return;
      fits = false;
      return;
    }
    linkEdge[link] = edgeIndex;
    link += 1;
  });
  const table = fits && link === input.linkCount ? linkEdge : null;
  hoverTables.set(input, {
    graph,
    order: graph.order,
    size: graph.size,
    linkEdge: table,
  });
  return table;
}

/** One hover's link colours and widths, as cosmos takes them. */
interface HoverOutput {
  readonly linkColors: Float32Array;
  readonly linkWidths: Float32Array;
}

/**
 * Per input, two sets of hover outputs used in turn, and which one the next
 * hover writes. This rests on what `@cosmos.gl/graph` 3.3.0 does: it keeps
 * only the newest arrays handed to `setLinkColors`/`setLinkWidths`, and on
 * `render` copies them into its own buffers, so the set handed one hover
 * before is free to write again. An upgrade of cosmos must check this again.
 */
const hoverOutputs = new WeakMap<
  CosmosInput,
  { sets: [HoverOutput, HoverOutput]; next: 0 | 1 }
>();

/** The output set the next hover over `input` writes, `count` links long. */
function nextHoverOutput(input: CosmosInput, count: number): HoverOutput {
  let kept = hoverOutputs.get(input);
  if (kept === undefined || kept.sets[0].linkWidths.length !== count) {
    const fresh = (): HoverOutput => ({
      linkColors: new Float32Array(count * 4),
      linkWidths: new Float32Array(count),
    });
    kept = { sets: [fresh(), fresh()], next: 0 };
    hoverOutputs.set(input, kept);
  }
  const out = kept.sets[kept.next];
  kept.next = kept.next === 0 ? 1 : 0;
  return out;
}

/**
 * The link colours and widths a selection of `id` would give `input`'s
 * links, and nothing else: the hover box lights the chain of the node a
 * pointer rests on with the selection's own lit links, while every point
 * keeps its size, colour and place and every label stays. Null where the
 * links already show a selection or a pin, or where `id` is not drawn.
 *
 * The arrays are written again by the second hover after this one over the
 * same input: hand them to cosmos and render before then, or copy them. A
 * hover on every pointer rest would otherwise make new arrays the length of
 * every link, and their collection pauses the map. This code then allocates
 * under 1 KB per hover; cosmos itself still copies both arrays on each
 * render, about 2.6 MB at 130,000 links.
 */
export function hoverLinks(
  graph: HyllaGraph,
  input: CosmosInput,
  id: string,
  colors: GraphColors = FALLBACK_GRAPH_COLORS,
): { linkColors: Float32Array; linkWidths: Float32Array } | null {
  if (input.lit !== null || input.pinned) return null;
  const at = visiblePointIndex(input, id);
  if (at === undefined) return null;
  // Without a selection or a pin, the links are the graph's edges in order,
  // less each one with an end that is not drawn.
  const linkEdge = hoverLinkEdges(graph, input);
  if (linkEdge === null) return null;
  const chainIndex = chainIndexOf(graph);
  // The chain is read in the loop below and dropped, so the walk may reuse
  // its arrays.
  const chain = walkChainReused(chainIndex, at);
  const { edgeUpper, edgeLower } = chainIndex;
  const [mr, mg, mb] = colors.muted;
  const [pr, pg, pb] = colors.primary;
  const count = linkEdge.length;
  const { linkColors, linkWidths } = nextHoverOutput(input, count);
  for (let link = 0; link < count; link += 1) {
    const edgeIndex = linkEdge[link];
    const onChain = edgeLit(chain, edgeUpper[edgeIndex], edgeLower[edgeIndex]);
    const o = link * 4;
    linkColors[o] = onChain ? pr : mr;
    linkColors[o + 1] = onChain ? pg : mg;
    linkColors[o + 2] = onChain ? pb : mb;
    linkColors[o + 3] =
      input.linkColors[o + 3] === 0
        ? 0
        : onChain
          ? LIT_LINK_ALPHA
          : OFF_CHAIN_LINK_ALPHA;
    linkWidths[link] = onChain ? LIT_LINK_WIDTH : LINK_WIDTH;
  }
  return { linkColors, linkWidths };
}

/**
 * Resolves an id only when its projected point is visible. Hidden size-0 points
 * keep their stable index but may not receive Cosmos focus or camera navigation.
 */
export function visiblePointIndex(
  input: CosmosInput,
  id: string | null,
): number | undefined {
  if (id === null) return undefined;
  const index = input.idToIndex.get(id);
  return index !== undefined && input.pointSizes[index] > 0 ? index : undefined;
}
