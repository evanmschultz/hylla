/**
 * A code flow answer as the flow view's input: one pure pass over the
 * answer, with no DOM.
 *
 * The core sends each node's column and names the focus, so the client
 * decides no level: a node's given level is its column less the least column
 * the answer holds, and every edge is a level edge with `from` as its upper
 * end. A self-call is a level edge from a box to itself, which the layout
 * draws as a loop. The capped hubs are already each node's more flags. Calls and dependencies run from
 * the caller to the callee, and `contains` from the parent to the child, so
 * an edge that agrees with the columns runs down the flow; one that does not,
 * as in a cycle, is drawn against it and moves no box.
 *
 * The cost is one pass over the nodes and one over the edges, with one map
 * lookup per node and two per edge.
 */

import type { CodeFlow, CodeFlowMode } from "@/lib/hylla";
import type { FlowEdgeContent, FlowNodeContent } from "./FlowSurface";
import type { FlowTone } from "./flowColors";
import type { FlowInput, FlowNouns } from "./fromBoard";
import { EdgeKind } from "./layout/levelLayout";

/** One node's box, in layout units. */
export const CODE_BOX_WIDTH = 220;
export const CODE_BOX_HEIGHT = 56;

export const CODE_NOUNS: FlowNouns = {
  node: "node",
  nodes: "nodes",
  edge: "edge",
  edges: "edges",
  notDrawnWhy: "an end is not a node here, or it repeats an edge.",
};

/** A kind's chip and colour, found by a whole word of its name. */
const KIND_LOOKS: readonly {
  readonly words: readonly string[];
  readonly mark: string;
  readonly tone: FlowTone;
}[] = [
  {
    words: ["function", "method", "constructor", "closure", "lambda"],
    mark: "fn",
    tone: "blue",
  },
  {
    words: ["struct", "class", "enum", "trait", "interface", "type", "impl"],
    mark: "type",
    tone: "magenta",
  },
  {
    words: ["mod", "module", "namespace", "package", "file"],
    mark: "mod",
    tone: "green",
  },
  {
    words: ["const", "constant", "static", "variable", "field"],
    mark: "val",
    tone: "yellow",
  },
];

/** The kind's last part, in words: `code.function_item` is "function item". */
export const kindWords = (kind: string): string =>
  kind.slice(kind.lastIndexOf(".") + 1).replace(/_/g, " ");

/**
 * A kind no word names takes its first three letters and the cyan tone. A
 * word matches only whole: `modifier` is not a `mod`.
 */
function kindLook(kind: string): { mark: string; tone: FlowTone } {
  const words = kindWords(kind).toLowerCase();
  const parts = words.split(" ");
  for (const look of KIND_LOOKS) {
    if (look.words.some((word) => parts.includes(word))) return look;
  }
  return { mark: words.replace(/ /g, "").slice(0, 3), tone: "cyan" };
}

/** Which way a box has more edges than the answer holds; no count is known. */
function moreWords(up: boolean, down: boolean): string | null {
  if (up && down) return "more up and down";
  if (up) return "more up";
  if (down) return "more down";
  return null;
}

export function fromCodeFlow(flow: CodeFlow): FlowInput {
  const index = new Map<string, number>();
  const nodes: FlowNodeContent[] = [];
  const columns: number[] = [];
  let least = Number.POSITIVE_INFINITY;
  for (const node of flow.nodes) {
    if (index.has(node.id)) continue;
    index.set(node.id, nodes.length);
    const { mark, tone } = kindLook(node.kind);
    const more = moreWords(node.more_up, node.more_down);
    const kind = kindWords(node.kind);
    nodes.push({
      id: node.id,
      title: node.name,
      mark,
      tone,
      detail: more === null ? kind : `${kind} · ${more}`,
    });
    columns.push(node.column);
    least = Math.min(least, node.column);
  }
  const focus = index.has(flow.focus) ? flow.focus : null;
  const n = nodes.length;
  const upper: number[] = [];
  const lower: number[] = [];
  const edges: FlowEdgeContent[] = [];
  const seen = new Set<string>();
  let dropped = 0;
  for (const edge of flow.edges) {
    const from = index.get(edge.from);
    const to = index.get(edge.to);
    // A node id may hold any text, so the pair is joined as JSON: no two
    // pairs share an id.
    const id = JSON.stringify([edge.from, edge.to]);
    if (from === undefined || to === undefined || seen.has(id)) {
      dropped += 1;
      continue;
    }
    seen.add(id);
    upper.push(from);
    lower.push(to);
    edges.push({ id, kind: "level" });
  }
  const width = new Float64Array(n).fill(CODE_BOX_WIDTH);
  const height = new Float64Array(n).fill(CODE_BOX_HEIGHT);
  return {
    graph: {
      width,
      height,
      level: Int32Array.from(columns, (column) => column - least),
      upper: Int32Array.from(upper),
      lower: Int32Array.from(lower),
      kind: new Uint8Array(upper.length).fill(EdgeKind.level),
    },
    width,
    height,
    nodes,
    edges,
    focus,
    whole: false,
    dropped,
  };
}

/** `n` and its noun, singular for one. */
const count = (n: number, one: string, many: string) =>
  n === 1 ? `1 ${one}` : `${n} ${many}`;

/**
 * What lies past each side's last hop, in the words of the edges a mode
 * follows: an edge's `from` end is up, so the up side holds callers,
 * dependents or containers, and the down side what those reach.
 */
export const CODE_FLOW_PAST_HOPS: Readonly<
  Record<CodeFlowMode, { readonly up: string; readonly down: string }>
> = {
  calls: {
    up: "More callers lie past the hops shown.",
    down: "More callees lie past the hops shown.",
  },
  deps: {
    up: "More nodes that depend on this lie past the hops shown.",
    down: "More nodes this depends on lie past the hops shown.",
  },
  contains: {
    up: "More containers lie past the hops shown.",
    down: "More contained nodes lie past the hops shown.",
  },
};

/**
 * What the core cut, in words, one sentence a part; empty when the answer
 * is whole. The core's counts are lower bounds, and are said so.
 *
 * @param mode the mode the answer was read in: it names the two sides.
 */
export function codeFlowLeftOut(
  flow: CodeFlow,
  mode: CodeFlowMode = "calls",
): string[] {
  const words: string[] = [];
  const cut = flow.truncation;
  const past = CODE_FLOW_PAST_HOPS[mode];
  if (flow.missing_focus)
    words.push("The focus node is not in the graph at this time.");
  if (cut.depth_limited_up) words.push(past.up);
  if (cut.depth_limited_down) words.push(past.down);
  if (cut.nodes_cut > 0)
    words.push(
      `At least ${count(cut.nodes_cut, "more node", "more nodes")} past the node limit.`,
    );
  if (cut.edges_cut > 0)
    words.push(
      cut.edges_cut === 1
        ? "At least 1 more edge to those nodes is not drawn."
        : `At least ${cut.edges_cut} more edges to those nodes are not drawn.`,
    );
  return words;
}
