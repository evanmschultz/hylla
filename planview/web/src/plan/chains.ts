/**
 * The plan's separate chains: decisions joined by Shapes, each group apart
 * from every other. Read-first pages and sections are hubs, not chain
 * members: every decision hangs off one, so counting them would make each md
 * one chain. A `touches` link joins two files, never two chains.
 *
 * A chain's heads are its members nothing in the chain shapes: answering a
 * head is where the chain starts, so its header names them and what each
 * unblocks.
 */

import type { PlanData } from "./api";

export interface PlanChain {
  /** Stable while the members stay the same: the first member's id. */
  readonly key: string;
  /** The md it lives in. */
  readonly src: string;
  /** In file order. */
  readonly members: readonly string[];
  /** Members with nothing above them in the chain, in file order. */
  readonly heads: readonly string[];
}

export interface PlanChains {
  /** Chains of two or more first, in file order, then the lone decisions, in file order. */
  readonly chains: readonly PlanChain[];
  /** Each member's chain, as an index into `chains`. */
  readonly of: ReadonlyMap<string, number>;
  /** Read-first pages, and sections that hold the structure rather than a choice. */
  readonly hub: ReadonlySet<string>;
}

/**
 * A collapsed section stands for its decisions and carries their Shapes, so
 * it is a member like they are; a section with no Shapes edge stays a hub.
 */
export function planChains(data: PlanData): PlanChains {
  const order = new Map(data.nodes.map((n, i) => [n.id, i]));
  const shapes = data.edges.filter((e) => e.kind === "shapes" && e.from !== e.to && order.has(e.from) && order.has(e.to));
  const inShapes = new Set(shapes.flatMap((e) => [e.from, e.to]));
  const hub = new Set(
    data.nodes
      .filter((n) => n.kind === "context" || (n.kind === "group" && !inShapes.has(n.id)))
      .map((n) => n.id),
  );
  const parent = new Map<string, string>();
  const find = (id: string): string => {
    let r = id;
    while (parent.get(r) !== r) r = parent.get(r) as string;
    let c = id;
    while (c !== r) {
      const next = parent.get(c) as string;
      parent.set(c, r);
      c = next;
    }
    return r;
  };
  for (const n of data.nodes) if (!hub.has(n.id)) parent.set(n.id, n.id);
  const shapedFrom = new Map<string, string[]>();
  for (const e of shapes) {
    if (hub.has(e.from) || hub.has(e.to)) continue;
    const a = find(e.from);
    const b = find(e.to);
    if (a !== b) {
      // The earlier node in the file is the root, so a chain's key is its first member.
      if ((order.get(a) ?? 0) < (order.get(b) ?? 0)) parent.set(b, a);
      else parent.set(a, b);
    }
    const ups = shapedFrom.get(e.to) ?? [];
    ups.push(e.from);
    shapedFrom.set(e.to, ups);
  }
  const groups = new Map<string, string[]>();
  for (const n of data.nodes) {
    if (hub.has(n.id)) continue;
    const r = find(n.id);
    const g = groups.get(r) ?? [];
    g.push(n.id);
    groups.set(r, g);
  }
  const srcOf = new Map(data.nodes.map((n) => [n.id, n.src]));
  const built = [...groups.values()].map((members) => {
    const inChain = new Set(members);
    return {
      key: members[0],
      src: srcOf.get(members[0]) ?? "",
      members,
      heads: members.filter((m) => !(shapedFrom.get(m) ?? []).some((u) => inChain.has(u))),
    };
  });
  const first = (c: PlanChain) => order.get(c.members[0]) ?? 0;
  const chains = [
    ...built.filter((c) => c.members.length > 1).sort((a, b) => first(a) - first(b)),
    ...built.filter((c) => c.members.length === 1).sort((a, b) => first(a) - first(b)),
  ];
  const of = new Map<string, number>();
  chains.forEach((c, i) => {
    for (const m of c.members) of.set(m, i);
  });
  return { chains, of, hub };
}
