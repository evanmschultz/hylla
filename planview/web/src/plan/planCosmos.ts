/**
 * The plan's colouring on top of toCosmos: the whole chain lit, everything
 * else dimmed, and an option's targets marked while it is previewed.
 */

import type { EdgeFamily, GraphView } from "@/lib/hylla";
import {
  type CosmosInput,
  hexToRgb,
  toCosmos,
} from "@/features/graph/toCosmos";
import type { HyllaGraph } from "@/features/graph/toGraphology";
import type { EdgeKind, PlanData } from "./api";
import { type Chain, onChainPath } from "./chain";
import { nodeKind } from "./kinds";

const COLOR_FOCUS: readonly [number, number, number, number] = [0.35, 0.72, 1, 1];
const DIM_ALPHA = 0.18;
const LINK_CHAIN: readonly [number, number, number, number] = [0.35, 0.72, 1, 0.95];
const LINK_REST: readonly [number, number, number, number] = [0.48, 0.5, 0.56, 0.45];
const LINK_DIM: readonly [number, number, number, number] = [0.48, 0.5, 0.56, 0.1];
/** A blocked-by wait: amber, apart from the chain's blue (DL-469 item 2). */
const LINK_WAIT: readonly [number, number, number, number] = [0.94, 0.62, 0.2, 0.9];
const LINK_WAIT_DIM: readonly [number, number, number, number] = [0.94, 0.62, 0.2, 0.25];
/** Where two md files touch: teal, its own colour (the flow's `--touch`). */
const LINK_TOUCH: readonly [number, number, number, number] = [0.58, 0.89, 0.84, 0.95];
const LINK_TOUCH_DIM: readonly [number, number, number, number] = [0.58, 0.89, 0.84, 0.2];
export const PREVIEW_HEX = "#AA3377";
/** cosmos.gl link style codes: 0 solid, 1 dashed. */
const SOLID = 0;
const DASHED = 1;

export interface PlanCosmosInput extends CosmosInput {
  readonly linkStyles: Float32Array;
  /** How hard each link pulls its ends together: a link between files pulls not at all, so each file keeps its own place. */
  readonly linkStrength: Float32Array;
  readonly outlined: number[];
}

/**
 * The edge kinds the knowledge graph draws: `changes` only while the chain
 * counts it. `touches` is not a cosmos link: a straight line between the two
 * files would run over every dot and name between them, so it is drawn over
 * the canvas instead, routed round them (PlanCosmosCanvas).
 */
export function drawnKinds(counted: ReadonlySet<EdgeKind>): ReadonlySet<EdgeKind> {
  const kinds = new Set<EdgeKind>(["contains", "shapes", "blocked_by"]);
  if (counted.has("changes")) kinds.add("changes");
  return kinds;
}

/** The plan as the wire shape the copied graphology builder reads. */
export function toView(data: PlanData, kinds: ReadonlySet<EdgeKind>): GraphView {
  const hasChildren = new Set(
    data.edges.filter((e) => e.kind === "contains").map((e) => e.from),
  );
  return {
    nodes: data.nodes.map((n) => ({
      id: n.id,
      name: n.title,
      kind: nodeKind(n),
      has_children: hasChildren.has(n.id),
      enriched: true,
    })),
    edges: data.edges
      .filter((e) => kinds.has(e.kind))
      .map((e) => ({
        from: e.from,
        to: e.to,
        edge_family: e.kind as EdgeFamily,
        relation_kind: null,
      })),
  };
}

/**
 * `counted` = the edge kinds the chain walks (the options panel). An edge is
 * lit only when its kind is counted and it lies on a path through the focus.
 */
export function planCosmos(
  graph: HyllaGraph,
  hidden: ReadonlySet<string>,
  chain: Chain | null,
  preview: ReadonlySet<string>,
  counted: ReadonlySet<EdgeKind>,
): PlanCosmosInput {
  const base = toCosmos(graph, hidden, null);
  const pointColors = new Float32Array(base.pointColors);
  const [pr, pg, pb] = hexToRgb(PREVIEW_HEX);
  const outlined: number[] = [];
  for (let i = 0; i < base.total; i += 1) {
    const id = base.indexToId[i];
    if (hidden.has(id)) continue;
    if (preview.has(id)) {
      pointColors.set([pr, pg, pb, 1], i * 4);
      outlined.push(i);
      continue;
    }
    if (chain === null) continue;
    if (id === chain.focus) pointColors.set(COLOR_FOCUS, i * 4);
    else if (!chain.all.has(id)) pointColors[i * 4 + 3] = DIM_ALPHA;
  }

  // Links come out of toCosmos in graph edge order, skipping hidden ends;
  // walk the same order so colour and style stay index-aligned.
  const linkColors = new Float32Array(base.linkCount * 4);
  const linkStyles = new Float32Array(base.linkCount);
  const linkStrength = new Float32Array(base.linkCount).fill(1);
  let k = 0;
  graph.forEachEdge((_e, attrs, source, target) => {
    if (hidden.has(source) || hidden.has(target)) return;
    const lit = chain !== null && counted.has(attrs.edgeFamily) && onChainPath(chain, source, target);
    if (attrs.edgeFamily === "blocked_by") {
      const near = chain === null || source === chain.focus || target === chain.focus || lit;
      linkColors.set(near ? LINK_WAIT : LINK_WAIT_DIM, k * 4);
      linkStyles[k] = DASHED;
    } else if (attrs.edgeFamily === "touches") {
      const near = chain === null || source === chain.focus || target === chain.focus;
      linkColors.set(near ? LINK_TOUCH : LINK_TOUCH_DIM, k * 4);
      linkStyles[k] = SOLID;
      linkStrength[k] = 0;
    } else {
      const color = chain === null ? LINK_REST : lit ? LINK_CHAIN : LINK_DIM;
      linkColors.set(color, k * 4);
      linkStyles[k] = attrs.edgeFamily === "shapes" ? SOLID : DASHED;
    }
    k += 1;
  });
  if (k !== base.linkCount) {
    throw new Error(`link count mismatch: ${k} styled, ${base.linkCount} drawn`);
  }
  return { ...base, pointColors, linkColors, linkStyles, linkStrength, outlined };
}
