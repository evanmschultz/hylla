/**
 * Up and down over the plan. `contains` and `shapes` both point DOWN: the idea
 * is up, its execution is down (DL-468 item 4). The layout always uses those
 * two; the chain uses the kinds the options panel counts, each in its stored
 * direction (from = up). `mentions` never counts.
 *
 * A chain is what really depends on a decision, so by default it stays among
 * decisions. Sections and context items (the whole picture, the 4/4) are hubs:
 * every decision hangs off them, so one walk through a hub lights most of the
 * plan. Counting `contains` is the switch that walks through them, because
 * `contains` is the kind that ties them to the plan.
 */

import type { EdgeKind, PlanData } from "./api";

/** The kinds that set columns: a wait or an option's effect never does (DL-469 item 2). */
export const LAYOUT_KINDS: ReadonlySet<EdgeKind> = new Set<EdgeKind>(["contains", "shapes"]);

/** True when the chain may pass through sections and context items. */
export function throughHubs(kinds: ReadonlySet<EdgeKind>): boolean {
  return kinds.has("contains");
}

export interface PlanIndex {
  /** Immediate up neighbours of a node, in file order. */
  readonly up: ReadonlyMap<string, readonly string[]>;
  /** Immediate down neighbours of a node, in file order. */
  readonly down: ReadonlyMap<string, readonly string[]>;
  /** File order of every node. */
  readonly order: ReadonlyMap<string, number>;
  readonly root: string | null;
}

/**
 * `decisionsOnly` drops every edge with a section or context item at either
 * end: the chain's index, unless the options count `contains`. The layout's
 * index keeps them, since they set the columns.
 */
export function buildIndex(
  data: PlanData,
  kinds: ReadonlySet<EdgeKind> = LAYOUT_KINDS,
  decisionsOnly = false,
): PlanIndex {
  const order = new Map<string, number>();
  data.nodes.forEach((n, i) => order.set(n.id, i));
  const decision = new Set(data.nodes.filter((n) => n.kind === "decision").map((n) => n.id));
  const up = new Map<string, string[]>();
  const down = new Map<string, string[]>();
  for (const n of data.nodes) {
    up.set(n.id, []);
    down.set(n.id, []);
  }
  for (const e of data.edges) {
    if (!kinds.has(e.kind) || e.from === e.to) continue;
    if (!order.has(e.from) || !order.has(e.to)) continue;
    if (decisionsOnly && !(decision.has(e.from) && decision.has(e.to))) continue;
    const u = up.get(e.to);
    const d = down.get(e.from);
    if (u && !u.includes(e.from)) u.push(e.from);
    if (d && !d.includes(e.to)) d.push(e.to);
  }
  const byOrder = (a: string, b: string) =>
    (order.get(a) ?? 0) - (order.get(b) ?? 0);
  for (const list of up.values()) list.sort(byOrder);
  for (const list of down.values()) list.sort(byOrder);
  const root = data.nodes.find((n) => (up.get(n.id) ?? []).length === 0)?.id ?? null;
  return { up, down, order, root };
}

export interface Chain {
  readonly focus: string;
  /** Every node above the focus, with its distance in steps. */
  readonly up: ReadonlyMap<string, number>;
  /** Every node below the focus, with its distance in steps. */
  readonly down: ReadonlyMap<string, number>;
  /** focus + up + down. */
  readonly all: ReadonlySet<string>;
}

function walk(
  start: string,
  next: ReadonlyMap<string, readonly string[]>,
  limit: number,
): Map<string, number> {
  const seen = new Map<string, number>();
  let frontier = [start];
  let depth = 0;
  while (frontier.length > 0 && depth < limit) {
    depth += 1;
    const following: string[] = [];
    for (const id of frontier) {
      for (const n of next.get(id) ?? []) {
        if (n === start || seen.has(n)) continue;
        seen.set(n, depth);
        following.push(n);
      }
    }
    frontier = following;
  }
  return seen;
}

/** The focus's chain, up and down, to `limit` steps each way (the options panel's highlight depth). */
export function chainOf(index: PlanIndex, focus: string, limit = Number.POSITIVE_INFINITY): Chain {
  const up = walk(focus, index.up, limit);
  const down = walk(focus, index.down, limit);
  return { focus, up, down, all: new Set([focus, ...up.keys(), ...down.keys()]) };
}

/**
 * True when the edge lies on a path through the focus: it leads INTO the focus
 * from above, or OUT of it downwards, with both ends in the chain. An edge from
 * an ancestor straight to a descendant bypasses the focus, so it is not lit.
 */
export function onChainPath(chain: Chain, from: string, to: string): boolean {
  if (!chain.all.has(from) || !chain.all.has(to)) return false;
  return (
    to === chain.focus ||
    chain.up.has(to) ||
    from === chain.focus ||
    chain.down.has(from)
  );
}

/** What a node waits on (its blocked-by targets) and what waits on it, in file order. */
export function waitsOf(
  data: PlanData,
  order: ReadonlyMap<string, number>,
  id: string,
): { on: string[]; by: string[] } {
  const on: string[] = [];
  const by: string[] = [];
  for (const e of data.edges) {
    if (e.kind !== "blocked_by") continue;
    if (e.from === id && !on.includes(e.to)) on.push(e.to);
    if (e.to === id && !by.includes(e.from)) by.push(e.from);
  }
  const byOrder = (a: string, b: string) => (order.get(a) ?? 0) - (order.get(b) ?? 0);
  return { on: on.sort(byOrder), by: by.sort(byOrder) };
}

/** Immediate neighbours one way, limited to what is on screen. */
export function neighbours(
  index: PlanIndex,
  id: string,
  dir: "up" | "down",
  visible: ReadonlySet<string>,
): string[] {
  const list = (dir === "up" ? index.up : index.down).get(id) ?? [];
  return list.filter((n) => visible.has(n));
}

/** Ids sorted by distance, then by file order. */
export function byDistance(
  index: PlanIndex,
  distances: ReadonlyMap<string, number>,
): string[] {
  return [...distances.keys()].sort(
    (a, b) =>
      (distances.get(a) ?? 0) - (distances.get(b) ?? 0) ||
      (index.order.get(a) ?? 0) - (index.order.get(b) ?? 0),
  );
}
