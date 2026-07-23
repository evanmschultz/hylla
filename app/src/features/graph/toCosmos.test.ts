import { describe, expect, it } from "vitest";

import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";

import { toCosmos } from "./toCosmos";
import { toGraphology } from "./toGraphology";

/** Slim `GraphNode` fixture (FE2A flat wire) — fields the projection reads. */
function node(id: string, opts: { hasChildren?: boolean; enriched?: boolean } = {}): GraphNode {
  return {
    id,
    name: id,
    kind: "code.function_item",
    has_children: opts.hasChildren ?? false,
    enriched: opts.enriched ?? false,
  };
}

function edge(from: string, to: string, family: GraphViewEdge["edge_family"] = "contains"): GraphViewEdge {
  return { from, to, edge_family: family, relation_kind: family === "depends_on" ? "calls" : null };
}

function view(nodes: GraphNode[], edges: GraphViewEdge[]): GraphView {
  return { nodes, edges, node_total: nodes.length, edge_total: edges.length, truncated: false, communities: [] };
}

/** A small deterministic corpus: a folded root + 2 children + a sibling leaf. */
function sampleView(): GraphView {
  return view(
    [
      node("root", { hasChildren: true, enriched: true }),
      node("c1"),
      node("c2"),
      node("leaf"),
    ],
    [edge("root", "c1"), edge("root", "c2"), edge("c1", "leaf", "depends_on")],
  );
}

describe("toCosmos id↔index maps", () => {
  it("(a) roundtrips id↔index and is byte-stable across two rebuilds", () => {
    const v = sampleView();
    const a = toCosmos(toGraphology(v));
    const b = toCosmos(toGraphology(v));

    // Bidirectional roundtrip: idToIndex ∘ indexToId == identity.
    for (const [id, idx] of a.idToIndex) {
      expect(a.indexToId[idx]).toBe(id);
      expect(a.idToIndex.get(a.indexToId[idx])).toBe(idx);
    }
    expect(a.indexToId).toEqual(["root", "c1", "c2", "leaf"]);

    // Same input ⇒ identical maps across independent rebuilds.
    expect([...b.idToIndex.entries()]).toEqual([...a.idToIndex.entries()]);
    expect(b.indexToId).toEqual(a.indexToId);
  });
});

describe("toCosmos fold visible-count math (NO SILENT CAPS)", () => {
  it("(b) hidden nodes are size-0 with EXACT counts and ZERO nodes dropped", () => {
    const g = toGraphology(sampleView());
    const hidden = new Set(["c1", "c2"]); // fold root's subtree

    const c = toCosmos(g, hidden);

    // Total preserved: every array still has all 4 nodes.
    expect(c.total).toBe(4);
    expect(c.pointSizes.length).toBe(4);
    expect(c.pointPositions.length).toBe(8);
    expect(c.pointColors.length).toBe(16);
    expect(c.indexToId.length).toBe(4);

    // Exact visible-count math.
    expect(c.hiddenCount).toBe(2);
    expect(c.visibleCount).toBe(2);
    expect(c.visibleCount + c.hiddenCount).toBe(c.total);

    // Hidden ⇒ size 0 + alpha 0; visible ⇒ nonzero size.
    for (const id of ["c1", "c2"]) {
      const i = c.idToIndex.get(id)!;
      expect(c.pointSizes[i]).toBe(0);
      expect(c.pointColors[i * 4 + 3]).toBe(0);
    }
    for (const id of ["root", "leaf"]) {
      const i = c.idToIndex.get(id)!;
      expect(c.pointSizes[i]).toBeGreaterThan(0);
      expect(c.pointColors[i * 4 + 3]).toBe(1);
    }
  });

  it("(b') ids absent from the graph are ignored in hiddenCount", () => {
    const c = toCosmos(toGraphology(sampleView()), new Set(["ghost", "c1"]));
    expect(c.hiddenCount).toBe(1); // only c1 counts
    expect(c.visibleCount).toBe(3);
  });

  it("(b'') no fold ⇒ everything visible, total preserved", () => {
    const c = toCosmos(toGraphology(sampleView()));
    expect(c.hiddenCount).toBe(0);
    expect(c.visibleCount).toBe(c.total);
    expect(c.pointSizes.every((s) => s > 0)).toBe(true);
  });
});

describe("toCosmos links (index pairs)", () => {
  it("emits index pairs and drops links with a hidden endpoint", () => {
    const g = toGraphology(sampleView());

    // No fold: all 3 edges → 6 index entries.
    const all = toCosmos(g);
    expect(all.linkCount).toBe(3);
    expect(all.links.length).toBe(6);
    // root→c1 resolves to the indices of those ids.
    expect(all.links[0]).toBe(all.idToIndex.get("root"));
    expect(all.links[1]).toBe(all.idToIndex.get("c1"));

    // Fold c1: both root→c1 and c1→leaf touch c1 ⇒ only root→c2 survives.
    const folded = toCosmos(g, new Set(["c1"]));
    expect(folded.linkCount).toBe(1);
    expect(folded.links[0]).toBe(folded.idToIndex.get("root"));
    expect(folded.links[1]).toBe(folded.idToIndex.get("c2"));
    // Nodes are NOT dropped even when their links are.
    expect(folded.total).toBe(4);
  });
});

describe("toCosmos deterministic seed layout", () => {
  it("(c) positions are identical across two independent builds", () => {
    const v = sampleView();
    const a = toCosmos(toGraphology(v));
    const b = toCosmos(toGraphology(v));
    expect(Array.from(b.pointPositions)).toEqual(Array.from(a.pointPositions));
    // Deterministic (no RNG): index 0 sits on the +x axis at radius 0.5.
    expect(a.pointPositions[0]).toBeCloseTo(0.5, 6);
    expect(a.pointPositions[1]).toBeCloseTo(0, 6);
  });

  it("handles an empty graph without dropping the invariant", () => {
    const c = toCosmos(toGraphology(view([], [])));
    expect(c.total).toBe(0);
    expect(c.visibleCount).toBe(0);
    expect(c.pointPositions.length).toBe(0);
    expect(c.links.length).toBe(0);
  });
});
