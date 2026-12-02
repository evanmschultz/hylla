/**
 * The core's code flow answer: the nodes around one focus node, each in the
 * column the core gave it, and the edges between them. Callers sit in the
 * columns below zero, callees above it, and the focus at zero; a client
 * draws the columns as they come and decides none.
 */

import type { Scope } from "./types";

/** An edge's family, as the core stores it. */
export type CodeFlowEdgeFamily = "contains" | "depends_on" | "defines_value_of";

/** One node of the answer. */
export interface CodeFlowNode {
  readonly id: string;
  /** Its structural kind, as the parser named it (`code.function_item`, …). */
  readonly kind: string;
  readonly name: string;
  /** Its column: below zero up from the focus, above zero down from it. */
  readonly column: number;
  /** The node it was first reached from; null for the focus. */
  readonly via: string | null;
  /** More edges lead up from it than the answer holds. */
  readonly more_up: boolean;
  /** More edges lead down from it than the answer holds. */
  readonly more_down: boolean;
}

/** One edge of the answer; the core sends each pair of nodes once. */
export interface CodeFlowEdge {
  readonly from: string;
  readonly to: string;
  readonly family: CodeFlowEdgeFamily;
  /** The dependency verb (`calls`, `imports`, …); null off `depends_on`. */
  readonly verb: string | null;
}

/** The side of a node whose edges the walk stopped reading. */
export type CodeFlowSide = "up" | "down";

/** A node whose edges on one side the walk stopped reading at the edge cap. */
export interface CodeFlowCappedHub {
  readonly id: string;
  readonly side: CodeFlowSide;
  /** Edges the walk took on that side; at least one more exists. */
  readonly shown: number;
}

/** What the walk's bounds cut; all zero, false and empty when the answer is whole. */
export interface CodeFlowTruncation {
  /** A node at the up side's hop limit still had an edge to follow. */
  readonly depth_limited_up: boolean;
  /** A node at the down side's hop limit still had an edge to follow. */
  readonly depth_limited_down: boolean;
  /** Nodes the node limit kept out, at least. */
  readonly nodes_cut: number;
  /** Edges to those nodes, at least. */
  readonly edges_cut: number;
  /** Each node and side the edge cap stopped, the down walk's first. */
  readonly capped_hubs: readonly CodeFlowCappedHub[];
}

export interface CodeFlow {
  /** The focus the request named. */
  readonly focus: string;
  readonly nodes: readonly CodeFlowNode[];
  readonly edges: readonly CodeFlowEdge[];
  readonly truncation: CodeFlowTruncation;
  /** The focus node is not in the graph at the time read. */
  readonly missing_focus: boolean;
}

/** Which edges the flow follows: calls, every dependency verb, or containment. */
export type CodeFlowMode = "calls" | "deps" | "contains";

/**
 * What the flow asks the core for. Each limit left out takes the core's
 * default, and each one given is clamped to the core's range.
 */
export interface CodeFlowRequest {
  /** The node the flow centres on. */
  readonly focus: string;
  readonly mode?: CodeFlowMode;
  /** Hops up to callers; 0 walks no callers. */
  readonly hops_up?: number;
  /** Hops down to callees; 0 walks no callees. */
  readonly hops_down?: number;
  /** Nodes the answer holds, the focus included. */
  readonly max_nodes?: number;
  /** Edges a hop takes from one node, per side. */
  readonly max_edges_per_node?: number;
}

/** A flow read: the scope to read, and the request the core takes unchanged. */
export interface CodeFlowQuery {
  readonly scope: Scope;
  readonly request: CodeFlowRequest;
}
