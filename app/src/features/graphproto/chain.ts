/**
 * The two walks every graph view here shares: a node's chain (what it relies
 * on, and what relies on it) and each node's dependency level.
 *
 * Direction is one rule for both tabs: an edge `from → to` means `from` relies
 * on `to`. Up (left on screen) follows edges out; down (right) follows them in.
 */

import type { HyllaGraph } from "@/features/graph/toGraphology";

/** How far a chain is lit: one step, two, or the whole chain. */
export type Depth = 1 | 2 | "all";

export interface Chain {
  focus: string;
  /** What the focus relies on, by distance in steps. */
  up: ReadonlyMap<string, number>;
  /** What relies on the focus, by distance in steps. */
  down: ReadonlyMap<string, number>;
}

function walk(
  focus: string,
  depth: Depth,
  next: (id: string, visit: (n: string) => void) => void,
): Map<string, number> {
  const limit = depth === "all" ? Number.POSITIVE_INFINITY : depth;
  const seen = new Map<string, number>();
  let frontier = [focus];
  for (let step = 1; step <= limit && frontier.length > 0; step += 1) {
    const reached: string[] = [];
    for (const id of frontier) {
      next(id, (n) => {
        if (n === focus || seen.has(n)) return;
        seen.set(n, step);
        reached.push(n);
      });
    }
    frontier = reached;
  }
  return seen;
}

/** The focus's chain, lit to `depth`. A node on a cycle may sit both up and down. */
export function walkChain(
  graph: HyllaGraph,
  focus: string,
  depth: Depth,
): Chain {
  if (!graph.hasNode(focus)) return { focus, up: new Map(), down: new Map() };
  return {
    focus,
    up: walk(focus, depth, (id, visit) => graph.forEachOutNeighbor(id, visit)),
    down: walk(focus, depth, (id, visit) => graph.forEachInNeighbor(id, visit)),
  };
}

/** Every node the chain lights, the focus included. */
export function chainMembers(chain: Chain): Set<string> {
  return new Set([chain.focus, ...chain.up.keys(), ...chain.down.keys()]);
}

/**
 * Dependency level: 0 relies on nothing; otherwise one more than the highest
 * level it relies on. A cycle shares one level, so the walk always ends.
 */
export function dependencyLevels(graph: HyllaGraph): Map<string, number> {
  const ids = graph.nodes();
  const at = new Map<string, number>();
  for (let i = 0; i < ids.length; i += 1) at.set(ids[i], i);
  const out: number[][] = ids.map((id) => {
    const seen = new Set<number>();
    graph.forEachOutNeighbor(id, (n) => {
      const j = at.get(n);
      if (j !== undefined) seen.add(j);
    });
    return [...seen];
  });

  // Tarjan, iterative: a component is closed only after everything it can reach,
  // so components come out foundations first.
  const n = ids.length;
  const index = new Int32Array(n).fill(-1);
  const low = new Int32Array(n);
  const onStack = new Uint8Array(n);
  const comp = new Int32Array(n).fill(-1);
  const stack: number[] = [];
  const order: number[][] = [];
  let counter = 0;
  for (let root = 0; root < n; root += 1) {
    if (index[root] !== -1) continue;
    const work: [number, number][] = [[root, 0]];
    index[root] = low[root] = counter++;
    stack.push(root);
    onStack[root] = 1;
    while (work.length > 0) {
      const top = work[work.length - 1];
      const [v, i] = top;
      if (i < out[v].length) {
        top[1] += 1;
        const w = out[v][i];
        if (index[w] === -1) {
          index[w] = low[w] = counter++;
          stack.push(w);
          onStack[w] = 1;
          work.push([w, 0]);
        } else if (onStack[w]) {
          low[v] = Math.min(low[v], index[w]);
        }
        continue;
      }
      work.pop();
      if (work.length > 0) {
        const parent = work[work.length - 1][0];
        low[parent] = Math.min(low[parent], low[v]);
      }
      if (low[v] === index[v]) {
        const members: number[] = [];
        let w: number;
        do {
          w = stack.pop() as number;
          onStack[w] = 0;
          comp[w] = order.length;
          members.push(w);
        } while (w !== v);
        order.push(members);
      }
    }
  }

  const levelOf = new Int32Array(order.length);
  for (let c = 0; c < order.length; c += 1) {
    let level = 0;
    for (const v of order[c]) {
      for (const w of out[v]) {
        if (comp[w] !== c) level = Math.max(level, levelOf[comp[w]] + 1);
      }
    }
    levelOf[c] = level;
  }
  const levels = new Map<string, number>();
  for (let i = 0; i < ids.length; i += 1) levels.set(ids[i], levelOf[comp[i]]);
  return levels;
}

export type Role = "focus" | "up" | "down";

/**
 * A line is lit when it lies on the chain: both ends lit, running the chain's
 * way. Up runs from the focus (or an up node) into what it relies on; down runs
 * from what relies on the focus back into it. A line between the two sides, or
 * back into the focus from above, is not the chain and stays dark.
 */
export function edgeLit(
  from: string,
  to: string,
  members: ReadonlyMap<string, Role>,
): boolean {
  const a = members.get(from);
  const b = members.get(to);
  if (a === undefined || b === undefined) return false;
  return (
    ((a === "focus" || a === "up") && b === "up") ||
    (a === "down" && (b === "focus" || b === "down"))
  );
}

/** Counts a chain shows: how many up and down, at the lit depth. */
export function chainCounts(chain: Chain | null): { up: number; down: number } {
  return chain === null
    ? { up: 0, down: 0 }
    : { up: chain.up.size, down: chain.down.size };
}
