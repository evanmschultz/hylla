/**
 * The FLOW layout (DL-468 item 2), along the view's longer side (DL-470): in
 * landscape the root sits at the far left and each level is one column to the
 * right; in portrait the root sits at the top and each level is one row down.
 * Either way the start of the flow is "up". Below, "column" means one level
 * and "height" the room an item takes across the flow, in both directions.
 *
 * The usual layered-graph method (Sugiyama et al.), without a layout library:
 * 1. Column = the longest path from a node with nothing above it, so every
 *    edge points rightwards. Only `contains` and `shapes` count; a blocked-by
 *    wait never sets a column (DL-469 item 2).
 * 2. An edge that spans several columns gets a thin waypoint in each column it
 *    crosses. A waypoint takes a slot of its own, so the edge runs through a
 *    gap between boxes instead of across them.
 * 3. Order inside a column = barycentre sweeps, which cut crossings. Sections
 *    keep the file's order unless reordering them cuts crossings.
 * 4. Height inside a column = as close as possible to the mean of each item's
 *    neighbours, never overlapping (isotonic regression, pool adjacent
 *    violators), so edges run as straight as the order allows.
 */

import type { PlanIndex } from "./chain";

export const COL_W = 300;
/** In portrait, one level's row: a box's height plus room for the edges to bend. */
export const ROW_H = 110;
export const NODE_W = 236;
export const NODE_H = 36;
const NODE_GAP = 14;

/** "lr": the flow runs left to right (landscape); "tb": top to bottom (portrait). */
export type FlowDir = "lr" | "tb";
/** A waypoint's slot: the edge runs through its middle, this far from any box. */
const WAY_H = 2;
const WAY_GAP = 8;
const SWEEPS = 12;
const STRAIGHTEN_PASSES = 10;

export type Point = { readonly x: number; readonly y: number };

export interface FlowLayout {
  /** Top-left corner of each node box, in layout pixels. */
  readonly pos: ReadonlyMap<string, Point>;
  /** Real nodes per column, in drawing order. */
  readonly columns: readonly (readonly string[])[];
  /**
   * The waypoints of each edge, keyed `from>to`: the centre line of every
   * column the edge passes through, as [entry, exit] pairs. Empty for an edge
   * between neighbouring columns.
   */
  readonly routes: ReadonlyMap<string, readonly (readonly [Point, Point])[]>;
  readonly width: number;
  readonly height: number;
  readonly dir: FlowDir;
  readonly crossings: number;
  /** Crossings had the sections been left to the sweeps alone. */
  readonly crossingsFree: number;
  /** Crossings with the sections held in file order. */
  readonly crossingsKept: number;
  /** True when the sections are drawn in the file's order. */
  readonly sectionsInFileOrder: boolean;
  readonly waypoints: number;
}

export class FlowCycleError extends Error {}

interface Item {
  readonly id: string;
  readonly layer: number;
  readonly dummy: boolean;
  /** File order of the node, or of the edge's source for a waypoint. */
  readonly order: number;
}

export function edgeKey(from: string, to: string): string {
  return `${from}>${to}`;
}

/**
 * `groupRank`, when given ("group by section"), gives each node its section's
 * file order (null = in no section): each column is then sorted by section
 * first, so a section's decisions sit together, at the cost of crossings.
 */
export function flowLayout(
  index: PlanIndex,
  visible: ReadonlySet<string>,
  isSection: (id: string) => boolean = () => false,
  groupRank: ((id: string) => number | null) | null = null,
  dir: FlowDir = "lr",
): FlowLayout {
  // Across the flow a box takes its height (landscape) or its width (portrait).
  const boxAcross = dir === "lr" ? NODE_H : NODE_W;
  const step = dir === "lr" ? COL_W : ROW_H;
  const ids = [...visible].sort(
    (a, b) => (index.order.get(a) ?? 0) - (index.order.get(b) ?? 0),
  );
  const ups = (id: string) => (index.up.get(id) ?? []).filter((n) => visible.has(n));
  const downs = (id: string) =>
    (index.down.get(id) ?? []).filter((n) => visible.has(n));

  // Kahn: a cycle leaves nodes unplaced, and that is refused, never guessed.
  const indegree = new Map(ids.map((id) => [id, ups(id).length]));
  const queue = ids.filter((id) => indegree.get(id) === 0);
  const layer = new Map<string, number>();
  for (const id of queue) layer.set(id, 0);
  const topo: string[] = [];
  while (queue.length > 0) {
    const id = queue.shift() as string;
    topo.push(id);
    for (const d of downs(id)) {
      layer.set(d, Math.max(layer.get(d) ?? 0, (layer.get(id) ?? 0) + 1));
      const left = (indegree.get(d) ?? 0) - 1;
      indegree.set(d, left);
      if (left === 0) queue.push(d);
    }
  }
  if (topo.length !== ids.length) {
    const stuck = ids.filter((id) => !topo.includes(id));
    throw new FlowCycleError(
      `The Shapes and contains edges form a cycle through: ${stuck.join(", ")}`,
    );
  }

  // Items: real nodes plus one waypoint per column a long edge crosses.
  const items = new Map<string, Item>();
  const next = new Map<string, string[]>();
  const prev = new Map<string, string[]>();
  const link = (a: string, b: string) => {
    (next.get(a) ?? next.set(a, []).get(a) ?? []).push(b);
    (prev.get(b) ?? prev.set(b, []).get(b) ?? []).push(a);
  };
  for (const id of ids) {
    items.set(id, { id, layer: layer.get(id) ?? 0, dummy: false, order: index.order.get(id) ?? 0 });
  }
  // Long edges from one source share their waypoints: one trunk runs right
  // and each edge leaves it at its target's column (edge concentration), so
  // a section holding ten deep decisions draws one line, not ten.
  const chains = new Map<string, string[]>();
  const linked = new Set<string>();
  const linkOnce = (a: string, b: string) => {
    const k = `${a}\u0000${b}`;
    if (linked.has(k)) return;
    linked.add(k);
    link(a, b);
  };
  for (const from of ids) {
    for (const to of downs(from)) {
      const lf = layer.get(from) ?? 0;
      const lt = layer.get(to) ?? 0;
      const way: string[] = [];
      let last = from;
      for (let l = lf + 1; l < lt; l += 1) {
        const wid = `~${from}@${l}`;
        if (!items.has(wid)) {
          items.set(wid, {
            id: wid,
            layer: l,
            dummy: true,
            // Just after its source in file order, so a trunk starts beside it.
            order: (index.order.get(from) ?? 0) + 0.5,
          });
        }
        linkOnce(last, wid);
        way.push(wid);
        last = wid;
      }
      linkOnce(last, to);
      chains.set(edgeKey(from, to), way);
    }
  }

  const depth = Math.max(0, ...layer.values());
  const columns: string[][] = Array.from({ length: depth + 1 }, () => []);
  for (const it of [...items.values()].sort((a, b) => a.order - b.order)) {
    columns[it.layer].push(it.id);
  }
  const ofPrev = (id: string) => prev.get(id) ?? [];
  const ofNext = (id: string) => next.get(id) ?? [];
  const sectionOrder = (id: string) => (items.get(id) as Item).order;

  /** Puts the sections of each column back in file order, in the slots they hold. */
  const keepSections = (col: string[]) => {
    const slots: number[] = [];
    col.forEach((id, i) => {
      if (isSection(id)) slots.push(i);
    });
    if (slots.length < 2) return;
    const sorted = slots.map((i) => col[i]).sort((a, b) => sectionOrder(a) - sectionOrder(b));
    slots.forEach((slot, k) => {
      col[slot] = sorted[k];
    });
  };

  const order = (constrained: boolean) => {
    const cols = columns.map((c) => [...c]);
    if (constrained) cols.forEach(keepSections);
    const rank = new Map<string, number>();
    const rerank = () => {
      for (const col of cols) col.forEach((id, i) => rank.set(id, i));
    };
    rerank();
    const sweep = (col: string[], neighboursOf: (id: string) => string[]) => {
      const bary = new Map<string, number>();
      for (const id of col) {
        const ns = neighboursOf(id);
        bary.set(
          id,
          ns.length === 0
            ? (rank.get(id) ?? 0)
            : ns.reduce((s, n) => s + (rank.get(n) ?? 0), 0) / ns.length,
        );
      }
      // Stable: ties keep their current order, which starts as file order.
      col.sort((a, b) => (bary.get(a) ?? 0) - (bary.get(b) ?? 0));
      if (constrained) keepSections(col);
    };
    let best = cols.map((c) => [...c]);
    let bestCrossings = countCrossings(cols, ofNext);
    for (let s = 0; s < SWEEPS; s += 1) {
      for (let l = 1; l < cols.length; l += 1) {
        sweep(cols[l], ofPrev);
        rerank();
      }
      for (let l = cols.length - 2; l >= 0; l -= 1) {
        sweep(cols[l], ofNext);
        rerank();
      }
      const c = countCrossings(cols, ofNext);
      if (c < bestCrossings) {
        bestCrossings = c;
        best = cols.map((col) => [...col]);
      }
    }
    return { best, crossings: bestCrossings };
  };

  const free = order(false);
  const kept = order(true);
  // File order wins outright when it crosses no more. Otherwise start from
  // the sweeps' order and move sections back towards file order one swap at
  // a time, keeping each swap that adds no crossing: as near file order as
  // the crossing count allows.
  const useKept = kept.crossings <= free.crossings;
  const chosen = useKept ? kept : { best: free.best.map((c) => [...c]), crossings: free.crossings };
  if (!useKept) {
    for (const col of chosen.best) {
      const slots: number[] = [];
      col.forEach((id, i) => {
        if (isSection(id)) slots.push(i);
      });
      let swapped = true;
      while (swapped) {
        swapped = false;
        for (let k = 0; k + 1 < slots.length; k += 1) {
          const a = slots[k];
          const b = slots[k + 1];
          if (sectionOrder(col[a]) <= sectionOrder(col[b])) continue;
          [col[a], col[b]] = [col[b], col[a]];
          const c = countCrossings(chosen.best, ofNext);
          if (c <= chosen.crossings) {
            chosen.crossings = c;
            swapped = true;
          } else {
            [col[a], col[b]] = [col[b], col[a]];
          }
        }
      }
    }
  }

  if (groupRank !== null) {
    // A waypoint goes with its edge's source; the sort is stable, so the
    // sweeps' order holds inside each section.
    const rankOf = (id: string): number => {
      const it = items.get(id) as Item;
      const real = it.dummy ? id.slice(1, id.lastIndexOf("@")) : id;
      return groupRank(real) ?? -1;
    };
    for (const col of chosen.best) col.sort((a, b) => rankOf(a) - rankOf(b));
    chosen.crossings = countCrossings(chosen.best, ofNext);
  }

  // Heights: stack each column, then pull every item towards its neighbours.
  const height = (id: string) => ((items.get(id) as Item).dummy ? WAY_H : boxAcross);
  const gapAfter = (a: string, b: string) =>
    (items.get(a) as Item).dummy && (items.get(b) as Item).dummy ? WAY_GAP : Math.max(
      (items.get(a) as Item).dummy ? WAY_GAP : NODE_GAP,
      (items.get(b) as Item).dummy ? WAY_GAP : NODE_GAP,
    );
  const top = new Map<string, number>();
  for (const col of chosen.best) {
    let y = 0;
    col.forEach((id, i) => {
      if (i > 0) y += gapAfter(col[i - 1], id);
      top.set(id, y);
      y += height(id);
    });
  }
  const centre = (id: string) => (top.get(id) ?? 0) + height(id) / 2;
  const place = (col: string[], neighboursOf: (id: string) => string[]) => {
    if (col.length === 0) return;
    const want = col.map((id) => {
      const ns = neighboursOf(id);
      return ns.length === 0
        ? centre(id)
        : ns.reduce((s, n) => s + centre(n), 0) / ns.length;
    });
    const offset: number[] = [];
    let acc = 0;
    col.forEach((id, i) => {
      if (i > 0) acc += height(col[i - 1]) / 2 + gapAfter(col[i - 1], id) + height(id) / 2;
      offset.push(acc);
    });
    const fitted = isotonic(want.map((w, i) => w - offset[i]));
    col.forEach((id, i) => top.set(id, fitted[i] + offset[i] - height(id) / 2));
  };
  for (let p = 0; p < STRAIGHTEN_PASSES; p += 1) {
    for (let l = 1; l < chosen.best.length; l += 1) place(chosen.best[l], ofPrev);
    for (let l = chosen.best.length - 2; l >= 0; l -= 1) place(chosen.best[l], ofNext);
  }

  const minTop = Math.min(0, ...top.values());
  const pos = new Map<string, Point>();
  let maxBottom = 0;
  // `along` is the level's place on the flow; `across` the place inside it.
  const at = (along: number, across: number): Point =>
    dir === "lr" ? { x: along, y: across } : { x: across, y: along };
  for (const [id, it] of items) {
    const y = (top.get(id) ?? 0) - minTop;
    maxBottom = Math.max(maxBottom, y + height(id));
    if (!it.dummy) pos.set(id, at(it.layer * step, y));
  }
  // A box's length along the flow: its width in landscape, its height in portrait.
  const boxAlong = dir === "lr" ? NODE_W : NODE_H;
  const routes = new Map<string, (readonly [Point, Point])[]>();
  for (const [key, way] of chains) {
    routes.set(
      key,
      way.map((wid) => {
        const it = items.get(wid) as Item;
        const y = (top.get(wid) ?? 0) - minTop + WAY_H / 2;
        return [at(it.layer * step, y), at(it.layer * step + boxAlong, y)] as const;
      }),
    );
  }
  const alongSpan = (chosen.best.length - 1) * step + boxAlong;

  return {
    pos,
    columns: chosen.best.map((col) => col.filter((id) => !(items.get(id) as Item).dummy)),
    routes,
    width: dir === "lr" ? alongSpan : maxBottom,
    height: dir === "lr" ? maxBottom : alongSpan,
    dir,
    crossings: chosen.crossings,
    crossingsFree: free.crossings,
    crossingsKept: kept.crossings,
    sectionsInFileOrder: chosen.best.every((col) => {
      const s = col.filter(isSection).map(sectionOrder);
      return s.every((v, i) => i === 0 || s[i - 1] <= v);
    }),
    waypoints: items.size - ids.length,
  };
}

/** Least-squares non-decreasing fit (pool adjacent violators). */
function isotonic(values: readonly number[]): number[] {
  const blocks: { sum: number; n: number }[] = [];
  for (const v of values) {
    blocks.push({ sum: v, n: 1 });
    while (
      blocks.length > 1 &&
      blocks[blocks.length - 2].sum / blocks[blocks.length - 2].n >
        blocks[blocks.length - 1].sum / blocks[blocks.length - 1].n
    ) {
      const b = blocks.pop() as { sum: number; n: number };
      const a = blocks[blocks.length - 1];
      a.sum += b.sum;
      a.n += b.n;
    }
  }
  const out: number[] = [];
  for (const b of blocks) for (let i = 0; i < b.n; i += 1) out.push(b.sum / b.n);
  return out;
}

/** Crossings between segments that join neighbouring columns (every edge, after waypoints). */
function countCrossings(
  columns: readonly string[][],
  ofNext: (id: string) => string[],
): number {
  let total = 0;
  for (let l = 0; l + 1 < columns.length; l += 1) {
    const at = new Map(columns[l + 1].map((id, i) => [id, i]));
    const pairs: [number, number][] = [];
    columns[l].forEach((id, i) => {
      for (const d of ofNext(id)) {
        const j = at.get(d);
        if (j !== undefined) pairs.push([i, j]);
      }
    });
    for (let a = 0; a < pairs.length; a += 1) {
      for (let b = a + 1; b < pairs.length; b += 1) {
        const [a1, a2] = pairs[a];
        const [b1, b2] = pairs[b];
        if ((a1 - b1) * (a2 - b2) < 0) total += 1;
      }
    }
  }
  return total;
}
