import { describe, expect, it } from "vitest";

import { toGraphology } from "./toGraphology";
import type { Edge, GraphNode, GraphView, Scope } from "@/lib/hylla";
import { collectDescendants } from "./useFold";

/**
 * Fold-traversal correctness (node-env; no DOM). Locks `collectDescendants` —
 * the `contains`-subtree walk the fold hook hides on collapse + restores on
 * expand — over a REAL graphology model built by `toGraphology`, so the counts
 * the fold acceptance asserts (hidden descendants) are pinned at the logic level.
 */

const SCOPE: Scope = { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } };

function node(id: string, hasChildren = false): GraphNode {
  return {
    core: { id, scope: SCOPE, kind: "code.function_item", name: id, locator: null, content: null },
    version: { version_start: 1_000_000, version_end: null },
    enrichment: null,
    has_children: hasChildren,
  };
}

function edge(from: string, to: string, family: Edge["edge_family"] = "contains"): Edge {
  return {
    from,
    to,
    edge_family: family,
    relation_kind: family === "depends_on" ? "calls" : null,
    scope: SCOPE,
    algo_provenance: "test",
    confidence: 1,
    confidence_tier: "EXTRACTED",
    version: { version_start: 1_000_000, version_end: null },
  };
}

function view(nodes: GraphNode[], edges: Edge[]): GraphView {
  return { nodes, edges, node_total: nodes.length, edge_total: edges.length, truncated: false, communities: [] };
}

describe("collectDescendants (fold subtree walk)", () => {
  it("collects the full contains-subtree; roots stay visible", () => {
    // a → b → c (contains chain); a → d (contains). Folding a hides b,c,d.
    const g = toGraphology(
      view(
        [node("a", true), node("b", true), node("c"), node("d")],
        [edge("a", "b"), edge("b", "c"), edge("a", "d")],
      ),
    );
    const hidden = collectDescendants(g, new Set(["a"]));
    expect([...hidden].sort()).toEqual(["b", "c", "d"]);
    expect(hidden.has("a")).toBe(false); // the folded root is never hidden
  });

  it("ignores non-contains edges (depends_on does not fold)", () => {
    const g = toGraphology(view([node("a", true), node("b")], [edge("a", "b", "depends_on")]));
    expect(collectDescendants(g, new Set(["a"])).size).toBe(0);
  });

  it("composes nested folds — inner subtree stays hidden under the outer root", () => {
    // a ⊃ b ⊃ c. Folding both a and b: hidden = {b,c} (b hidden by a, c by both).
    const g = toGraphology(
      view([node("a", true), node("b", true), node("c")], [edge("a", "b"), edge("b", "c")]),
    );
    expect([...collectDescendants(g, new Set(["a", "b"]))].sort()).toEqual(["b", "c"]);
  });

  it("expand = empty root set ⇒ nothing hidden (restore)", () => {
    const g = toGraphology(view([node("a", true), node("b")], [edge("a", "b")]));
    expect(collectDescendants(g, new Set()).size).toBe(0);
  });

  it("terminates on a contains cycle (visited guard)", () => {
    // a → b → a (malformed contains cycle): must not spin; b hidden, a is root.
    const g = toGraphology(view([node("a", true), node("b", true)], [edge("a", "b"), edge("b", "a")]));
    const hidden = collectDescendants(g, new Set(["a"]));
    expect(hidden.has("b")).toBe(true);
  });
});
