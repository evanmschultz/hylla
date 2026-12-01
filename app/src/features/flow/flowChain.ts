/**
 * The chain through a box of a flow graph: every box and level edge above
 * and below it, as the flow views light it. Wait edges are left out, as they
 * place no box. The adjacency is built once per graph, so a chain costs what
 * it holds, not the whole graph.
 */

import type { FlowEdgeContent, FlowNodeContent } from "./FlowSurface";

/** The parts of a flow graph a chain is found in, by node and edge index. */
export interface ChainGraph {
  readonly nodes: readonly Pick<FlowNodeContent, "id">[];
  readonly edges: readonly Pick<FlowEdgeContent, "id" | "kind">[];
  /** Each edge's upper and lower box, by node index. */
  readonly upper: Int32Array;
  readonly lower: Int32Array;
}

/** The level edges out of each box, one way: CSR, built once per graph. */
export interface Adjacency {
  readonly start: Int32Array;
  readonly edges: Int32Array;
}

function adjacency(graph: ChainGraph, from: Int32Array): Adjacency {
  const n = graph.nodes.length;
  const start = new Int32Array(n + 1);
  for (let e = 0; e < from.length; e += 1) {
    if (graph.edges[e].kind !== "wait") start[from[e] + 1] += 1;
  }
  for (let i = 0; i < n; i += 1) start[i + 1] += start[i];
  const fill = start.slice(0, n);
  const edges = new Int32Array(start[n]);
  for (let e = 0; e < from.length; e += 1) {
    if (graph.edges[e].kind !== "wait") edges[fill[from[e]]++] = e;
  }
  return { start, edges };
}

/** The chain through a box: every box and edge above and below it. */
export function chainOf(
  graph: ChainGraph,
  down: Adjacency,
  up: Adjacency,
  start: number,
): { nodes: Set<string>; edges: Set<string> } {
  const nodes = new Set<number>([start]);
  const edges = new Set<number>();
  const walk = (out: Adjacency, to: Int32Array) => {
    const queue = [start];
    const seen = new Set<number>([start]);
    while (queue.length > 0) {
      const at = queue.pop() as number;
      for (let j = out.start[at]; j < out.start[at + 1]; j += 1) {
        const e = out.edges[j];
        edges.add(e);
        if (!seen.has(to[e])) {
          seen.add(to[e]);
          nodes.add(to[e]);
          queue.push(to[e]);
        }
      }
    }
  };
  walk(down, graph.lower);
  walk(up, graph.upper);
  return {
    nodes: new Set([...nodes].map((i) => graph.nodes[i].id)),
    edges: new Set([...edges].map((e) => graph.edges[e].id)),
  };
}

/** Both ways of a graph's level edges, for chainOf. */
export function flowAdjacency(graph: ChainGraph): {
  down: Adjacency;
  up: Adjacency;
} {
  return {
    down: adjacency(graph, graph.upper),
    up: adjacency(graph, graph.lower),
  };
}
