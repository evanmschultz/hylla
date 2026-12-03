import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { toGraphology } from "./toGraphology";
import { collectDescendants, foldsAbove } from "./useFold";

/**
 * Fold-traversal correctness (node-env; no DOM). Locks `collectDescendants` —
 * the `contains`-subtree walk the fold hook hides on collapse + restores on
 * expand — over a REAL graphology model built by `toGraphology`, so the counts
 * the fold acceptance asserts (hidden descendants) are pinned at the logic level.
 *
 * Fixtures build the SLIM flat wire (FE2A): `GraphNode` = id/name/kind/
 * has_children/enriched, `GraphViewEdge` = from/to/edge_family/relation_kind —
 * exactly what `toGraphology` consumes, no `core`/provenance envelope.
 */

function node(id: string, hasChildren = false): GraphNode {
  return {
    id,
    name: id,
    kind: "code.function_item",
    has_children: hasChildren,
    enriched: false,
  };
}

function edge(
  from: string,
  to: string,
  family: GraphViewEdge["edge_family"] = "contains",
): GraphViewEdge {
  return {
    from,
    to,
    edge_family: family,
    relation_kind: family === "depends_on" ? "calls" : null,
  };
}

function view(nodes: GraphNode[], edges: GraphViewEdge[]): GraphView {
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
      edges_left_out: 0,
    },
    concept_groups: [],
  };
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
    const g = toGraphology(
      view([node("a", true), node("b")], [edge("a", "b", "depends_on")]),
    );
    expect(collectDescendants(g, new Set(["a"])).size).toBe(0);
  });

  it("composes nested and disjoint roots without hiding their own origins", () => {
    // a ⊃ b ⊃ c and x ⊃ y. Folding a, b, and x hides the union; b is hidden
    // by the different root a, while outer/disjoint origins a and x stay visible.
    const g = toGraphology(
      view(
        [
          node("a", true),
          node("b", true),
          node("c"),
          node("x", true),
          node("y"),
        ],
        [edge("a", "b"), edge("b", "c"), edge("x", "y")],
      ),
    );
    const hidden = collectDescendants(g, new Set(["a", "b", "x"]));
    expect([...hidden].sort()).toEqual(["b", "c", "y"]);
    expect(hidden.has("a")).toBe(false);
    expect(hidden.has("b")).toBe(true);
    expect(hidden.has("x")).toBe(false);
  });

  it("expand = empty root set ⇒ nothing hidden (restore)", () => {
    const g = toGraphology(
      view([node("a", true), node("b")], [edge("a", "b")]),
    );
    expect(collectDescendants(g, new Set()).size).toBe(0);
  });

  it("a single-root contains cycle terminates without hiding its origin", () => {
    // a → b → a (malformed contains cycle): b hides, but folded root a stays.
    const g = toGraphology(
      view(
        [node("a", true), node("b", true)],
        [edge("a", "b"), edge("b", "a")],
      ),
    );
    const hidden = collectDescendants(g, new Set(["a"]));
    expect([...hidden]).toEqual(["b"]);
    expect(hidden.has("a")).toBe(false);
  });

  it("multiple folded roots on one cycle may hide each other", () => {
    // Each per-root traversal excludes only its own origin: a hides via b's
    // traversal and b hides via a's, so the shared union contains both.
    const g = toGraphology(
      view(
        [node("a", true), node("b", true)],
        [edge("a", "b"), edge("b", "a")],
      ),
    );
    const hidden = collectDescendants(g, new Set(["a", "b"]));
    expect([...hidden].sort()).toEqual(["a", "b"]);
  });
});

describe("foldsAbove (the folds a pinned node opens)", () => {
  // a holds b, b holds c, x also holds c; y stands apart.
  const g = toGraphology(
    view(
      [
        node("a", true),
        node("b", true),
        node("c"),
        node("x", true),
        node("y", true),
      ],
      [edge("a", "b"), edge("b", "c"), edge("x", "c")],
    ),
  );

  it("names every folded root above the node, on every path up", () => {
    expect(
      [...foldsAbove(g, new Set(["a", "b", "x", "y"]), "c")].sort(),
    ).toEqual(["a", "b", "x"]);
  });

  it("names nothing for a node no fold hides, and ends on a cycle", () => {
    expect(foldsAbove(g, new Set(["y"]), "c").size).toBe(0);
    const loop = toGraphology(
      view(
        [node("p", true), node("q", true)],
        [edge("p", "q"), edge("q", "p")],
      ),
    );
    expect([...foldsAbove(loop, new Set(["p"]), "q")]).toEqual(["p"]);
  });
});
