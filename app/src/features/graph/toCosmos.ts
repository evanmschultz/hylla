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
 * artifact: selection/hover/fold all round-trip a string id through it. It is
 * BIDIRECTIONAL ({@link CosmosInput.idToIndex} + {@link CosmosInput.indexToId})
 * and STABLE — point index = graphology insertion order (`forEachNode`), which
 * is deterministic for a given model, so two builds of the same input yield
 * identical maps AND identical seed positions (no `Math.random`; mirrors
 * `seedLayout`'s ring scatter for visual parity).
 *
 * FOLD (NO SILENT CAPS, SPEC §1.1.22 / HYLLA.md §9): hidden (folded-subtree)
 * nodes are rendered SIZE-0 — kept in every point array so `total` and every
 * point index are preserved (ZERO nodes dropped; index never shifts on a fold
 * toggle). {@link CosmosInput.visibleCount} = `total − hiddenCount` is EXACT and
 * HUD-renderable as `rendered == total`. Links with a hidden endpoint are
 * omitted from the link array (they'd draw to an invisible point) — that drops
 * EDGES only, never nodes, and the count is reported via `linkCount`.
 */

import type { HyllaGraph } from "./toGraphology";

/** RGBA (0–1 per channel) for a normal point — mirrors cosmos.gl's
 * `pointDefaultColor` '#b3b3b3' (0xb3/0xff ≈ 0.702) so unstyled == default. */
const COLOR_BASE: readonly [number, number, number, number] = [
  0.702, 0.702, 0.702, 1,
];
/** RGBA for an enriched point (a grounded summary exists) — green tint so the
 * enrichment frontier reads at a glance without a per-frame reducer. */
const COLOR_ENRICHED: readonly [number, number, number, number] = [
  0.4, 0.8, 0.55, 1,
];
/** Selected point accent. Immediate neighbors retain their semantic base tint. */
const COLOR_SELECTED: readonly [number, number, number, number] = [
  0.35, 0.72, 1, 1,
];
/** Alpha for visible points outside the selected node's immediate neighborhood. */
const UNRELATED_POINT_ALPHA = 0.12;
/** Neutral, selected-incident, and unrelated link RGBA values. */
const COLOR_LINK_BASE: readonly [number, number, number, number] = [
  0.4, 0.4, 0.4, 0.42,
];
const COLOR_LINK_INCIDENT: readonly [number, number, number, number] = [
  0.35, 0.72, 1, 0.95,
];
const COLOR_LINK_UNRELATED: readonly [number, number, number, number] = [
  0.4, 0.4, 0.4, 0.07,
];

/**
 * Cosmos.gl render inputs projected from a {@link HyllaGraph}, plus the
 * bidirectional id↔index maps and EXACT visible-count math the HUD/nav read.
 * All typed arrays are index-aligned by point index (0..total-1).
 */
export interface CosmosInput {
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
  /** id → point index (the index into every point array above). */
  readonly idToIndex: ReadonlyMap<string, number>;
  /** point index → id (inverse of {@link idToIndex}); `indexToId[i]` is the id
   * at index `i`, length `total`. */
  readonly indexToId: readonly string[];
  /** Total nodes — ALWAYS `graph.order`; equals `pointSizes.length` (no drop). */
  readonly total: number;
  /** Nodes rendered visibly — EXACT `total − hiddenCount`. */
  readonly visibleCount: number;
  /** Nodes rendered size-0 by fold (hidden ⊆ graph nodes). */
  readonly hiddenCount: number;
  /** Links emitted (both endpoints visible) — `links.length / 2`. */
  readonly linkCount: number;
}

/**
 * Deterministic ring-scatter position for point index `i` of `total` — the SAME
 * formula as `seedLayout` (GraphCanvas) so the cosmos view and any sigma view
 * agree, and so two builds are byte-identical (pure `i`, no RNG). Returns the
 * `[x, y]` pair written into the flat positions array.
 */
function seedPosition(i: number, total: number): [number, number] {
  const n = Math.max(total, 1);
  const angle = (i / n) * Math.PI * 2;
  const radius = 0.5 + (i % 97) / 97;
  return [Math.cos(angle) * radius, Math.sin(angle) * radius];
}

/**
 * Project a graphology {@link HyllaGraph} into cosmos.gl render inputs.
 *
 * Pure + side-effect-free: constructs NO cosmos `Graph` (that is FE3b), only the
 * arrays its index-keyed setters consume. Point index = `forEachNode` insertion
 * order (deterministic ⇒ stable maps + seed across rebuilds).
 *
 * @param graph  the semantic model (from `toGraphology`/`buildGraphChunked`).
 * @param hidden folded-subtree ids to render size-0 (from `useFold`); ids not in
 *   `graph` are ignored so `hiddenCount` stays a faithful visible-count input.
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
  graph.forEachNode((node, attrs) => {
    idToIndex.set(node, i);
    indexToId[i] = node;

    const [x, y] = seedPosition(i, total);
    pointPositions[i * 2] = x;
    pointPositions[i * 2 + 1] = y;

    const isHidden = hidden.has(node);
    if (isHidden) hiddenCount += 1;

    // Size-by-degree (hubs read bigger) mirroring seedLayout; hidden ⇒ 0 so the
    // point stays indexed but is not drawn — no node dropped (SPEC §1.1.22).
    pointSizes[i] = isHidden
      ? 0
      : 2 + Math.min(Math.sqrt(graph.degree(node)), 8);

    const semanticColor = attrs.enriched ? COLOR_ENRICHED : COLOR_BASE;
    const [r, g, b, a] =
      node === effectiveSelection ? COLOR_SELECTED : semanticColor;
    pointColors[i * 4] = r;
    pointColors[i * 4 + 1] = g;
    pointColors[i * 4 + 2] = b;
    // Hidden points also go transparent so a size-0 point never flickers a pixel.
    pointColors[i * 4 + 3] = isHidden
      ? 0
      : neighborhood !== null && !neighborhood.has(node)
        ? UNRELATED_POINT_ALPHA
        : a;

    i += 1;
  });

  // Links reference POINT INDICES; drop any with a hidden endpoint (would draw
  // to an invisible point) — drops EDGES only, never nodes.
  const linkIndices: number[] = [];
  const linkColorValues: number[] = [];
  graph.forEachEdge((_edge, _attrs, source, target) => {
    if (hidden.has(source) || hidden.has(target)) return;
    const s = idToIndex.get(source);
    const t = idToIndex.get(target);
    if (s === undefined || t === undefined) return; // unreachable: endpoints are graph nodes
    linkIndices.push(s, t);
    const color =
      effectiveSelection === null
        ? COLOR_LINK_BASE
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
