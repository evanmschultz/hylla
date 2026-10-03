/**
 * Copied from app/src/features/graph/toCosmos.ts. The code is the same; the
 * long comments are shortened and `hexToRgb` is exported. The plan view adds
 * its own chain colouring on top of the arrays this returns (planCosmos.ts).
 *
 * Pure {@link HyllaGraph} → cosmos.gl projection — the render-input seam between
 * the graphology semantic model (from `toGraphology`) and the WebGL cosmos.gl
 * renderer.
 *
 * Because cosmos.gl's setters are index-keyed, the id↔index map is the
 * load-bearing artifact: selection/hover/fold all round-trip a string id
 * through it. It is BIDIRECTIONAL and STABLE — point index = graphology
 * insertion order (`forEachNode`).
 *
 * SEED POSITIONS ARE A STARTING CONFIGURATION FOR THE FORCE LAYOUT, NEVER THE
 * PICTURE.
 *
 * FOLD (NO SILENT CAPS): hidden nodes are rendered SIZE-0 — kept in every point
 * array so `total` and every point index are preserved. Links with a hidden
 * endpoint are omitted from the link array; that drops EDGES only, never
 * nodes, and the count is reported via `linkCount`.
 */

import type { HyllaGraph } from "./toGraphology";

/** cosmos.gl simulation space edge (its `spaceSize` default; larger values
 * crash some devices per the library's own note). Seed positions and the
 * renderer config MUST agree on it, so it is exported rather than restated. */
export const SPACE_SIZE = 4096;
/** Seed disc radius — leaves the force layout room to expand without starting
 * points against the space wall, where they pile up instead of spreading. */
const SEED_RADIUS = SPACE_SIZE * 0.3;
/** Vogel spiral turn. Irrational vs 2π, so neighbouring indices never share a
 * ray: the property that stops an index-ordered seed reading as spokes. */
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

/** Selected point accent. Immediate neighbors retain their semantic kind hue. */
const COLOR_SELECTED: readonly [number, number, number, number] = [
  0.35, 0.72, 1, 1,
];
/** Alpha for visible points outside the selected node's immediate neighborhood.
 * Dimmed, NOT erased: the rest of the graph is the context that makes a selection
 * mean anything, and a value tuned against a black canvas goes white-on-white
 * once the canvas follows a light theme. */
const UNRELATED_POINT_ALPHA = 0.28;
/** Mid-grey at low alpha — legible over a light AND a dark canvas, and chromatic
 * on neither, so kind hue stays the only categorical channel on screen. */
const COLOR_LINK_NEUTRAL: readonly [number, number, number, number] = [
  0.48, 0.5, 0.56, 0.3,
];
const COLOR_LINK_INCIDENT: readonly [number, number, number, number] = [
  0.35, 0.72, 1, 0.95,
];
const COLOR_LINK_UNRELATED: readonly [number, number, number, number] = [
  0.48, 0.5, 0.56, 0.14,
];
/** A summarised node is drawn solid and an unsummarised one faded. Enrichment is
 * STATE, and state on a second hue collapses a categorical palette, so it takes
 * its own channel. */
const ENRICHED_ALPHA = 1;
const UNENRICHED_ALPHA = 0.55;

/**
 * Paul Tol's `bright` scheme minus its grey (https://sronpersonalpages.nl/~pault/).
 * Colour-blind safe and high-chroma enough to read on both a light and a dark
 * canvas.
 */
export const KIND_COLORS: readonly string[] = [
  "#4477AA",
  "#EE6677",
  "#228833",
  "#CCBB44",
  "#66CCEE",
  "#AA3377",
];
/** Tol's reserved grey. Never a category — it is what "not one of the named
 * kinds" looks like, so every colour on the canvas is on the key. */
export const OTHER_KIND_COLOR = "#BBBBBB";

/**
 * Canvas colour per DECLARED kind: the {@link KIND_COLORS} palette over the
 * kinds ranked by COUNT, everything past it {@link OTHER_KIND_COLOR}.
 * Ties break on name, so a given graph always draws the same way.
 */
export function kindPalette(
  kindCounts: ReadonlyMap<string, number>,
): Map<string, string> {
  const palette = new Map<string, string>();
  const ranked = [...kindCounts].sort(
    (a, b) => b[1] - a[1] || a[0].localeCompare(b[0]),
  );
  for (let rank = 0; rank < ranked.length; rank += 1) {
    palette.set(ranked[rank][0], KIND_COLORS[rank] ?? OTHER_KIND_COLOR);
  }
  return palette;
}

/** `#RRGGBB` → cosmos.gl's 0–1 channels. */
export function hexToRgb(hex: string): [number, number, number] {
  const value = Number.parseInt(hex.slice(1), 16);
  return [
    ((value >> 16) & 0xff) / 255,
    ((value >> 8) & 0xff) / 255,
    (value & 0xff) / 255,
  ];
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
  readonly pointPositions: Float32Array;
  readonly pointColors: Float32Array;
  readonly pointSizes: Float32Array;
  readonly links: Float32Array;
  readonly linkColors: Float32Array;
  readonly idToIndex: ReadonlyMap<string, number>;
  readonly indexToId: readonly string[];
  readonly total: number;
  readonly visibleCount: number;
  readonly hiddenCount: number;
  readonly linkCount: number;
  readonly legend: readonly LegendEntry[];
  readonly pointLabels: readonly string[];
  readonly pointDegrees: Int32Array;
}

/** Labels drawn at once. A screenful of names is a wall of text; this is the
 * count a reader can actually take in (RULE ZERO). */
export const LABEL_BUDGET = 14;
/** Characters a label may read before it is cut. */
export const LABEL_MAX_CHARS = 28;

/**
 * What a name READS as over the canvas.
 *
 * CUT THE END THAT REPEATS, KEEP THE END THAT IDENTIFIES. A PATH keeps its last
 * two segments; a SYMBOL is cut from the right like ordinary prose.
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

/** A symbol is found by its head, so it is cut from the right. */
function cutSymbol(text: string): string {
  return text.length <= LABEL_MAX_CHARS
    ? text
    : `${text.slice(0, LABEL_MAX_CHARS - 1)}…`;
}

/** Minimum clearance between two placed labels. */
export const LABEL_GAP_X = 104;
export const LABEL_GAP_Y = 20;
/** Advance width of one character at the overlay's 11px type. Approximate BY
 * DESIGN. */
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
  /** Selected or hovered: the user asked for THIS name, so it outranks the
   * budget, the collision rule and the repeat rule rather than competing. */
  readonly pinned: boolean;
}

/**
 * WHICH nodes get a name, given every point currently drawn on screen.
 *
 * THE RULE: the most-connected points in view, up to {@link LABEL_BUDGET}, never
 * two close enough to overlap, and never the same text twice, plus whatever the
 * user selected or is pointing at, unconditionally.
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
 * space units centred on the space.
 */
export function seedPosition(i: number, total: number): [number, number] {
  const n = Math.max(total, 1);
  const angle = i * GOLDEN_ANGLE;
  const radius = SEED_RADIUS * Math.sqrt((i + 0.5) / n);
  const centre = SPACE_SIZE / 2;
  return [centre + Math.cos(angle) * radius, centre + Math.sin(angle) * radius];
}

/**
 * Project a graphology {@link HyllaGraph} into cosmos.gl render inputs.
 *
 * @param graph  the semantic model.
 * @param hidden ids to render size-0; ids not in `graph` are ignored.
 * @param selection visible selected id whose immediate neighborhood stays
 *   legible while unrelated points and links dim; hidden/absent ids are neutral.
 */
export function toCosmos(
  graph: HyllaGraph,
  hidden: ReadonlySet<string> = new Set(),
  selection: string | null = null,
): CosmosInput {
  const total = graph.order;
  const pointPositions = new Float32Array(total * 2);
  const pointColors = new Float32Array(total * 4);
  const pointSizes = new Float32Array(total);
  const idToIndex = new Map<string, number>();
  const indexToId: string[] = new Array<string>(total);
  const effectiveSelection =
    selection !== null && graph.hasNode(selection) && !hidden.has(selection)
      ? selection
      : null;
  const neighborhood =
    effectiveSelection === null
      ? null
      : new Set([effectiveSelection, ...graph.neighbors(effectiveSelection)]);

  let i = 0;
  let hiddenCount = 0;
  const kindCounts = new Map<string, number>();
  const kindAt: string[] = new Array<string>(total);
  const enrichedAt: boolean[] = new Array<boolean>(total);
  const pointLabels: string[] = new Array<string>(total);
  const pointDegrees = new Int32Array(total);
  graph.forEachNode((node, attrs) => {
    idToIndex.set(node, i);
    indexToId[i] = node;
    kindAt[i] = attrs.kind;
    enrichedAt[i] = attrs.enriched;
    pointLabels[i] = labelText(attrs.label, node);
    kindCounts.set(attrs.kind, (kindCounts.get(attrs.kind) ?? 0) + 1);

    const [x, y] = seedPosition(i, total);
    pointPositions[i * 2] = x;
    pointPositions[i * 2 + 1] = y;

    const isHidden = hidden.has(node);
    if (isHidden) hiddenCount += 1;

    const degree = graph.degree(node);
    pointDegrees[i] = degree;
    pointSizes[i] = isHidden ? 0 : 2 + Math.min(Math.sqrt(degree), 8);

    i += 1;
  });

  const palette = kindPalette(kindCounts);
  for (let index = 0; index < total; index += 1) {
    const node = indexToId[index];
    const isHidden = hidden.has(node);
    const [r, g, b, a] =
      node === effectiveSelection
        ? COLOR_SELECTED
        : [
            ...hexToRgb(palette.get(kindAt[index]) ?? OTHER_KIND_COLOR),
            enrichedAt[index] ? ENRICHED_ALPHA : UNENRICHED_ALPHA,
          ];
    pointColors[index * 4] = r;
    pointColors[index * 4 + 1] = g;
    pointColors[index * 4 + 2] = b;
    pointColors[index * 4 + 3] = isHidden
      ? 0
      : neighborhood !== null && !neighborhood.has(node)
        ? UNRELATED_POINT_ALPHA
        : a;
  }

  const linkIndices: number[] = [];
  const linkColorValues: number[] = [];
  graph.forEachEdge((_edge, _edgeAttrs, source, target) => {
    if (hidden.has(source) || hidden.has(target)) return;
    const s = idToIndex.get(source);
    const t = idToIndex.get(target);
    if (s === undefined || t === undefined) return;
    linkIndices.push(s, t);
    const color =
      effectiveSelection === null
        ? COLOR_LINK_NEUTRAL
        : source === effectiveSelection || target === effectiveSelection
          ? COLOR_LINK_INCIDENT
          : COLOR_LINK_UNRELATED;
    linkColorValues.push(...color);
  });
  const links = Float32Array.from(linkIndices);
  const linkColors = Float32Array.from(linkColorValues);

  return {
    pointPositions,
    pointColors,
    pointSizes,
    links,
    linkColors,
    idToIndex,
    indexToId,
    total,
    visibleCount: total - hiddenCount,
    hiddenCount,
    linkCount: links.length / 2,
    legend: [...kindCounts]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([kind, count]) => ({
        kind,
        count,
        color: palette.get(kind) ?? OTHER_KIND_COLOR,
      })),
    pointLabels,
    pointDegrees,
  };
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
