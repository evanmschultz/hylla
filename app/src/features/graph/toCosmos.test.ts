import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";
import { describe, expect, it, vi } from "vitest";
import { chainIndexOf, edgeLit, walkChain } from "./chain";
import {
  applySelectionFocus,
  legendClassName,
  mintDevRendererGeneration,
  updateProjection,
} from "./GraphCanvas";
import {
  FALLBACK_GRAPH_COLORS,
  type GraphColors,
  graphColors,
  HUE_FALLBACK,
  HUES,
  OTHER_KIND_COLOR,
} from "./themeColors";
import {
  type CosmosInput,
  filterByKind,
  foldedLeads,
  hoverLinks,
  kindPalette,
  LABEL_BUDGET,
  LABEL_GAP_X,
  LABEL_MAX_CHARS,
  labelText,
  nodeName,
  pickLabelSites,
  rankedPointIndices,
  SPACE_SIZE,
  stepItems,
  toCosmos,
  visiblePointIndex,
} from "./toCosmos";
import { type HyllaGraph, toGraphology } from "./toGraphology";

it("keeps a lone same-kind link visible unless its endpoint is folded", () => {
  const graph = toGraphology(view([node("a"), node("b")], [edge("a", "b")]));
  const both = toCosmos(graph, new Set());
  expect(filterByKind(both, "code.function_item").hasVisibleLinks).toBe(true);
  expect(toCosmos(graph, new Set(["b"])).hasVisibleLinks).toBe(false);
});

it("filters points and both ends of links without losing the original drawing", () => {
  const graph = toGraphology(
    view(
      [{ ...node("a"), kind: "file" }, node("b"), node("c"), node("d")],
      [edge("a", "b"), edge("b", "c"), edge("c", "a"), edge("c", "d")],
    ),
  );
  const all = toCosmos(graph, new Set(["d"]));
  const shown = filterByKind(all, "code.function_item");
  expect(shown.visibleCount).toBe(2);
  expect(visiblePointIndex(shown, "a")).toBeUndefined();
  expect(visiblePointIndex(shown, "d")).toBeUndefined();
  expect(shown.pointColors[3]).toBe(0);
  expect(shown.links).toBe(all.links);
  expect(shown.linkColors[3]).toBe(0);
  expect(shown.linkColors[7]).toBeGreaterThan(0);
  expect(shown.linkColors[11]).toBe(0);
  const hover = hoverLinks(graph, shown, "b");
  expect(hover?.linkColors[3]).toBe(0);
  expect(hover?.linkColors[7]).toBeGreaterThan(0);
  expect(hover?.linkColors[11]).toBe(0);
  const files = filterByKind(all, "file");
  expect(files.hasVisibleLinks).toBe(false);
  expect(shown.hasVisibleLinks).toBe(true);
  expect(all.hasVisibleLinks).toBe(true);
  expect(files.pointColors[7]).toBe(0);
  expect(files.pointColors[11]).toBe(0);
  const restored = filterByKind(all, null);
  expect(restored.visibleCount).toBe(3);
  expect(visiblePointIndex(restored, "a")).toBe(0);
  expect(restored.pointColors[3]).toBeGreaterThan(0);
  expect(restored.linkCount).toBe(3);
  expect(restored.linkColors[3]).toBeGreaterThan(0);
});

/** A theme as the graph reads it, with every colour it uses set. */
function themeOf(mode: "light" | "dark") {
  const vars: Record<string, string> = {
    "--background": mode === "light" ? "#ffffff" : "#000000",
    "--primary": "#cc2200",
    "--muted-foreground": "#666666",
    "--terminal-ansi-blue": "#0000aa",
    "--terminal-ansi-bright-blue": "#6688ff",
    "--terminal-ansi-magenta": "#aa00aa",
    "--terminal-ansi-bright-magenta": "#ff66ff",
  };
  return graphColors({ read: (name) => vars[name] ?? "", mode });
}
const LIGHT = themeOf("light");
const DARK = themeOf("dark");

/** Slim `GraphNode` fixture — the fields the projection reads. */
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

describe("toCosmos dot size by graph size", () => {
  /** One hub of degree 4 among `total` nodes; the rest have no edges. */
  function hubGraph(total: number) {
    const nodes = [node("hub")];
    for (let k = 0; k < total - 1; k += 1) nodes.push(node(`n${k}`));
    const edges = [1, 2, 3, 4].map((k) => edge("hub", `n${k}`));
    return toGraphology(view(nodes, edges));
  }

  it("sizes a degree-4 node at 13 in a graph under 1000 nodes", () => {
    const c = toCosmos(hubGraph(50));
    expect(c.pointSizes[c.idToIndex.get("hub") as number]).toBeCloseTo(13, 5);
  });

  it("sizes a degree-4 node at 6.2 in a graph of 1000 nodes or more", () => {
    const c = toCosmos(hubGraph(1000));
    expect(c.pointSizes[c.idToIndex.get("hub") as number]).toBeCloseTo(6.2, 5);
  });

  it("keeps a hidden node at 0 in either size", () => {
    for (const total of [50, 1000]) {
      const c = toCosmos(hubGraph(total), new Set(["hub"]));
      expect(c.pointSizes[c.idToIndex.get("hub") as number]).toBe(0);
    }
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
      expect(c.pointColors[i * 4 + 3]).toBeGreaterThan(0);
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

describe("toCosmos selection styling", () => {
  it("lights the selection's whole chain and dims a sibling off it", () => {
    const selected = toCosmos(
      toGraphology(sampleView()),
      new Set(),
      "c1",
      LIGHT,
    );
    const c1 = pointIndex(selected, "c1");
    const root = pointIndex(selected, "root");
    const leaf = pointIndex(selected, "leaf");
    const unrelated = pointIndex(selected, "c2");

    expect(Array.from(selected.pointColors.slice(c1 * 4, c1 * 4 + 4))).toEqual(
      LIGHT.primary.map((c) => expect.closeTo(c)),
    );
    // root contains c1 (up) and c1 uses leaf (down): both are lit whole,
    // whatever their enrichment. c2 is a sibling, reached only up and then
    // down, so it is off the chain and dims as a small graph dims.
    expect(alphaAt(selected.pointColors, root)).toBe(1);
    expect(alphaAt(selected.pointColors, leaf)).toBe(1);
    expect(alphaAt(selected.pointColors, unrelated)).toBeCloseTo(0.3);
  });

  it("lights the chain's links and dims the rest", () => {
    const selected = toCosmos(toGraphology(sampleView()), new Set(), "c1");

    expect(selected.linkColors.length).toBe(selected.linkCount * 4);
    // Edge order is root-c1, root-c2, c1-leaf.
    expect(alphaAt(selected.linkColors, 0)).toBe(1);
    expect(alphaAt(selected.linkColors, 1)).toBeCloseTo(0.03);
    expect(alphaAt(selected.linkColors, 2)).toBe(1);
  });

  it("background-clear projection restores neutral point and link colors", () => {
    const neutral = toCosmos(toGraphology(sampleView()), new Set(), null, DARK);

    for (let index = 0; index < neutral.total; index += 1) {
      const enriched = neutral.indexToId[index] === "root";
      expect(alphaAt(neutral.pointColors, index)).toBeCloseTo(
        enriched ? 1 : 0.55,
      );
    }
    for (let index = 0; index < neutral.linkCount; index += 1) {
      expect(alphaAt(neutral.linkColors, index)).toBeCloseTo(0.3);
    }
    // Grey lines read heavier on a light canvas, so they rest fainter there.
    const light = toCosmos(toGraphology(sampleView()), new Set(), null, LIGHT);
    for (let index = 0; index < light.linkCount; index += 1) {
      expect(alphaAt(light.linkColors, index)).toBeCloseTo(0.16);
    }
  });

  it("lets hidden state win over selection and refuses hidden focus", () => {
    const hiddenSelection = toCosmos(
      toGraphology(sampleView()),
      new Set(["c1"]),
      "c1",
      DARK,
    );
    const c1 = pointIndex(hiddenSelection, "c1");
    const c2 = pointIndex(hiddenSelection, "c2");

    expect(hiddenSelection.pointSizes[c1]).toBe(0);
    expect(alphaAt(hiddenSelection.pointColors, c1)).toBe(0);
    expect(alphaAt(hiddenSelection.pointColors, c2)).toBeCloseTo(0.55);
    expect(visiblePointIndex(hiddenSelection, "c1")).toBeUndefined();
    expect(visiblePointIndex(hiddenSelection, "c2")).toBe(c2);
    expect(hiddenSelection.linkColors.length).toBe(
      hiddenSelection.linkCount * 4,
    );
    expect(alphaAt(hiddenSelection.linkColors, 0)).toBeCloseTo(0.3);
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

describe("toCosmos lights the whole chain of a selection", () => {
  // A uses B, B uses C, D uses A; E stands alone.
  const chainView = (strays: number) =>
    view(
      [
        node("A"),
        node("B"),
        node("C"),
        node("D"),
        node("E"),
        ...Array.from({ length: strays }, (_, i) => node(`s${i}`)),
      ],
      [
        edge("A", "B", "depends_on"),
        edge("B", "C", "depends_on"),
        edge("D", "A", "depends_on"),
      ],
    );

  it("lights A, C and D's path from B, and dims E", () => {
    const input = toCosmos(toGraphology(chainView(0)), new Set(), "B", LIGHT);
    const lit = ["A", "B", "C", "D"].map((id) => pointIndex(input, id));
    const e = pointIndex(input, "E");
    for (const i of lit) {
      expect(alphaAt(input.pointColors, i)).toBe(1);
      expect(input.lit?.[i]).toBe(1);
    }
    expect(input.lit?.[e]).toBe(0);
    expect(alphaAt(input.pointColors, e)).toBeCloseTo(0.3);
  });

  it("dims what is off the chain to 0.1 in a large graph", () => {
    const input = toCosmos(toGraphology(chainView(1000)), new Set(), "B");
    expect(alphaAt(input.pointColors, pointIndex(input, "E"))).toBeCloseTo(0.1);
  });

  it("draws lit links in the theme's primary at width 3.5, the rest at 1", () => {
    const input = toCosmos(toGraphology(chainView(0)), new Set(), "B", DARK);
    expect(input.linkWidths.length).toBe(input.linkCount);
    for (let l = 0; l < input.linkCount; l += 1) {
      expect(input.linkWidths[l]).toBe(3.5);
      expect(Array.from(input.linkColors.slice(l * 4, l * 4 + 4))).toEqual(
        [...DARK.primary.slice(0, 3), 1].map((c) => expect.closeTo(c)),
      );
    }
    const neutral = toCosmos(toGraphology(chainView(0)), new Set(), null, DARK);
    expect(Array.from(neutral.linkWidths)).toEqual([1, 1, 1]);
    expect(neutral.lit).toBeNull();
  });

  it("draws lit points 1.3 times their resting size and the focus in primary", () => {
    const graph = toGraphology(chainView(0));
    const neutral = toCosmos(graph, new Set(), null, LIGHT);
    const input = toCosmos(graph, new Set(), "B", LIGHT);
    const a = pointIndex(input, "A");
    const b = pointIndex(input, "B");
    const e = pointIndex(input, "E");
    expect(input.pointSizes[a]).toBeCloseTo(neutral.pointSizes[a] * 1.3);
    expect(input.pointSizes[e]).toBe(neutral.pointSizes[e]);
    expect(Array.from(input.pointColors.slice(b * 4, b * 4 + 4))).toEqual(
      LIGHT.primary.map((c) => expect.closeTo(c)),
    );
  });

  it("walks through a folded node: what lies past it stays lit, its edges drop", () => {
    // A is hidden and nothing contains it, so nothing stands in for it.
    const input = toCosmos(toGraphology(chainView(0)), new Set(["A"]), "B");
    expect(input.lit?.[pointIndex(input, "A")]).toBe(0);
    expect(input.lit?.[pointIndex(input, "D")]).toBe(1);
    expect(input.lit?.[pointIndex(input, "C")]).toBe(1);
    expect(input.linkCount).toBe(1);
  });

  // B uses X, X uses C; the folded container K holds X; E stands alone.
  const foldedChain = () =>
    toGraphology(
      view(
        [
          node("B"),
          node("K", { hasChildren: true }),
          node("X"),
          node("C"),
          node("E"),
        ],
        [
          edge("B", "X", "depends_on"),
          edge("X", "C", "depends_on"),
          edge("K", "X"),
        ],
      ),
    );

  it("lights the folded container that stands for a hidden chain member, and what lies past it", () => {
    const input = toCosmos(foldedChain(), new Set(["X"]), "B");
    expect(input.lit?.[pointIndex(input, "K")]).toBe(1);
    expect(input.lit?.[pointIndex(input, "C")]).toBe(1);
    expect(input.lit?.[pointIndex(input, "X")]).toBe(0);
    expect(input.lit?.[pointIndex(input, "E")]).toBe(0);
  });

  it("keeps that container drawn under a pin", () => {
    const input = toCosmos(
      foldedChain(),
      new Set(["X"]),
      "B",
      FALLBACK_GRAPH_COLORS,
      true,
    );
    expect(visiblePointIndex(input, "K")).toBe(pointIndex(input, "K"));
    expect(visiblePointIndex(input, "C")).toBe(pointIndex(input, "C"));
    expect(visiblePointIndex(input, "E")).toBeUndefined();
    expect(input.pinnedOutCount).toBe(1);
  });

  /** Each emitted link as `source>target`, with the folded nodes behind each end. */
  const linkRows = (input: CosmosInput) =>
    Array.from({ length: input.linkCount }, (_, l) => {
      const end = (k: 0 | 1) => {
        const folded = input.linkFoldedEnds.get(l)?.[k] ?? [];
        return folded.length === 0
          ? ""
          : `(${folded.map((i) => input.indexToId[i]).join(",")})`;
      };
      return `${input.indexToId[input.links[l * 2]]}${end(0)}>${input.indexToId[input.links[l * 2 + 1]]}${end(1)}`;
    }).sort();

  it("under a pin, joins the container that stands for a folded node to each lit neighbour of it", () => {
    const input = toCosmos(
      foldedChain(),
      new Set(["X"]),
      "B",
      FALLBACK_GRAPH_COLORS,
      true,
    );
    expect(linkRows(input)).toEqual(["B>K(X)", "K(X)>C"]);
    for (let l = 0; l < input.linkCount; l += 1) {
      expect(input.linkWidths[l]).toBe(3.5);
      expect(input.linkColors[l * 4 + 3]).toBe(1);
    }
    for (const l of input.linkFoldedEnds.keys())
      expect(l).toBeLessThan(input.linkCount);
  });

  it("lists each of 20,000 folded members behind one pair once, repeated edges too", () => {
    // B uses X0..X19999, all inside the folded K: one drawn pair B>K carries
    // every one of them. A second B>X edge per member must not list it twice.
    const n = 20_000;
    const xs = Array.from({ length: n }, (_, i) => `X${i}`);
    const project = (repeat: boolean) =>
      toCosmos(
        toGraphology(
          view(
            [
              node("B"),
              node("K", { hasChildren: true }),
              ...xs.map((x) => node(x)),
            ],
            [
              ...xs.map((x) => edge("B", x, "depends_on")),
              ...(repeat ? xs.map((x) => edge("B", x, "depends_on")) : []),
              ...xs.map((x) => edge("K", x)),
            ],
          ),
        ),
        new Set(xs),
        "B",
        FALLBACK_GRAPH_COLORS,
        true,
      );
    const once = project(false);
    expect(once.linkCount).toBe(1);
    const members = once.linkFoldedEnds.get(0)?.flat() ?? [];
    expect(members).toHaveLength(n);
    expect(new Set(members).size).toBe(n);
    const repeated = project(true);
    expect(repeated.linkCount).toBe(1);
    expect(repeated.linkFoldedEnds.get(0)?.flat()).toEqual(members);
  });

  it("draws one stand-in link per pair, carrying every folded node it stands for", () => {
    // B uses X and Y, both inside the folded K.
    const graph = toGraphology(
      view(
        [node("B"), node("K", { hasChildren: true }), node("X"), node("Y")],
        [
          edge("B", "X", "depends_on"),
          edge("B", "Y", "depends_on"),
          edge("K", "X"),
          edge("K", "Y"),
        ],
      ),
    );
    const input = toCosmos(
      graph,
      new Set(["X", "Y"]),
      "B",
      FALLBACK_GRAPH_COLORS,
      true,
    );
    expect(linkRows(input)).toEqual(["B>K(X,Y)"]);
    expect([...foldedLeads(input, "B")].sort()).toEqual(["X", "Y"]);
    expect(
      stepItems(
        graph,
        "B",
        "down",
        (id) => id === "K" || foldedLeads(input, "B").has(id),
      ).map((s) => s.id),
    ).toEqual(["X", "Y"]);
  });

  it("puts the folded node on the real link when a lit link already joins the pair", () => {
    // B uses K and X; K holds X and X is folded, so B>K is drawn already.
    const graph = toGraphology(
      view(
        [node("B"), node("K", { hasChildren: true }), node("X")],
        [
          edge("B", "K", "depends_on"),
          edge("B", "X", "depends_on"),
          edge("K", "X"),
        ],
      ),
    );
    const input = toCosmos(
      graph,
      new Set(["X"]),
      "B",
      FALLBACK_GRAPH_COLORS,
      true,
    );
    expect(linkRows(input)).toEqual(["B>K(X)"]);
    expect([...foldedLeads(input, "B")]).toEqual(["X"]);
  });

  it("draws no stand-in link without a pin", () => {
    const input = toCosmos(foldedChain(), new Set(["X"]), "B");
    expect(linkRows(input)).toEqual([]);
  });

  it("leads a step to the folded node through its stand-in links", () => {
    const input = toCosmos(
      foldedChain(),
      new Set(["X"]),
      "B",
      FALLBACK_GRAPH_COLORS,
      true,
    );
    expect([...foldedLeads(input, "B")]).toEqual(["X"]);
    expect([...foldedLeads(input, "C")]).toEqual(["X"]);
    expect([...foldedLeads(input, "K")]).toEqual(["X"]);
    expect([...foldedLeads(input, "E")]).toEqual([]);
  });
});

describe("the name a node is shown by", () => {
  it("falls back to the node's id when its name is blank", () => {
    expect(nodeName("", "local/m@main/src/a.rs/zeta")).toBe("a.rs/zeta");
    expect(nodeName("  ", "zeta")).toBe("zeta");
    expect(nodeName("alpha", "x/y/alpha")).toBe("alpha");
  });

  it("is what a label reads on the canvas", () => {
    const input = toCosmos(
      toGraphology(view([{ ...node("p/q/zeta"), name: "" }], [])),
    );
    expect(input.pointLabels[0]).toBe("q/zeta");
  });

  it("names every row of the next steps and sorts them by it", () => {
    // A uses a node whose name is blank, and `beta`.
    const graph = toGraphology(
      view(
        [node("A"), { ...node("zz/zeta"), name: "" }, node("beta")],
        [edge("A", "zz/zeta", "depends_on"), edge("A", "beta", "depends_on")],
      ),
    );
    const rows = stepItems(graph, "A", "down", () => true);
    expect(rows.map((r) => r.name)).toEqual(["beta", "zz/zeta"]);
    expect(rows.map((r) => r.id)).toEqual(["beta", "zz/zeta"]);
    expect(stepItems(graph, "A", "down", (id) => id === "beta")).toHaveLength(
      1,
    );
  });
});

describe("the legend on the phone", () => {
  it("hides while the info sheet is open over it, and shows again once it closes", () => {
    expect(legendClassName(true).split(" ")).toContain("hidden");
    expect(legendClassName(false).split(" ")).not.toContain("hidden");
    expect(legendClassName(false)).not.toMatch(/hidden/);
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
      setLinkWidths: vi.fn(),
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
    expect(cosmos.setLinkWidths).toHaveBeenCalledExactlyOnceWith(
      input.linkWidths,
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
    // Deterministic (no RNG): index 0 sits on the +x axis from the centre.
    const centre = SPACE_SIZE / 2;
    expect(a.pointPositions[0]).toBeGreaterThan(centre);
    expect(a.pointPositions[1]).toBeCloseTo(centre, 6);
  });

  it("(c1) seeds land in the simulation space, not at its corner", () => {
    // A unit-scale seed puts every point within ~1.5 units of the space ORIGIN,
    // where gravity toward the space centre throws the graph off camera the
    // moment the layout runs.
    const graph = toGraphology(
      view(
        Array.from({ length: 200 }, (_, i) => node(`n${i}`)),
        [],
      ),
    );
    const { pointPositions } = toCosmos(graph);
    const centre = SPACE_SIZE / 2;
    for (let i = 0; i < pointPositions.length; i += 2) {
      const dx = pointPositions[i] - centre;
      const dy = pointPositions[i + 1] - centre;
      expect(Math.hypot(dx, dy)).toBeLessThan(SPACE_SIZE / 2);
    }
    const meanX =
      pointPositions.filter((_, i) => i % 2 === 0).reduce((a, b) => a + b, 0) /
      200;
    // Centred on the space, not on its origin corner: well inside 1% of the
    // edge, where the corner seed sat ~50% away.
    expect(Math.abs(meanX - centre)).toBeLessThan(SPACE_SIZE / 100);
  });

  it("(c2) consecutive indices never share a ray — the spoke falsifier", () => {
    // THE measured defect: an index-proportional angle puts consecutive array
    // indices on one ray, so the render shows insertion order as radial spokes.
    // Any seed whose angle is a function of i/total reproduces it and fails
    // here; the golden-angle turn does not.
    const graph = toGraphology(
      view(
        Array.from({ length: 600 }, (_, i) => node(`n${i}`)),
        [],
      ),
    );
    const { pointPositions } = toCosmos(graph);
    const centre = SPACE_SIZE / 2;
    const angle = (i: number): number =>
      Math.atan2(
        pointPositions[i * 2 + 1] - centre,
        pointPositions[i * 2] - centre,
      );

    let minGap = Number.POSITIVE_INFINITY;
    for (let i = 1; i < 600; i += 1) {
      const raw = Math.abs(angle(i) - angle(i - 1)) % (Math.PI * 2);
      minGap = Math.min(minGap, Math.min(raw, Math.PI * 2 - raw));
    }
    // The old ring seed's gap was 2*pi/600 ≈ 0.010 rad; the golden angle is
    // ~2.40 rad and never decays with node count.
    expect(minGap).toBeGreaterThan(1);
  });

  it("(c3) colour distinguishes kinds and the legend states every one", () => {
    const graph = toGraphology(
      view(
        [
          { ...node("f"), kind: "code.function_item" },
          { ...node("m"), kind: "code.module_item" },
          { ...node("m2"), kind: "code.module_item" },
        ],
        [],
      ),
    );
    const { pointColors, legend } = toCosmos(graph, new Set(), null, DARK);
    const rgb = (i: number): string =>
      Array.from(pointColors.slice(i * 4, i * 4 + 3)).join();

    expect(rgb(0)).not.toBe(rgb(1));
    expect(rgb(1)).toBe(rgb(2));
    expect(legend.map((e) => [e.kind, e.count])).toEqual([
      ["code.module_item", 2],
      ["code.function_item", 1],
    ]);
    // Legend swatch and canvas point read ONE palette, so a key can never name
    // a colour the canvas does not draw.
    expect(legend[0].color).toBe(DARK.hue.blue);
    expect(legend[1].color).toBe(DARK.hue.magenta);
  });

  it("(c3t) every colour comes from the theme it is given", () => {
    const graph = toGraphology(
      view(
        [
          { ...node("m", { enriched: true }), kind: "code.module_item" },
          { ...node("m2", { enriched: true }), kind: "code.module_item" },
          { ...node("f", { enriched: true }), kind: "code.function_item" },
        ],
        [edge("m", "m2"), edge("m2", "f")],
      ),
    );
    const neutral = toCosmos(graph, new Set(), null, LIGHT);
    const rgbaAt = (colors: Float32Array, i: number): number[] =>
      Array.from(colors.slice(i * 4, i * 4 + 4));
    const near = (rgba: readonly number[]) =>
      rgba.map((c) => expect.closeTo(c, 5));

    // The commonest kind takes the first hue.
    expect(rgbaAt(neutral.pointColors, 0)).toEqual(near(LIGHT.hueRgba.blue));
    expect(rgbaAt(neutral.pointColors, 2)).toEqual(near(LIGHT.hueRgba.magenta));
    // Links rest in the theme's muted colour, faint on a light canvas.
    expect(rgbaAt(neutral.linkColors, 0)).toEqual(
      near([...LIGHT.muted.slice(0, 3), 0.16]),
    );
    // The key shows the same colours the canvas draws.
    expect(neutral.legend.map((e) => e.color)).toEqual([
      LIGHT.hue.blue,
      LIGHT.hue.magenta,
    ]);

    const selected = toCosmos(graph, new Set(), "m", LIGHT);
    expect(rgbaAt(selected.pointColors, 0)).toEqual(near(LIGHT.primary));
    expect(rgbaAt(selected.linkColors, 0).slice(0, 3)).toEqual(
      near(LIGHT.primary.slice(0, 3)),
    );
  });

  it("(c3') enrichment takes alpha, never a second hue", () => {
    const graph = toGraphology(
      view([node("cold"), node("warm", { enriched: true })], []),
    );
    const { pointColors } = toCosmos(graph);
    const rgb = (i: number): string =>
      Array.from(pointColors.slice(i * 4, i * 4 + 3)).join();

    expect(rgb(0)).toBe(rgb(1));
    expect(alphaAt(pointColors, 0)).toBeLessThan(alphaAt(pointColors, 1));
  });

  it("(c4) the named kinds take separable colours and the rest share one grey", () => {
    // A per-string HASH put three of this corpus's six commonest kinds on the
    // same green, and a 26-step hue walk separates nothing a reader can use.
    // The palette must SEPARATE what the legend names and be honest about
    // what it cannot.
    const counts = new Map(
      Array.from({ length: 26 }, (_, i) => [`code.kind_${i}`, 26 - i] as const),
    );
    const palette = kindPalette(counts);
    const fallback = HUES.map((h) => HUE_FALLBACK[h]);
    const named = [...counts.keys()]
      .slice(0, HUES.length)
      .map((kind) => palette.get(kind)?.css);
    expect(named).toEqual(fallback);
    expect(new Set(named).size).toBe(HUES.length);
    for (const kind of [...counts.keys()].slice(HUES.length)) {
      expect(palette.get(kind)?.css).toBe(OTHER_KIND_COLOR);
    }
    expect(fallback).not.toContain(OTHER_KIND_COLOR);
  });

  it("(c5) the projection carries a name and a degree per point", () => {
    const input = toCosmos(toGraphology(sampleView()));
    expect(input.pointLabels).toEqual(["root", "c1", "c2", "leaf"]);
    expect([...input.pointDegrees]).toEqual([2, 2, 1, 1]);
  });

  it("(c5) a path name projects as what it will READ, not as the raw path", () => {
    const paths = [
      "./app/src-tauri/src/modules/pty/scripts/profile.ps1",
      "./app/src-tauri/src/modules/pty/scripts/init.fish",
      "./app/src-tauri/src/modules/pty/scripts/zshrc.zsh",
    ];
    const input = toCosmos(
      toGraphology(
        view(
          paths.map((p) => node(p)),
          [],
        ),
      ),
    );
    expect([...input.pointLabels]).toEqual([
      "scripts/profile.ps1",
      "scripts/init.fish",
      "scripts/zshrc.zsh",
    ]);
    // The point of the rule: three siblings are three DIFFERENT strings, so
    // the pick's no-repeat clause keeps all three rather than reading as one.
    expect(new Set(input.pointLabels).size).toBe(3);
  });

  it("handles an empty graph without dropping the invariant", () => {
    const c = toCosmos(toGraphology(view([], [])));
    expect(c.total).toBe(0);
    expect(c.visibleCount).toBe(0);
    expect(c.pointPositions.length).toBe(0);
    expect(c.links.length).toBe(0);
  });
});

describe("label pick rule", () => {
  it("ranks the whole graph once, with ties in point order", () => {
    expect([...rankedPointIndices(new Int32Array([2, 8, 0, 8, 1]))]).toEqual([
      1, 3, 0, 4, 2,
    ]);
  });
  /** Sites on one row, far enough apart that only the budget can cull them. */
  function row(count: number, pinnedIndex = -1): LabelSiteFixture[] {
    return Array.from({ length: count }, (_, i) => ({
      index: i,
      degree: count - i,
      text: `name-${i}`,
      x: i * (LABEL_GAP_X + 10),
      y: 0,
      pinned: i === pinnedIndex,
    }));
  }
  type LabelSiteFixture = Parameters<typeof pickLabelSites>[0][number];

  it("keeps the most-connected sites, bounded by the budget", () => {
    const kept = pickLabelSites(row(LABEL_BUDGET + 8));
    expect(kept.length).toBe(LABEL_BUDGET);
    expect(kept.map((s) => s.index)).toEqual(
      Array.from({ length: LABEL_BUDGET }, (_, i) => i),
    );
  });

  it("drops a site that would overlap one already placed", () => {
    const kept = pickLabelSites([
      { index: 0, degree: 9, text: "a", x: 100, y: 100, pinned: false },
      {
        index: 1,
        degree: 8,
        text: "b",
        x: 100 + LABEL_GAP_X - 1,
        y: 100,
        pinned: false,
      },
      {
        index: 2,
        degree: 7,
        text: "c",
        x: 100 + LABEL_GAP_X + 1,
        y: 100,
        pinned: false,
      },
    ]);
    expect(kept.map((s) => s.index)).toEqual([0, 2]);
  });

  it("never writes the same name twice", () => {
    // Measured: every crate's `tests` module is a hub, so rank alone spent half
    // the budget repeating one word.
    const kept = pickLabelSites(
      Array.from({ length: 6 }, (_, i) => ({
        index: i,
        degree: 6 - i,
        text: i < 4 ? "tests" : `other-${i}`,
        x: i * (LABEL_GAP_X + 10),
        y: 0,
        pinned: false,
      })),
    );
    expect(kept.map((s) => s.text)).toEqual(["tests", "other-4", "other-5"]);
  });

  it("gives a long name the room it actually reads, not a fixed gap", () => {
    // Measured: two ~28-char labels sat 135px apart and overlapped on screen,
    // because a gap sized for a short name says nothing about a long one.
    const long = "modules/a-long-file-name.rs";
    const kept = pickLabelSites([
      { index: 0, degree: 9, text: long, x: 400, y: 100, pinned: false },
      {
        index: 1,
        degree: 8,
        text: long.replace("a-long", "b-long"),
        x: 400 + LABEL_GAP_X + 30,
        y: 100,
        pinned: false,
      },
    ]);
    expect(kept.map((s) => s.index)).toEqual([0]);
  });

  it("a pinned site is named past the budget, a collision and a repeat", () => {
    const crowd = row(LABEL_BUDGET + 4);
    const pinned = {
      index: 999,
      degree: 0,
      text: crowd[0].text,
      x: crowd[0].x,
      y: crowd[0].y,
      pinned: true,
    };
    const kept = pickLabelSites([...crowd, pinned]);
    expect(kept.map((s) => s.index)).toContain(999);
    // Pinned is placed FIRST, so the hub it sits on is the one that yields.
    expect(kept[0].index).toBe(999);
    expect(kept.map((s) => s.index)).not.toContain(0);
  });
});

describe("what a label reads", () => {
  /** A file node: its name IS its path, and its id is that path below the artifact. */
  const file = (path: string): [string, string] => [path, `hylla@main/${path}`];
  /** A declaration: ingest escapes '/' and '%' inside its name segment. */
  const decl = (parent: string, name: string): [string, string] => [
    name,
    `hylla@main/${parent}/${name.replace(/%/g, "%25").replace(/\//g, "%2F")}`,
  ];

  it("keeps the two segments that identify a node, not the shared head", () => {
    expect(labelText(...file("./app/src/modules/settings/store.ts"))).toBe(
      "settings/store.ts",
    );
    expect(
      labelText(...file("./crates/hylla-fe-api/src/bin/devserver.rs")),
    ).toBe("bin/devserver.rs");
  });

  it("leaves a name with no path separator alone", () => {
    expect(labelText(...decl("lib.rs", "LibsqlStorage"))).toBe("LibsqlStorage");
    expect(labelText(...decl("Cargo.lock", "libc 0.2.186"))).toBe(
      "libc 0.2.186",
    );
  });

  it("keeps short paths whole rather than padding them out", () => {
    expect(labelText(...file("./LICENSE"))).toBe("LICENSE");
    expect(labelText(...file("./app/LICENSE"))).toBe("app/LICENSE");
  });

  it("cuts a long PATH from the front, where the shared head is", () => {
    const long = "./a/verylongdirectoryname-goes-here/and-a-long-file-name.rs";
    const text = labelText(...file(long));
    expect(text.length).toBe(LABEL_MAX_CHARS);
    expect(text.startsWith("…")).toBe(true);
    // The tail is what names the node, so the tail is what survives.
    expect(text.endsWith("and-a-long-file-name.rs")).toBe(true);
  });

  it("cuts a long SYMBOL from the end, where its own head names it", () => {
    const text = labelText(
      ...decl("lib.rs", "test_a_violation_is_present_after_a_closed_scope"),
    );
    expect(text.length).toBe(LABEL_MAX_CHARS);
    expect(text.startsWith("test_a_violation_is_present")).toBe(true);
    expect(text.endsWith("…")).toBe(true);
  });

  it("never returns empty for a name that is only separators", () => {
    expect(labelText(...file("/"))).toBe("/");
    expect(labelText(...file("./"))).toBe("./");
  });

  it("reads a declared name holding '/' as written, never as a path", () => {
    for (const name of [
      "a/b",
      "a/b=",
      "Box<4 / 2>",
      "'/'",
      "'//'",
      "['a/b']",
      '"pkg/sub"',
    ]) {
      expect(labelText(...decl("src/frac.ts/num/Frac", name))).toBe(name);
    }
  });

  it("projects a slash-holding name onto the canvas unchanged", () => {
    const names = ["a/b", "'//'", '"pkg/sub"'];
    const input = toCosmos(
      toGraphology(
        view(
          names.map((name) => {
            const [label, id] = decl("src/frac.ts/num", name);
            return { ...node(id), name: label };
          }),
          [],
        ),
      ),
    );
    expect([...input.pointLabels]).toEqual(names);
  });
});

describe("toCosmos pin shows only the chain", () => {
  // A uses B, B uses C, D uses A, and D uses C across the chain; E stands alone.
  const pinView = view(
    ["A", "B", "C", "D", "E"].map((id) => node(id)),
    [
      edge("A", "B", "depends_on"),
      edge("B", "C", "depends_on"),
      edge("D", "A", "depends_on"),
      edge("D", "C", "depends_on"),
    ],
  );

  it("leaves only chain points with a size above 0", () => {
    const input = toCosmos(toGraphology(pinView), new Set(), "B", LIGHT, true);
    for (const id of ["A", "B", "C", "D"])
      expect(input.pointSizes[pointIndex(input, id)]).toBeGreaterThan(0);
    const e = pointIndex(input, "E");
    expect(input.pointSizes[e]).toBe(0);
    expect(alphaAt(input.pointColors, e)).toBe(0);
    expect(input.pinned).toBe(true);
    expect(input.pinnedOutCount).toBe(1);
    expect(input.hiddenCount).toBe(0);
    expect(input.visibleCount).toBe(4);
    expect(input.total).toBe(5);
  });

  it("emits only the chain's links, never one across it", () => {
    const input = toCosmos(toGraphology(pinView), new Set(), "B", LIGHT, true);
    const pairs: string[] = [];
    for (let l = 0; l < input.linkCount; l += 1)
      pairs.push(
        `${input.indexToId[input.links[l * 2]]}>${input.indexToId[input.links[l * 2 + 1]]}`,
      );
    expect(pairs.sort()).toEqual(["A>B", "B>C", "D>A"]);
    expect(input.linkWidths.length).toBe(input.linkCount);
    expect(input.linkColors.length).toBe(input.linkCount * 4);
  });

  it("without a pin the same selection only dims", () => {
    const input = toCosmos(toGraphology(pinView), new Set(), "B", LIGHT, false);
    expect(input.pinned).toBe(false);
    expect(input.pinnedOutCount).toBe(0);
    expect(input.pointSizes[pointIndex(input, "E")]).toBeGreaterThan(0);
    expect(input.linkCount).toBe(4);
  });

  it("a pin with nothing visible selected filters nothing", () => {
    const input = toCosmos(
      toGraphology(pinView),
      new Set(["B"]),
      "B",
      LIGHT,
      true,
    );
    expect(input.pinned).toBe(false);
    expect(input.pinnedOutCount).toBe(0);
    expect(input.visibleCount).toBe(4);
  });
});

/** A small seeded generator (mulberry32), so a random graph is the same on
 * every run. */
function seeded(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * `hoverLinks` as one walk over every edge of the graph per call: the
 * reference the table-driven lookup must match exactly. The alphas and widths
 * are toCosmos's lit and off-chain values.
 */
function walkEveryEdge(
  graph: HyllaGraph,
  input: CosmosInput,
  id: string,
  colors: GraphColors,
): { linkColors: Float32Array; linkWidths: Float32Array } | null {
  if (input.lit !== null || input.pinned) return null;
  const at = visiblePointIndex(input, id);
  if (at === undefined) return null;
  const chainIndex = chainIndexOf(graph);
  const chain = walkChain(chainIndex, at);
  const [mr, mg, mb] = colors.muted;
  const [pr, pg, pb] = colors.primary;
  const linkColors = new Float32Array(input.linkCount * 4);
  const linkWidths = new Float32Array(input.linkCount);
  let link = 0;
  let edgeIndex = -1;
  let fits = true;
  graph.forEachEdge((_edge, _attrs, source, target) => {
    edgeIndex += 1;
    const s = input.idToIndex.get(source);
    const t = input.idToIndex.get(target);
    if (s === undefined || t === undefined) return;
    if (!(input.pointSizes[s] > 0) || !(input.pointSizes[t] > 0)) return;
    if (link >= input.linkCount) {
      fits = false;
      return;
    }
    const onChain = edgeLit(
      chain,
      chainIndex.edgeUpper[edgeIndex],
      chainIndex.edgeLower[edgeIndex],
    );
    const o = link * 4;
    linkColors[o] = onChain ? pr : mr;
    linkColors[o + 1] = onChain ? pg : mg;
    linkColors[o + 2] = onChain ? pb : mb;
    linkColors[o + 3] = onChain ? 1 : 0.03;
    linkWidths[link] = onChain ? 3.5 : 1;
    link += 1;
  });
  return fits && link === input.linkCount ? { linkColors, linkWidths } : null;
}

describe("hoverLinks lights a hovered node's chain as a selection does", () => {
  // A uses B, B uses C, D uses A, K contains X, B uses X, X uses C; E stands alone.
  const graph = () =>
    toGraphology(
      view(
        [
          node("A"),
          node("B"),
          node("C"),
          node("D"),
          node("E"),
          node("K", { hasChildren: true }),
          node("X"),
        ],
        [
          edge("A", "B", "depends_on"),
          edge("B", "C", "depends_on"),
          edge("D", "A", "depends_on"),
          edge("K", "X"),
          edge("B", "X", "depends_on"),
          edge("X", "C", "depends_on"),
        ],
      ),
    );

  it("gives each link the colour and width a selection of that node gives it", () => {
    const g = graph();
    const cases: [string, Set<string>, string][] = [
      ["nothing folded", new Set(), "B"],
      ["nothing folded, from a leaf", new Set(), "C"],
      ["nothing folded, a node alone", new Set(), "E"],
      ["X folded", new Set(["X"]), "B"],
      ["X folded, from its container", new Set(["X"]), "K"],
    ];
    for (const [name, hidden, id] of cases) {
      for (const colors of [LIGHT, DARK]) {
        const resting = toCosmos(g, hidden, null, colors);
        const selected = toCosmos(g, hidden, id, colors);
        const lit = hoverLinks(g, resting, id, colors);
        expect(lit, name).not.toBeNull();
        expect(Array.from(lit?.linkColors ?? []), name).toEqual(
          Array.from(selected.linkColors),
        );
        expect(Array.from(lit?.linkWidths ?? []), name).toEqual(
          Array.from(selected.linkWidths),
        );
      }
    }
  });

  it("gives what a walk over every edge gives, link for link", () => {
    // A tree by `contains` plus random `depends_on` edges, from a fixed seed.
    const rand = seeded(20261203);
    const nodes: GraphNode[] = [];
    const edges: GraphViewEdge[] = [];
    const n = 3000;
    for (let i = 0; i < n; i += 1)
      nodes.push(node(`n${i}`, { hasChildren: true }));
    for (let i = 1; i < n; i += 1)
      edges.push(edge(`n${Math.floor(rand() * i)}`, `n${i}`));
    while (edges.length < 2 * n) {
      const a = Math.floor(rand() * n);
      const b = Math.floor(rand() * n);
      if (a !== b) edges.push(edge(`n${a}`, `n${b}`, "depends_on"));
    }
    const big = toGraphology(view(nodes, edges));
    const bigHidden = new Set<string>();
    for (let i = 0; i < n; i += 1) if (rand() < 0.1) bigHidden.add(`n${i}`);
    const g = graph();
    const other = toGraphology(
      view([node("A"), node("B"), node("C")], [edge("A", "B"), edge("B", "C")]),
    );
    // The same nodes and edges as `g`, the edges in another order.
    const reordered = toGraphology(
      view(
        ["A", "B", "C", "D", "E", "K", "X"].map((id) =>
          node(id, { hasChildren: id === "K" }),
        ),
        [
          edge("K", "X"),
          edge("B", "X", "depends_on"),
          edge("X", "C", "depends_on"),
          edge("A", "B", "depends_on"),
          edge("B", "C", "depends_on"),
          edge("D", "A", "depends_on"),
        ],
      ),
    );
    const cases: [string, HyllaGraph, CosmosInput, string[]][] = [
      [
        "nothing folded",
        g,
        toCosmos(g, new Set(), null, LIGHT),
        ["A", "B", "C", "D", "E", "K", "X"],
      ],
      [
        "X folded: links to X are not drawn",
        g,
        toCosmos(g, new Set(["X"]), null, DARK),
        ["A", "B", "C", "K", "X"],
      ],
      [
        "K and X folded",
        g,
        toCosmos(g, new Set(["K", "X"]), null, LIGHT),
        ["A", "B", "K"],
      ],
      [
        "an input made by hand",
        g,
        { ...toCosmos(g, new Set(["X"]), null, LIGHT) },
        ["B", "K"],
      ],
      ["a selection is lit", g, toCosmos(g, new Set(), "A", LIGHT), ["B"]],
      [
        "a pin is held",
        g,
        toCosmos(g, new Set(), "A", LIGHT, true),
        ["A", "B"],
      ],
      [
        "the input of another graph",
        g,
        toCosmos(other, new Set(), null, LIGHT),
        ["A", "B"],
      ],
      [
        "a graph of the same size, its edges in another order",
        reordered,
        toCosmos(g, new Set(["X"]), null, LIGHT),
        ["A", "B", "D"],
      ],
      [
        "a graph with an edge more",
        other,
        toCosmos(g, new Set(), null, LIGHT),
        ["A", "B"],
      ],
      [
        "a big graph, nothing folded",
        big,
        toCosmos(big, new Set(), null, LIGHT),
        ["n0", "n7", "n1500", "n2999"],
      ],
      [
        "a big graph, some folded",
        big,
        toCosmos(big, bigHidden, null, DARK),
        [...nodes.slice(0, 40).map((x) => x.id), "n2999"],
      ],
    ];
    for (const [name, on, input, ids] of cases) {
      for (const colors of [LIGHT, DARK]) {
        for (const id of ids) {
          const want = walkEveryEdge(on, input, id, colors);
          const got = hoverLinks(on, input, id, colors);
          expect(got === null, `${name}, ${id}`).toBe(want === null);
          if (got === null || want === null) continue;
          expect(Array.from(got.linkColors), `${name}, ${id}`).toEqual(
            Array.from(want.linkColors),
          );
          expect(Array.from(got.linkWidths), `${name}, ${id}`).toEqual(
            Array.from(want.linkWidths),
          );
        }
      }
    }
  });

  it("carries nothing of one hover into the next, on one input or two", () => {
    const rand = seeded(20261204);
    const make = (n: number) => {
      const nodes: GraphNode[] = [];
      const edges: GraphViewEdge[] = [];
      for (let i = 0; i < n; i += 1)
        nodes.push(node(`n${i}`, { hasChildren: true }));
      for (let i = 1; i < n; i += 1)
        edges.push(edge(`n${Math.floor(rand() * i)}`, `n${i}`));
      // Few uses, so each node's chain is its own and not the whole graph.
      while (edges.length < n + n / 10) {
        const a = Math.floor(rand() * n);
        const b = Math.floor(rand() * n);
        if (a !== b) edges.push(edge(`n${a}`, `n${b}`, "depends_on"));
      }
      return toGraphology(view(nodes, edges));
    };
    const first = make(2000);
    const second = make(1500);
    const firstInput = toCosmos(first, new Set(), null, LIGHT);
    const secondInput = toCosmos(second, new Set(), null, DARK);
    const steps: [string, HyllaGraph, CosmosInput, string, GraphColors][] = [
      ["first, a root", first, firstInput, "n0", LIGHT],
      ["first, a leaf right after", first, firstInput, "n1999", LIGHT],
      ["second, between", second, secondInput, "n7", DARK],
      ["first again, another theme", first, firstInput, "n1000", DARK],
      ["first, the same node twice", first, firstInput, "n1000", DARK],
      ["second, a leaf", second, secondInput, "n1499", LIGHT],
      ["first, a root again", first, firstInput, "n0", LIGHT],
    ];
    // The arrays a hover handed out, as they were then: the next hover over
    // the same input must not write them, since cosmos still holds them.
    let handed: {
      name: string;
      got: { linkColors: Float32Array; linkWidths: Float32Array };
      colors: number[];
      widths: number[];
    } | null = null;
    const litCounts: number[] = [];
    for (const [name, on, input, id, colors] of steps) {
      const want = walkEveryEdge(on, input, id, colors);
      const got = hoverLinks(on, input, id, colors);
      expect(got, name).not.toBeNull();
      expect(want, name).not.toBeNull();
      if (got === null || want === null) continue;
      expect(Array.from(got.linkColors), name).toEqual(
        Array.from(want.linkColors),
      );
      expect(Array.from(got.linkWidths), name).toEqual(
        Array.from(want.linkWidths),
      );
      if (handed !== null) {
        expect(Array.from(handed.got.linkColors), handed.name).toEqual(
          handed.colors,
        );
        expect(Array.from(handed.got.linkWidths), handed.name).toEqual(
          handed.widths,
        );
      }
      litCounts.push(got.linkWidths.filter((w) => w > 1).length);
      handed = {
        name,
        got,
        colors: Array.from(got.linkColors),
        widths: Array.from(got.linkWidths),
      };
    }
    // Hovers in a row light different chains, so a leak would show.
    expect(new Set(litCounts).size, String(litCounts)).toBeGreaterThan(3);
  });

  it("lights nothing over a selection, a pin, a folded node or an unknown one", () => {
    const g = graph();
    const cases: [string, CosmosInput, string][] = [
      ["a selection is lit", toCosmos(g, new Set(), "A", LIGHT), "B"],
      ["a pin is held", toCosmos(g, new Set(), "A", LIGHT, true), "B"],
      ["the node is folded", toCosmos(g, new Set(["X"]), null, LIGHT), "X"],
      ["the node is not drawn", toCosmos(g, new Set(), null, LIGHT), "gone"],
    ];
    for (const [name, input, id] of cases) {
      expect(hoverLinks(g, input, id, LIGHT), name).toBeNull();
    }
  });
});
