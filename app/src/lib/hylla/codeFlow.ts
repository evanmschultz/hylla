/**
 * The core's code flow answer: the nodes around one focus node, each in the
 * column the core gave it, and the edges between them. Callers sit in the
 * columns below zero, callees above it, and the focus at zero; a client
 * draws the columns as they come and decides none.
 */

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

/** What the walk's bounds cut; all zero and false when the answer is whole. */
export interface CodeFlowTruncation {
  /** A node at the hop limit still had an edge to follow. */
  readonly depth_limited: boolean;
  /** Nodes the node limit kept out, at least. */
  readonly nodes_cut: number;
  /** Edges to those nodes, at least. */
  readonly edges_cut: number;
}

export interface CodeFlow {
  readonly nodes: readonly CodeFlowNode[];
  readonly edges: readonly CodeFlowEdge[];
  readonly truncation: CodeFlowTruncation;
  /** The focus node is not in the graph at the time read. */
  readonly missing_focus: boolean;
}
