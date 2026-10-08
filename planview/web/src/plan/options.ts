/**
 * The options panel's state, and the view of the plan it produces. Each option
 * is one thing Hylla's graph views may need; the use log in the md shows which
 * ones earn a place. The keys and values match server.py's OPTIONS table, so
 * the server can refuse anything else.
 */

import type { EdgeKind, PlanData, PlanEdge, PlanNode } from "./api";

export type Depth = "1" | "2" | "all";
export type ChainKind = "contains" | "shapes" | "changes" | "blocked_by";
export type LabelMode = "all" | "chain";
export type ShowMode = "all" | "unanswered" | "answered";
export type Layout = "graph" | "flow";
/** Which way the flow runs: left to right, or top to bottom. */
export type Direction = "lr" | "tb";

export interface ViewOptions {
  readonly layout: Layout;
  readonly direction: Direction;
  readonly depth: Depth;
  readonly chainKinds: readonly ChainKind[];
  readonly group: boolean;
  readonly collapsed: readonly string[];
  readonly labels: LabelMode;
  readonly show: ShowMode;
}

export const CHAIN_KINDS: readonly ChainKind[] = ["contains", "shapes", "changes", "blocked_by"];
export const CHAIN_KIND_NAME: Record<ChainKind, string> = {
  contains: "contains",
  shapes: "shapes",
  changes: "changes",
  blocked_by: "blocked by",
};

/** Shapes alone: a chain is what really depends on a decision, not what shares a section with it. */
export const DEFAULT_OPTIONS: ViewOptions = {
  layout: "flow",
  // Left to right on every screen, phone too: top to bottom spreads too wide
  // on a phone. The options turn it, and the choice is remembered.
  direction: "lr",
  depth: "all",
  chainKinds: ["shapes"],
  group: false,
  collapsed: [],
  labels: "all",
  show: "all",
};

const KEY = "planview-options";
/**
 * Saved chain kinds are trusted only beside this mark. A save without it can
 * hold a `contains` nobody switched on, and `contains` walks through the
 * section and context hubs, which lights most of the plan.
 */
const CHAIN_RULE = "decisions-only";

function pick<T extends string>(v: unknown, allowed: readonly T[], fallback: T): T {
  return allowed.includes(v as T) ? (v as T) : fallback;
}

/** A remembered choice for this browser; a blocked or odd store gives the defaults. */
export function loadOptions(): ViewOptions {
  let raw: unknown = null;
  try {
    raw = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (raw === null) {
      // The layout was remembered on its own before the options panel.
      const layout = localStorage.getItem("planview-layout");
      if (layout === "graph" || layout === "flow") return { ...DEFAULT_OPTIONS, layout };
    }
  } catch {
    raw = null;
  }
  if (typeof raw !== "object" || raw === null) return DEFAULT_OPTIONS;
  const o = raw as Record<string, unknown>;
  const kinds =
    Array.isArray(o.chainKinds) && o.chainRule === CHAIN_RULE
      ? CHAIN_KINDS.filter((k) => (o.chainKinds as unknown[]).includes(k))
      : DEFAULT_OPTIONS.chainKinds;
  return {
    layout: pick(o.layout, ["graph", "flow"], DEFAULT_OPTIONS.layout),
    direction: pick(o.direction, ["lr", "tb"], DEFAULT_OPTIONS.direction),
    depth: pick(o.depth, ["1", "2", "all"], DEFAULT_OPTIONS.depth),
    chainKinds: kinds,
    group: o.group === true,
    collapsed: Array.isArray(o.collapsed) ? o.collapsed.filter((s): s is string => typeof s === "string") : [],
    labels: pick(o.labels, ["all", "chain"], DEFAULT_OPTIONS.labels),
    show: pick(o.show, ["all", "unanswered", "answered"], DEFAULT_OPTIONS.show),
  };
}

export function saveOptions(o: ViewOptions): void {
  try {
    localStorage.setItem(KEY, JSON.stringify({ ...o, chainRule: CHAIN_RULE }));
  } catch {
    // A browser that blocks storage keeps the options for this visit only.
  }
}

export function maxDepth(d: Depth): number {
  return d === "all" ? Number.POSITIVE_INFINITY : Number(d);
}

export interface DerivedView {
  /** The plan as drawn: hidden decisions removed, a collapsed section's edges moved onto it. */
  readonly data: PlanData;
  /** A hidden id → the node that stands for it on screen (its collapsed section), or null when filtered out. */
  readonly alias: ReadonlyMap<string, string | null>;
  /** Decisions folded into each collapsed section. */
  readonly folded: ReadonlyMap<string, number>;
  /** Moved edges left out because they would have closed a loop up and down. */
  readonly loopsDropped: number;
}

/**
 * What is on screen under the options. A section is never filtered out: it
 * holds the structure. A collapsed section stands for its decisions, so an
 * edge to one of them goes to the section; an edge that would then point
 * both up and down between two nodes is left out and counted, never guessed.
 */
export function deriveView(data: PlanData, opts: ViewOptions): DerivedView {
  const collapsed = new Set(opts.collapsed);
  const alias = new Map<string, string | null>();
  const folded = new Map<string, number>();
  const keep: PlanNode[] = [];
  for (const n of data.nodes) {
    if (n.kind === "decision") {
      const answered = n.answer.length > 0;
      if ((opts.show === "answered" && !answered) || (opts.show === "unanswered" && answered)) {
        alias.set(n.id, null);
        continue;
      }
      if (n.parent !== null && collapsed.has(n.parent)) {
        alias.set(n.id, n.parent);
        folded.set(n.parent, (folded.get(n.parent) ?? 0) + 1);
        continue;
      }
    }
    keep.push(n);
  }
  const nodes = keep.map((n) =>
    folded.has(n.id) ? { ...n, title: `${n.title} · ${folded.get(n.id)} folded in` } : n,
  );
  const shown = (id: string): string | null => (alias.has(id) ? (alias.get(id) ?? null) : id);

  // Up/down edges must stay a DAG for the flow layout; only moved edges can break that.
  const downs = new Map<string, Set<string>>();
  const reaches = (from: string, to: string): boolean => {
    const seen = new Set<string>([from]);
    const stack = [from];
    while (stack.length > 0) {
      const id = stack.pop() as string;
      if (id === to) return true;
      for (const n of downs.get(id) ?? []) {
        if (!seen.has(n)) {
          seen.add(n);
          stack.push(n);
        }
      }
    }
    return false;
  };
  const addDown = (from: string, to: string) => {
    const set = downs.get(from) ?? new Set<string>();
    set.add(to);
    downs.set(from, set);
  };
  const seenEdge = new Set<string>();
  const kept: { edge: PlanEdge; moved: boolean }[] = [];
  for (const e of data.edges) {
    const from = shown(e.from);
    const to = shown(e.to);
    if (from === null || to === null || from === to) continue;
    const key = `${e.kind}|${from}|${to}|${e.option ?? ""}`;
    if (seenEdge.has(key)) continue;
    seenEdge.add(key);
    kept.push({ edge: { ...e, from, to }, moved: from !== e.from || to !== e.to });
  }
  // The file's own edges first (they are loop-free), then the moved ones, each
  // checked against everything already in.
  const structural = (e: PlanEdge) => e.kind === "contains" || e.kind === "shapes";
  for (const k of kept) if (structural(k.edge) && !k.moved) addDown(k.edge.from, k.edge.to);
  const edges: PlanEdge[] = [];
  let loopsDropped = 0;
  for (const k of kept) {
    if (structural(k.edge) && k.moved) {
      if (reaches(k.edge.to, k.edge.from)) {
        loopsDropped += 1;
        continue;
      }
      addDown(k.edge.from, k.edge.to);
    }
    edges.push(k.edge);
  }
  return { data: { ...data, nodes, edges }, alias, folded, loopsDropped };
}

/** The section a node is grouped under: a decision's section, or a section itself. */
export function sectionOf(n: PlanNode): string | null {
  if (n.kind === "context") return null;
  // `local`: with every md shown, the id carries its file's prefix.
  if (n.kind === "group") return n.local.startsWith("sec-") ? n.id : null;
  return n.parent;
}

export function kindsOf(opts: ViewOptions): ReadonlySet<EdgeKind> {
  return new Set<EdgeKind>(opts.chainKinds);
}
