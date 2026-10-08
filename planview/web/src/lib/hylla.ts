/**
 * The two wire types the copied graph code reads, cut down to the fields it
 * uses. The real ones live in app/src/lib/hylla and come from the Rust API;
 * here the Python server's plan graph is projected into this shape.
 */

export type EdgeFamily = "contains" | "shapes" | "blocked_by" | "changes" | "touches";

export interface GraphView {
  nodes: {
    id: string;
    name: string;
    kind: string;
    has_children: boolean;
    enriched: boolean;
  }[];
  edges: {
    from: string;
    to: string;
    edge_family: EdgeFamily;
    relation_kind: string | null;
  }[];
}
