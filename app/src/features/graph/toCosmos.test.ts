import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";
import { describe, expect, it, vi } from "vitest";
import {
  applySelectionFocus,
  mintDevRendererGeneration,
  updateProjection,
} from "./GraphCanvas";
import { type CosmosInput, toCosmos, visiblePointIndex } from "./toCosmos";
import { toGraphology } from "./toGraphology";

/** Slim `GraphNode` fixture (FE2A flat wire) — fields the projection reads. */
function node(
  id: string,
  opts: { hasChildren?: boolean; enriched?: boolean } = {},
): GraphNode {
  return {
    id,
    name: id,
    kind: "code.function_item",
    has_children: opts.hasChildren ?? false,
    enriched: opts.enriched ?? false,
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
    concept_groups: [],
  };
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

/** Reads one alpha channel from an index-aligned Cosmos RGBA array. */
function alphaAt(colors: Float32Array, index: number): number {
  return colors[index * 4 + 3];
}

/** Resolves a fixture id without hiding a missing-map failure behind `!`. */
function pointIndex(input: CosmosInput, id: string): number {
  const index = input.idToIndex.get(id);
  expect(index, `missing projected id ${id}`).toBeDefined();
  if (index === undefined) throw new Error(`missing projected id ${id}`);
  return index;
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
      const i = pointIndex(c, id);
      expect(c.pointSizes[i]).toBe(0);
      expect(c.pointColors[i * 4 + 3]).toBe(0);
    }
    for (const id of ["root", "leaf"]) {
      const i = pointIndex(c, id);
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
    expect(all.linkColors.length).toBe(12);
    // root→c1 resolves to the indices of those ids.
    expect(all.links[0]).toBe(all.idToIndex.get("root"));
    expect(all.links[1]).toBe(all.idToIndex.get("c1"));

    // Fold c1: both root→c1 and c1→leaf touch c1 ⇒ only root→c2 survives.
    const folded = toCosmos(g, new Set(["c1"]));
    expect(folded.linkCount).toBe(1);
    expect(folded.linkColors.length).toBe(4);
    expect(folded.links[0]).toBe(folded.idToIndex.get("root"));
    expect(folded.links[1]).toBe(folded.idToIndex.get("c2"));
    // Nodes are NOT dropped even when their links are.
    expect(folded.total).toBe(4);
  });
});

describe("toCosmos selection neighborhood styling", () => {
  it("keeps selected + immediate neighbors legible and dims unrelated points", () => {
    const selected = toCosmos(toGraphology(sampleView()), new Set(), "c1");
    const c1 = pointIndex(selected, "c1");
    const root = pointIndex(selected, "root");
    const leaf = pointIndex(selected, "leaf");
    const unrelated = pointIndex(selected, "c2");

    expect(Array.from(selected.pointColors.slice(c1 * 4, c1 * 4 + 4))).toEqual([
      expect.closeTo(0.35),
      expect.closeTo(0.72),
      1,
      1,
    ]);
    expect(alphaAt(selected.pointColors, root)).toBe(1);
    expect(alphaAt(selected.pointColors, leaf)).toBe(1);
    expect(alphaAt(selected.pointColors, unrelated)).toBeCloseTo(0.12);
  });

  it("emphasizes selected-incident links and dims unrelated links", () => {
    const selected = toCosmos(toGraphology(sampleView()), new Set(), "c1");

    expect(selected.linkColors.length).toBe(selected.linkCount * 4);
    // Edge order is root-c1, root-c2, c1-leaf.
    expect(alphaAt(selected.linkColors, 0)).toBeCloseTo(0.95);
    expect(alphaAt(selected.linkColors, 1)).toBeCloseTo(0.07);
    expect(alphaAt(selected.linkColors, 2)).toBeCloseTo(0.95);
  });

  it("background-clear projection restores neutral point and link colors", () => {
    const neutral = toCosmos(toGraphology(sampleView()));

    for (let index = 0; index < neutral.total; index += 1) {
      expect(alphaAt(neutral.pointColors, index)).toBe(1);
    }
    for (let index = 0; index < neutral.linkCount; index += 1) {
      expect(alphaAt(neutral.linkColors, index)).toBeCloseTo(0.42);
    }
  });

  it("lets hidden state win over selection and refuses hidden focus", () => {
    const hiddenSelection = toCosmos(
      toGraphology(sampleView()),
      new Set(["c1"]),
      "c1",
    );
    const c1 = pointIndex(hiddenSelection, "c1");
    const c2 = pointIndex(hiddenSelection, "c2");

    expect(hiddenSelection.pointSizes[c1]).toBe(0);
    expect(alphaAt(hiddenSelection.pointColors, c1)).toBe(0);
    expect(alphaAt(hiddenSelection.pointColors, c2)).toBe(1);
    expect(visiblePointIndex(hiddenSelection, "c1")).toBeUndefined();
    expect(visiblePointIndex(hiddenSelection, "c2")).toBe(c2);
    expect(hiddenSelection.linkColors.length).toBe(
      hiddenSelection.linkCount * 4,
    );
    expect(alphaAt(hiddenSelection.linkColors, 0)).toBeCloseTo(0.42);
  });

  it("preserves positions, node count, and id-index mapping across style/fold refreshes", () => {
    const graph = toGraphology(sampleView());
    const neutral = toCosmos(graph);
    const selected = toCosmos(graph, new Set(), "c1");
    const folded = toCosmos(graph, new Set(["c2"]), "c1");

    expect(selected.total).toBe(neutral.total);
    expect(folded.total).toBe(neutral.total);
    expect(selected.pointPositions).toEqual(neutral.pointPositions);
    expect(folded.pointPositions).toEqual(neutral.pointPositions);
    expect([...selected.idToIndex]).toEqual([...neutral.idToIndex]);
    expect([...folded.idToIndex]).toEqual([...neutral.idToIndex]);
    expect(selected.indexToId).toEqual(neutral.indexToId);
    expect(folded.indexToId).toEqual(neutral.indexToId);
  });
});

describe("GraphCanvas imperative projection seam", () => {
  it("keeps renderer generations unique across simulated HMR module lifetimes", () => {
    const persistedHotData: Record<string, unknown> = {};

    // Each call represents a fresh module evaluation receiving Vite's same
    // persisted `import.meta.hot.data` object.
    const firstModuleGeneration = mintDevRendererGeneration(persistedHotData);
    const secondModuleGeneration = mintDevRendererGeneration(persistedHotData);
    const thirdModuleGeneration = mintDevRendererGeneration(persistedHotData);

    expect([
      firstModuleGeneration,
      secondModuleGeneration,
      thirdModuleGeneration,
    ]).toEqual([1, 2, 3]);
    expect(
      new Set([
        firstModuleGeneration,
        secondModuleGeneration,
        thirdModuleGeneration,
      ]).size,
    ).toBe(3);
  });

  it("uses a monotonic module fallback without HMR data", () => {
    const first = mintDevRendererGeneration();
    const second = mintDevRendererGeneration();
    expect(second).toBe(first + 1);
  });

  it("updates only style/link setters and never uploads positions", () => {
    const input = toCosmos(toGraphology(sampleView()), new Set(), "c1");
    const cosmos = {
      setPointPositions: vi.fn(),
      setPointColors: vi.fn(),
      setPointSizes: vi.fn(),
      setLinks: vi.fn(),
      setLinkColors: vi.fn(),
      render: vi.fn(),
    };

    updateProjection(cosmos, input);

    expect(cosmos.setPointColors).toHaveBeenCalledExactlyOnceWith(
      input.pointColors,
    );
    expect(cosmos.setPointSizes).toHaveBeenCalledExactlyOnceWith(
      input.pointSizes,
    );
    expect(cosmos.setLinks).toHaveBeenCalledExactlyOnceWith(input.links);
    expect(cosmos.setLinkColors).toHaveBeenCalledExactlyOnceWith(
      input.linkColors,
    );
    expect(cosmos.render).toHaveBeenCalledExactlyOnceWith(undefined, 0);
    expect(cosmos.setPointPositions).not.toHaveBeenCalled();
  });

  it("focuses a visible index and clears focus for a hidden selection", () => {
    const graph = toGraphology(sampleView());
    const visible = toCosmos(graph);
    const hidden = toCosmos(graph, new Set(["c1"]));
    const cosmos = { setConfigPartial: vi.fn() };

    expect(applySelectionFocus(cosmos, visible, "c1")).toBe("c1");
    expect(cosmos.setConfigPartial).toHaveBeenLastCalledWith({
      focusedPointIndex: pointIndex(visible, "c1"),
    });

    expect(applySelectionFocus(cosmos, hidden, "c1")).toBeNull();
    expect(cosmos.setConfigPartial).toHaveBeenLastCalledWith({
      focusedPointIndex: undefined,
    });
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
