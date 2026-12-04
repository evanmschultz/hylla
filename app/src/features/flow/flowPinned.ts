/**
 * The pinned chain of a flow: the boxes up and down from the pinned box, as
 * {@link chainOf} finds them in the whole graph, and the flow input with only
 * those boxes, which the pane lays out and draws while a box is pinned. Pure:
 * no DOM. Each costs one pass over the nodes and one over the edges.
 */

import {
  type Adjacency,
  type ChainGraph,
  chainOf,
  flowAdjacency,
} from "./flowChain";
import type { FlowInput } from "./fromBoard";
import { NO_LEVEL, type PackedLevelGraph } from "./layout/levelLayout";

/** A flow input's graph, ready to find chains in: built once per input. */
export interface FlowLinks {
  readonly graph: ChainGraph;
  /** Each node's index, by id. */
  readonly at: ReadonlyMap<string, number>;
  readonly down: Adjacency;
  readonly up: Adjacency;
}

export function flowLinks(input: FlowInput): FlowLinks {
  const graph = {
    nodes: input.nodes,
    edges: input.edges,
    upper: input.graph.upper,
    lower: input.graph.lower,
  };
  const at = new Map(input.nodes.map((node, i) => [node.id, i]));
  return { graph, at, ...flowAdjacency(graph) };
}

/** The ids of the chain through a box; null when the graph lacks the box. */
export function chainNodes(
  links: FlowLinks,
  id: string,
): ReadonlySet<string> | null {
  const start = links.at.get(id);
  return start === undefined
    ? null
    : chainOf(links.graph, links.down, links.up, start).nodes;
}

/** A flow input cut to some of its boxes, and how many boxes it leaves out. */
export interface SubFlow {
  readonly input: FlowInput;
  readonly hidden: number;
}

/**
 * The input with only the boxes `keep` names, in their order, and the edges
 * whose two ends both stay, each with its kind. Given levels are made dense,
 * so a chain that skips a column lays out with no empty band; tie ranks are
 * ranked again among the boxes kept. A cut that hides a box is not the whole
 * read, and counts none of the edges the read could not draw: an end of such
 * an edge is no box of the read, so no chain can be said to hold it.
 */
export function subFlowInput(
  input: FlowInput,
  keep: ReadonlySet<string>,
): SubFlow {
  const n = input.nodes.length;
  const to = new Int32Array(n).fill(-1);
  const from: number[] = [];
  for (let i = 0; i < n; i += 1) {
    if (keep.has(input.nodes[i].id)) {
      to[i] = from.length;
      from.push(i);
    }
  }
  const g = input.graph;
  const upper: number[] = [];
  const lower: number[] = [];
  const kind: number[] = [];
  const edges: FlowInput["edges"][number][] = [];
  for (let e = 0; e < g.upper.length; e += 1) {
    const u = g.upper[e];
    const l = g.lower[e];
    // An end out of range is dropped by the layout too.
    const nu = u >= 0 && u < n ? to[u] : -1;
    const nl = l >= 0 && l < n ? to[l] : -1;
    if (nu < 0 || nl < 0) continue;
    upper.push(nu);
    lower.push(nl);
    kind.push(g.kind[e]);
    edges.push(input.edges[e]);
  }
  const pick = <T extends Float64Array | Int32Array>(
    arr: T | undefined,
    make: (length: number) => T,
  ): T | undefined => {
    if (arr === undefined) return undefined;
    const out = make(from.length);
    from.forEach((i, j) => {
      out[j] = arr[i];
    });
    return out;
  };
  const width = pick(input.width, (m) => new Float64Array(m)) as Float64Array;
  const height = pick(input.height, (m) => new Float64Array(m)) as Float64Array;
  const graph: PackedLevelGraph = {
    width,
    height,
    upper: Int32Array.from(upper),
    lower: Int32Array.from(lower),
    kind: Uint8Array.from(kind),
    ...optional("level", denseLevels(pick(g.level, (m) => new Int32Array(m)))),
    ...optional(
      "group",
      pick(g.group, (m) => new Int32Array(m)),
    ),
    ...optional(
      "order",
      pick(g.order, (m) => new Float64Array(m)),
    ),
    ...optional(
      "blockKey",
      pick(g.blockKey, (m) => new Float64Array(m)),
    ),
    ...optional("tieRank", ranks(pick(g.tieRank, (m) => new Int32Array(m)))),
  };
  const focus =
    input.focus !== null && keep.has(input.focus) ? input.focus : null;
  const cuts = from.length < n;
  return {
    input: {
      graph,
      width,
      height,
      nodes: from.map((i) => input.nodes[i]),
      edges,
      focus,
      whole: cuts ? false : input.whole,
      dropped: cuts ? 0 : input.dropped,
    },
    hidden: n - from.length,
  };
}

/** A field set only when it has a value: a packed graph leaves out "none". */
const optional = <K extends string, V>(key: K, value: V | undefined) =>
  (value === undefined ? {} : { [key]: value }) as Partial<Record<K, V>>;

/** Each given level as its rank among the levels given; NO_LEVEL stays.
 * Mixed with NO_LEVEL, a box the layout places under a given parent can
 * share a band with its own given child (card
 * d228f48d-e26d-43f5-97c4-fe0f69f571a8); no caller mixes them today. */
function denseLevels(level: Int32Array | undefined): Int32Array | undefined {
  if (level === undefined) return undefined;
  const used = [...new Set(level)].filter((l) => l !== NO_LEVEL);
  used.sort((p, q) => p - q);
  const rank = new Map(used.map((l, r) => [l, r]));
  return level.map((l) => (l === NO_LEVEL ? NO_LEVEL : (rank.get(l) ?? l)));
}

/** A permutation of 0 to n - 1 in the order of the given keys. */
function ranks(keys: Int32Array | undefined): Int32Array | undefined {
  if (keys === undefined) return undefined;
  const order = Array.from(keys.keys()).sort((p, q) => keys[p] - keys[q]);
  const out = new Int32Array(keys.length);
  order.forEach((i, r) => {
    out[i] = r;
  });
  return out;
}
