import { describe, expect, it } from "vitest";

import type { Edge, GraphNode, GraphView, Scope } from "@/lib/hylla";

import { toGraphology } from "./toGraphology";

const SCOPE: Scope = { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } };

/** Minimal `GraphNode` fixture — only the fields `toGraphology` reads. */
function node(id: string, opts: { hasChildren?: boolean; enriched?: boolean; kind?: string } = {}): GraphNode {
  return {
    core: {
      id,
      scope: SCOPE,
      kind: opts.kind ?? "code.function_item",
      name: id,
      locator: null,
      content: null,
    },
    version: { version_start: 1_000_000, version_end: null },
    enrichment: opts.enriched
      ? {
          algo_provenance: "test",
          algo_version: "0",
          review_due: false,
          last_reviewed_at: null,
          review_pass: 0,
          status: "enriched",
          summary: "s",
        }
      : null,
    has_children: opts.hasChildren ?? false,
  };
}

function edge(from: string, to: string, family: Edge["edge_family"] = "contains"): Edge {
  return {
    from,
    to,
    edge_family: family,
    relation_kind: family === "depends_on" ? "calls" : null,
    scope: SCOPE,
    algo_provenance: "tree-sitter@0.1.0",
    confidence: 1,
    confidence_tier: "EXTRACTED",
    version: { version_start: 1_000_000, version_end: null },
  };
}

function view(nodes: GraphNode[], edges: Edge[]): GraphView {
  return { nodes, edges, node_total: nodes.length, edge_total: edges.length, truncated: false, communities: [] };
}

describe("toGraphology fold + render attrs", () => {
  it("maps has_children → hasChildren fold-affordance attr", () => {
    const g = toGraphology(view([node("parent", { hasChildren: true }), node("child")], [edge("parent", "child")]));
    expect(g.getNodeAttribute("parent", "hasChildren")).toBe(true);
    expect(g.getNodeAttribute("child", "hasChildren")).toBe(false);
  });

  it("maps enrichment presence → enriched attr and name → label", () => {
    const g = toGraphology(view([node("a", { enriched: true }), node("b")], []));
    expect(g.getNodeAttribute("a", "enriched")).toBe(true);
    expect(g.getNodeAttribute("b", "enriched")).toBe(false);
    expect(g.getNodeAttribute("a", "label")).toBe("a");
  });

  it("carries edge family + relation_kind onto edge attrs", () => {
    const g = toGraphology(view([node("a"), node("b")], [edge("a", "b", "depends_on")]));
    const key = g.edges()[0];
    expect(g.getEdgeAttribute(key, "edgeFamily")).toBe("depends_on");
    expect(g.getEdgeAttribute(key, "relationKind")).toBe("calls");
  });

  it("keeps parallel edges of different families (multigraph)", () => {
    const g = toGraphology(view([node("a"), node("b")], [edge("a", "b", "contains"), edge("a", "b", "depends_on")]));
    expect(g.size).toBe(2);
  });

  it("drops + counts edges whose endpoint was kind-filtered out (never silent)", () => {
    // `ghost` is not in nodes (excluded by the decl-level kind filter upstream).
    const g = toGraphology(view([node("a")], [edge("a", "ghost")]));
    expect(g.size).toBe(0);
    expect(g.getAttribute("droppedEdges")).toBe(1);
  });

  it("self-consistency: order === node_total for the built graph", () => {
    const nodes = [node("a"), node("b"), node("c")];
    const g = toGraphology(view(nodes, []));
    expect(g.order).toBe(nodes.length);
  });
});
