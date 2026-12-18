/**
 * A node's chain: everything above it and everything below it, over every
 * edge family. "Up" is left on screen and "down" is right.
 *
 * Every edge has an upper end and a lower end:
 * - `contains`: the container is up, the contained down.
 * - `depends_on`: the dependent (the one that uses) is up, the dependency down.
 * - `defines_value_of`: `a defines_value_of b` means `a` defines the value of
 *   `b`, so `b` needs `a`: the target is up, the source down.
 *
 * The chain is what is reachable going only up, plus what is reachable going
 * only down; never up and then down, which would reach siblings and light most
 * of the graph.
 *
 * The walk runs on a click over graphs of about 49,000 nodes, so the adjacency
 * is built once per graph into flat arrays and every walk is linear in what it
 * reaches.
 */

import type { EdgeFamily } from "@/lib/hylla";
import type { HyllaGraph } from "./toGraphology";

/** Whether an edge's source is its upper end. */
export function upperIsSource(family: EdgeFamily): boolean {
  return family !== "defines_value_of";
}

/**
 * A graph's adjacency by direction, built once. Point index is graphology's
 * node order and edge index its edge order, the same orders `toCosmos` uses.
 */
export interface ChainIndex {
  /** Point index → id. */
  readonly ids: readonly string[];
  /** Id → point index. */
  readonly at: Pick<ReadonlyMap<string, number>, "get">;
  /** Per edge, the point index of its upper end. */
  readonly edgeUpper: Int32Array;
  /** Per edge, the point index of its lower end. */
  readonly edgeLower: Int32Array;
  /**
   * Node `i`'s containers by `contains` are
   * `containerTo[containerStart[i] .. containerStart[i + 1]]`. A `contains`
   * edge is a plain row of the one edge table, and nothing in the data model
   * holds a node to one container, so every container is kept.
   */
  readonly containerStart: Int32Array;
  readonly containerTo: Int32Array;
  /** Node `i`'s upper neighbours are `upTo[upStart[i] .. upStart[i + 1]]`. */
  readonly upStart: Int32Array;
  readonly upTo: Int32Array;
  /** Node `i`'s lower neighbours are `downTo[downStart[i] .. downStart[i + 1]]`. */
  readonly downStart: Int32Array;
  readonly downTo: Int32Array;
}

/** Packs one direction of the edges into offsets and targets. */
function packed(
  n: number,
  from: Int32Array,
  to: Int32Array,
): { start: Int32Array; to: Int32Array } {
  const start = new Int32Array(n + 1);
  for (let e = 0; e < from.length; e += 1) start[from[e] + 1] += 1;
  for (let i = 0; i < n; i += 1) start[i + 1] += start[i];
  const fill = start.slice(0, n);
  const out = new Int32Array(from.length);
  for (let e = 0; e < from.length; e += 1) out[fill[from[e]]++] = to[e];
  return { start, to: out };
}

/** Builds the adjacency of `graph` by direction. */
export function buildChainIndex(graph: HyllaGraph): ChainIndex {
  const n = graph.order;
  const edgeUpper = new Int32Array(graph.size);
  const edgeLower = new Int32Array(graph.size);
  const held = new Int32Array(graph.size);
  const holder = new Int32Array(graph.size);
  let count = 0;
  let e = 0;
  function record(s: number, t: number, family: EdgeFamily): void {
    const sourceUp = upperIsSource(family);
    edgeUpper[e] = sourceUp ? s : t;
    edgeLower[e] = sourceUp ? t : s;
    if (family === "contains") {
      held[count] = t;
      holder[count] = s;
      count += 1;
    }
    e += 1;
  }
  let ids: string[] | undefined;
  let at: ChainIndex["at"];
  if ("columns" in graph) {
    const c = graph.columns;
    at = { get: (id) => c.indexOf(id) };
    for (let i = 0; i < graph.size; i += 1) {
      record(
        c.links[i * 2],
        c.links[i * 2 + 1],
        c.edgeTypes[c.edgeKinds[i]].edgeFamily,
      );
    }
  } else {
    const positions = new Map<string, number>();
    ids = graph.nodes();
    ids.forEach((id, i) => {
      positions.set(id, i);
    });
    at = positions;
    graph.forEachEdge((_edge, attrs, source, target) => {
      record(
        positions.get(source) ?? -1,
        positions.get(target) ?? -1,
        attrs.edgeFamily,
      );
    });
  }
  const up = packed(n, edgeLower, edgeUpper);
  const down = packed(n, edgeUpper, edgeLower);
  const containers = packed(
    n,
    held.subarray(0, count),
    holder.subarray(0, count),
  );
  return {
    get ids() {
      if (ids === undefined && "columns" in graph) {
        ids = Array.from({ length: n }, (_, i) => graph.columns.idAt(i));
      }
      return ids ?? [];
    },
    at,
    edgeUpper,
    edgeLower,
    containerStart: containers.start,
    containerTo: containers.to,
    upStart: up.start,
    upTo: up.to,
    downStart: down.start,
    downTo: down.to,
  };
}

const built = new WeakMap<
  HyllaGraph,
  { order: number; size: number; index: ChainIndex }
>();

/**
 * The chain index of `graph`, built on first use and kept while the graph
 * lives. A graph whose node or edge count changed since is indexed again.
 */
export function chainIndexOf(graph: HyllaGraph): ChainIndex {
  const kept = built.get(graph);
  if (
    kept !== undefined &&
    kept.order === graph.order &&
    kept.size === graph.size
  )
    return kept.index;
  const index = buildChainIndex(graph);
  built.set(graph, { order: graph.order, size: graph.size, index });
  return index;
}

/** A node one edge from another, with every edge family that joins them. */
export interface EdgeStep {
  readonly id: string;
  readonly families: readonly EdgeFamily[];
}

/**
 * The nodes one edge from `id`: going up, the upper ends of its edges where it
 * is the lower end; going down, the other way. A node joined by several edges
 * is listed once, with each family that joins them. Linear in `id`'s degree.
 */
export function oneEdgeAway(
  graph: HyllaGraph,
  id: string,
  dir: "up" | "down",
): EdgeStep[] {
  const found = new Map<string, EdgeFamily[]>();
  if (!graph.hasNode(id)) return [];
  const addStep = (
    _edge: string,
    attrs: { edgeFamily: EdgeFamily },
    source: string,
    target: string,
  ) => {
    const sourceUp = upperIsSource(attrs.edgeFamily);
    const upper = sourceUp ? source : target;
    const lower = sourceUp ? target : source;
    const other = dir === "up" ? upper : lower;
    if ((dir === "up" ? lower : upper) !== id || other === id) return;
    const families = found.get(other);
    if (families === undefined) found.set(other, [attrs.edgeFamily]);
    else if (!families.includes(attrs.edgeFamily))
      families.push(attrs.edgeFamily);
  };
  graph.forEachEdge(id, addStep);
  return [...found].map(([other, families]) => ({ id: other, families }));
}

/**
 * When a drawn map builds its chain index: `"idle"` in an idle callback,
 * `"now"` in a task of its own, `"after-settle"` once the layout settles.
 * Without `requestIdleCallback` (Safari's engine, so the Mac app) a task of
 * its own would land on the layout's first frames, so the build waits for the
 * layout to rest unless it already does.
 */
export type ChainBuildTime = "idle" | "now" | "after-settle";

export function chainBuildTime(
  idleCallback: boolean,
  settled: boolean,
): ChainBuildTime {
  if (idleCallback) return "idle";
  return settled ? "now" : "after-settle";
}

/** A lit chain: 1 marks a node reached going up, or going down. */
export interface Chain {
  readonly focus: number;
  readonly up: Uint8Array;
  readonly down: Uint8Array;
}

/**
 * Marks in `seen` each node reachable from `focus` over `start`/`to`. `seen`
 * and `queue` hold one slot per node. A `seen` handed in is cleared first, so
 * a caller may hand the same arrays to every walk; a fresh one starts at zero.
 */
function walk(
  focus: number,
  start: Int32Array,
  to: Int32Array,
  reused?: Uint8Array,
  queue: Int32Array = new Int32Array(start.length - 1),
): Uint8Array {
  const seen =
    reused === undefined ? new Uint8Array(start.length - 1) : reused.fill(0);
  let head = 0;
  let tail = 0;
  queue[tail++] = focus;
  while (head < tail) {
    const v = queue[head++];
    for (let k = start[v]; k < start[v + 1]; k += 1) {
      const w = to[k];
      if (w === focus || seen[w] === 1) continue;
      seen[w] = 1;
      queue[tail++] = w;
    }
  }
  return seen;
}

/**
 * The whole chain of `focus`, folded nodes included: a fold hides a subtree
 * from the canvas, never from the chain. A node on a cycle with the focus is
 * both up and down.
 */
export function walkChain(index: ChainIndex, focus: number): Chain {
  return {
    focus,
    up: walk(focus, index.upStart, index.upTo),
    down: walk(focus, index.downStart, index.downTo),
  };
}

/** The arrays {@link walkChainReused} writes over, one set per index. */
const scratch = new WeakMap<
  ChainIndex,
  { up: Uint8Array; down: Uint8Array; queue: Int32Array }
>();

/**
 * {@link walkChain} into arrays kept with `index` and written over by the next
 * call on the same index: read the chain before walking again, and never keep
 * it. A hover walks on every pointer rest, and fresh arrays per walk feed the
 * garbage collector the pauses a frame cannot hide. The walk calls nothing
 * outside this module, so no other walk starts while one runs.
 */
export function walkChainReused(index: ChainIndex, focus: number): Chain {
  const n = index.upStart.length - 1;
  let kept = scratch.get(index);
  if (kept === undefined) {
    kept = {
      up: new Uint8Array(n),
      down: new Uint8Array(n),
      queue: new Int32Array(n),
    };
    scratch.set(index, kept);
  }
  return {
    focus,
    up: walk(focus, index.upStart, index.upTo, kept.up, kept.queue),
    down: walk(focus, index.downStart, index.downTo, kept.down, kept.queue),
  };
}

/** Every point the chain lights, the focus included: 1 per lit point. */
export function chainMembers(chain: Chain): Uint8Array {
  const lit = new Uint8Array(chain.up.length);
  for (let i = 0; i < lit.length; i += 1) lit[i] = chain.up[i] | chain.down[i];
  lit[chain.focus] = 1;
  return lit;
}

/** Visited once per node a stand-in search expands; tests count with it. */
export type VisitCounter = (i: number) => void;

const NONE: readonly number[] = [];

/**
 * The drawn containers that stand for a node when `hidden` marks it folded
 * away: on each path up by `contains`, the nearest container not hidden. A
 * node with several containers has several stand-ins.
 *
 * Returns a finder for one walk. A hidden node's stand-ins are its containers'
 * stand-ins, a drawn container standing for itself, so each node's list is
 * found once and shared with every node below it; a node whose stand-ins come
 * from one container alone shares that container's list. A containment cycle
 * in bad data is one group: every node of a group of containers that reach
 * each other shares one list, kept only once the whole group is walked.
 */
export function standIns(
  index: ChainIndex,
  hidden: Uint8Array,
  visit?: VisitCounter,
): (i: number) => readonly number[] {
  const { containerStart, containerTo } = index;
  const n = containerStart.length - 1;
  const found: (readonly number[] | undefined)[] = new Array(n);
  /** Order in which the search opened each node; -1 before it is opened. */
  const order = new Int32Array(n).fill(-1);
  /** The lowest open order a node reaches through its containers. */
  const low = new Int32Array(n);
  /** 1 while a node is opened and its group not yet closed. */
  const onStack = new Uint8Array(n);
  const cursor = new Int32Array(n);
  const mark = new Int32Array(n);
  let stamp = 0;
  let opened = 0;
  const alone: (readonly number[] | undefined)[] = new Array(n);
  const self = (c: number): readonly number[] => {
    let list = alone[c];
    if (list === undefined) {
      list = [c];
      alone[c] = list;
    }
    return list;
  };
  /** The search path, innermost last. */
  const path: number[] = [];
  /** Opened nodes whose group is not closed, in opening order. */
  const stack: number[] = [];
  const one: number[] = [0];

  /**
   * A group's list from its members' containers outside the group, once each
   * of them is known. A container inside the group has no list yet and adds
   * nothing past what the group's other members add.
   */
  const merge = (group: readonly number[]): readonly number[] => {
    let only: readonly number[] | null = null;
    let many: number[] | null = null;
    stamp += 1;
    for (const v of group) {
      for (let k = containerStart[v]; k < containerStart[v + 1]; k += 1) {
        const c = containerTo[k];
        if (c === v) continue;
        const part = hidden[c] === 1 ? found[c] : self(c);
        if (part === undefined || part.length === 0) continue;
        if (only === null) {
          only = part;
          for (const s of part) mark[s] = stamp;
          continue;
        }
        if (part === only) continue;
        for (const s of part) {
          if (mark[s] === stamp) continue;
          mark[s] = stamp;
          if (many === null) many = [...only];
          many.push(s);
        }
      }
    }
    return many ?? only ?? NONE;
  };

  const open = (v: number): void => {
    order[v] = opened;
    low[v] = opened;
    opened += 1;
    cursor[v] = containerStart[v];
    onStack[v] = 1;
    path.push(v);
    stack.push(v);
    visit?.(v);
  };

  return (i: number): readonly number[] => {
    const known = found[i];
    if (known !== undefined) return known;
    open(i);
    while (path.length > 0) {
      const v = path[path.length - 1];
      if (cursor[v] < containerStart[v + 1]) {
        const c = containerTo[cursor[v]];
        cursor[v] += 1;
        if (hidden[c] !== 1 || found[c] !== undefined) continue;
        if (order[c] === -1) open(c);
        else if (onStack[c] === 1) low[v] = Math.min(low[v], order[c]);
        continue;
      }
      path.pop();
      if (path.length > 0) {
        const parent = path[path.length - 1];
        low[parent] = Math.min(low[parent], low[v]);
      }
      if (low[v] !== order[v]) continue;
      // v opened its group: every node above it on the stack belongs to it.
      const from = stack.lastIndexOf(v);
      one[0] = v;
      const group = from === stack.length - 1 ? one : stack.slice(from);
      const list = merge(group);
      for (const m of group) {
        found[m] = list;
        onStack[m] = 0;
      }
      stack.length = from;
    }
    return found[i] ?? NONE;
  };
}

/**
 * The points a chain lights on the canvas as drawn: 1 per lit point. A node
 * marked in `hidden` (folded away) is not drawn, so the drawn containers
 * that stand for it ({@link standIns}) are lit in its place; the chain
 * beyond it stays lit, so a fold never cuts a chain.
 */
export function drawnChainMembers(
  index: ChainIndex,
  chain: Chain,
  hidden: Uint8Array,
  visit?: VisitCounter,
): Uint8Array {
  const lit = chainMembers(chain);
  const n = lit.length;
  const find = standIns(index, hidden, visit);
  for (let i = 0; i < n; i += 1) {
    if (lit[i] !== 1 || hidden[i] !== 1) continue;
    lit[i] = 0;
    for (const c of find(i)) lit[c] = 1;
  }
  return lit;
}

/**
 * An edge is lit when it lies on the chain: on the way up, its lower end is the
 * focus or above it and its upper end above it; on the way down, its upper end
 * is the focus or below it and its lower end below it. An edge from the lower
 * side to the upper side is not the chain and stays dark.
 */
export function edgeLit(chain: Chain, upper: number, lower: number): boolean {
  const { focus, up, down } = chain;
  return (
    (up[upper] === 1 && (lower === focus || up[lower] === 1)) ||
    (down[lower] === 1 && (upper === focus || down[upper] === 1))
  );
}

/**
 * Each point's level: 0 has nothing below it; otherwise one more than the
 * highest level below it. A cycle shares one level, so the count always ends.
 * Index-aligned with `index.ids`.
 */
export function dependencyLevels(index: ChainIndex): Int32Array {
  const n = index.downStart.length - 1;
  const { downStart, downTo } = index;
  // Tarjan, iterative: a component closes only after everything below it, so
  // components come out lowest first.
  const order = new Int32Array(n).fill(-1);
  const low = new Int32Array(n);
  const onStack = new Uint8Array(n);
  const comp = new Int32Array(n).fill(-1);
  const stack: number[] = [];
  const members: number[][] = [];
  const work: number[] = [];
  const cursor = new Int32Array(n);
  let counter = 0;
  for (let root = 0; root < n; root += 1) {
    if (order[root] !== -1) continue;
    order[root] = low[root] = counter++;
    stack.push(root);
    onStack[root] = 1;
    cursor[root] = downStart[root];
    work.push(root);
    while (work.length > 0) {
      const v = work[work.length - 1];
      if (cursor[v] < downStart[v + 1]) {
        const w = downTo[cursor[v]];
        cursor[v] += 1;
        if (order[w] === -1) {
          order[w] = low[w] = counter++;
          stack.push(w);
          onStack[w] = 1;
          cursor[w] = downStart[w];
          work.push(w);
        } else if (onStack[w] === 1) {
          low[v] = Math.min(low[v], order[w]);
        }
        continue;
      }
      work.pop();
      if (work.length > 0) {
        const parent = work[work.length - 1];
        low[parent] = Math.min(low[parent], low[v]);
      }
      if (low[v] === order[v]) {
        const group: number[] = [];
        let w: number;
        do {
          w = stack.pop() as number;
          onStack[w] = 0;
          comp[w] = members.length;
          group.push(w);
        } while (w !== v);
        members.push(group);
      }
    }
  }

  const levelOf = new Int32Array(members.length);
  for (let c = 0; c < members.length; c += 1) {
    let level = 0;
    for (const v of members[c]) {
      for (let k = downStart[v]; k < downStart[v + 1]; k += 1) {
        const d = comp[downTo[k]];
        if (d !== c) level = Math.max(level, levelOf[d] + 1);
      }
    }
    levelOf[c] = level;
  }
  const levels = new Int32Array(n);
  for (let i = 0; i < n; i += 1) levels[i] = levelOf[comp[i]];
  return levels;
}
