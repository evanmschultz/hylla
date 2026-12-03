import type { GraphView } from "@/lib/hylla";

export type Steps = 1 | 2 | "all";
export type Direction = "children" | "dependencies" | "dependants";
export type Relationship =
  | "child work"
  | "relies on"
  | "calls"
  | "reference"
  | "blocked by";

// These are illustrative declarations, not a conversion of work.db or corpus data.
export const comparisonNodes = [
  {
    id: "goal",
    name: "Make graph inspection useful",
    kind: "Goal",
    detail: "Keep the graph visible while reading a node.",
  },
  {
    id: "work",
    name: "Build node inspection pair",
    kind: "Child work order",
    detail: "Compare two nonmodal inspection layouts before choosing one.",
  },
  {
    id: "inspect",
    name: "inspectNode",
    kind: "Function",
    detail: "The work order relies on this illustrative function.",
  },
  {
    id: "neighbors",
    name: "connectedNodes",
    kind: "Function",
    detail: "Called by inspectNode. Returns the connected nodes.",
  },
  {
    id: "reference",
    name: "Graph reading notes",
    kind: "Reference",
    detail: "Linked reading. Not child work or a dependency.",
  },
  {
    id: "wait",
    name: "Developer chooses the layout",
    kind: "Wait",
    detail: "Blocks the work order. Not a function dependency.",
  },
] as const;

export const comparisonLinks: readonly {
  from: string;
  to: string;
  relationship: Relationship;
}[] = [
  { from: "goal", to: "work", relationship: "child work" },
  { from: "work", to: "inspect", relationship: "relies on" },
  { from: "inspect", to: "neighbors", relationship: "calls" },
  { from: "work", to: "reference", relationship: "reference" },
  { from: "work", to: "wait", relationship: "blocked by" },
];

export const comparisonView: GraphView = {
  nodes: comparisonNodes.map((node) => ({
    id: node.id,
    name: `${node.kind}: ${node.name}`,
    kind: node.kind,
    has_children: false,
    enriched: false,
  })),
  edges: comparisonLinks.map((link) => ({
    from: link.from,
    to: link.to,
    edge_family: "depends_on",
    relation_kind: link.relationship,
  })),
  node_total: comparisonNodes.length,
  edge_total: comparisonLinks.length,
  truncated: false,
  excluded: {
    nodes: 0,
    nodes_by_kind: {},
    edges_dangling_filtered: 0,
    edges_dangling_unresolved: 0,
    edges_left_out: 0,
  },
  concept_groups: [],
};

export function inspectChain(
  focus: string,
  direction: Direction,
  steps: Steps,
): Map<string, number> {
  const found = new Map<string, number>();
  const seen = new Set([focus]);
  let frontier = [focus];
  const limit = steps === "all" ? Number.POSITIVE_INFINITY : steps;
  for (
    let distance = 1;
    distance <= limit && frontier.length > 0;
    distance += 1
  ) {
    const next: string[] = [];
    for (const id of frontier) {
      for (const link of comparisonLinks) {
        const chainLink =
          link.relationship === "child work" ||
          link.relationship === "relies on" ||
          link.relationship === "calls";
        const matches =
          direction === "children"
            ? link.relationship === "child work"
            : chainLink;
        if (!matches) continue;
        const from = direction === "dependants" ? link.to : link.from;
        const to = direction === "dependants" ? link.from : link.to;
        if (from !== id || seen.has(to)) continue;
        seen.add(to);
        found.set(to, distance);
        next.push(to);
      }
    }
    frontier = next;
  }
  return found;
}
