/**
 * Loads the prototype's two files and builds each into the app's own graph
 * model, through the same `GraphView` → graphology builder the Graph view uses.
 */

import {
  buildGraphChunked,
  type HyllaGraph,
} from "@/features/graph/toGraphology";
import type { GraphView, GraphViewEdge } from "@/lib/hylla/types";
import type { BoardFile, BoardNode, CodeFile, CodeOrigin } from "./compact";

export interface LeftOut {
  reason: string;
  nodes: number;
  edges: number;
}

export interface BoardData {
  graph: HyllaGraph;
  source: string;
  node: ReadonlyMap<string, BoardNode>;
  sections: ReadonlyMap<string, string>;
  leftOut: readonly LeftOut[];
}

export interface CodeData {
  graph: HyllaGraph;
  origin: CodeOrigin;
  source: string;
  commit: string | null;
  area: ReadonlyMap<string, string>;
  file: ReadonlyMap<string, string>;
  leftOut: readonly LeftOut[];
}

async function fetchJson<T>(name: string): Promise<T> {
  const url = new URL(name, window.location.href);
  const res = await fetch(url);
  if (!res.ok)
    throw new Error(`${url.pathname} answered ${res.status} ${res.statusText}`);
  return (await res.json()) as T;
}

function view(nodes: GraphView["nodes"], edges: GraphViewEdge[]): GraphView {
  return {
    nodes,
    edges,
    node_total: nodes.length,
    edge_total: edges.length,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  };
}

/** The node's short name on screen: its id letter-number when it has one. */
export function boardName(n: BoardNode): string {
  const rest = n.title.includes(" · ")
    ? n.title.slice(n.title.indexOf(" · ") + 3)
    : n.title;
  return n.ident === null ? rest : `${n.ident} · ${rest}`;
}

export async function loadBoard(signal: AbortSignal): Promise<BoardData> {
  const file = await fetchJson<BoardFile>("graphproto/board.json");
  const graph = await buildGraphChunked(
    view(
      file.nodes.map((n) => ({
        id: n.id,
        name: boardName(n),
        kind: n.section ?? "none",
        has_children: false,
        enriched: n.answered,
      })),
      file.edges.map(([from, to]) => ({
        from,
        to,
        edge_family: "depends_on",
        relation_kind: "shaped by",
      })),
    ),
    signal,
  );
  return {
    graph,
    source: file.source,
    node: new Map(file.nodes.map((n) => [n.id, n])),
    sections: new Map(file.sections.map((s) => [s.id, s.title])),
    leftOut: [
      ...file.left_out,
      ...(graph.getAttribute("droppedEdges") > 0
        ? [
            {
              reason: "an end is not a decision",
              nodes: 0,
              edges: graph.getAttribute("droppedEdges"),
            },
          ]
        : []),
    ],
  };
}

export async function loadCode(signal: AbortSignal): Promise<CodeData> {
  const file = await fetchJson<CodeFile>("graphproto/code.json");
  const hasChildren = new Set<number>();
  const contains = file.relations.indexOf("contains");
  for (const [s, , r] of file.edges) if (r === contains) hasChildren.add(s);
  const graph = await buildGraphChunked(
    view(
      file.nodes.map(([id, name, kind], i) => ({
        id,
        name,
        kind,
        has_children: hasChildren.has(i),
        // Neither origin summarises a node (see `CodeOrigin`).
        enriched: false,
      })),
      file.edges.map(([s, t, r]) => {
        const rel = file.relations[r] ?? "related";
        return rel === "contains"
          ? {
              from: file.nodes[s][0],
              to: file.nodes[t][0],
              edge_family: "contains",
              relation_kind: null,
            }
          : {
              from: file.nodes[s][0],
              to: file.nodes[t][0],
              edge_family: "depends_on",
              relation_kind: rel,
            };
      }),
    ),
    signal,
  );
  return {
    graph,
    origin: file.origin,
    source: file.source,
    commit: file.built_at_commit,
    area: new Map(file.nodes.map(([id, , , area]) => [id, area])),
    file: new Map(file.nodes.map(([id, , , , path]) => [id, path])),
    leftOut: file.left_out,
  };
}
