import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import {
  buildChainIndex,
  chainBuildTime,
  chainIndexOf,
  chainMembers,
  dependencyLevels,
  drawnChainMembers,
  edgeLit,
  oneEdgeAway,
  standIns,
  upperIsSource,
  walkChain,
} from "./chain";
import { toGraphology } from "./toGraphology";

function node(id: string): GraphNode {
  return {
    id,
    name: id,
    kind: "code.function_item",
    has_children: false,
    enriched: false,
  };
}

function edge(
  from: string,
  to: string,
  family: GraphViewEdge["edge_family"] = "depends_on",
): GraphViewEdge {
  return {
    from,
    to,
    edge_family: family,
    relation_kind: family === "depends_on" ? "calls" : null,
  };
}

function view(ids: string[], edges: GraphViewEdge[]): GraphView {
  return {
    nodes: ids.map(node),
    edges,
    node_total: ids.length,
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

/** The ids a chain lights, the focus included, sorted. */
function litIds(ids: readonly string[], lit: Uint8Array): string[] {
  return ids.filter((_, i) => lit[i] === 1).sort();
}

describe("which end of an edge is up", () => {
  it("puts the container, the dependent and the defined value up", () => {
    expect(upperIsSource("contains")).toBe(true);
    expect(upperIsSource("depends_on")).toBe(true);
    // `a defines_value_of b`: b's value comes from a, so b needs a.
    expect(upperIsSource("defines_value_of")).toBe(false);
  });
});

describe("walkChain", () => {
  // A uses B, B uses C, D uses A; E stands alone.
  const graph = toGraphology(
    view(
      ["A", "B", "C", "D", "E"],
      [edge("A", "B"), edge("B", "C"), edge("D", "A")],
    ),
  );
  const index = buildChainIndex(graph);
  const at = (id: string) => index.at.get(id) ?? -1;

  it("lights everything above and everything below the focus", () => {
    const chain = walkChain(index, at("B"));
    expect(litIds(index.ids, chainMembers(chain))).toEqual([
      "A",
      "B",
      "C",
      "D",
    ]);
    expect(chain.up[at("A")]).toBe(1);
    expect(chain.up[at("D")]).toBe(1);
    expect(chain.down[at("C")]).toBe(1);
    expect(chain.up[at("E")] | chain.down[at("E")]).toBe(0);
  });

  it("lights every edge of that chain", () => {
    const chain = walkChain(index, at("B"));
    for (let e = 0; e < index.edgeUpper.length; e += 1) {
      expect(edgeLit(chain, index.edgeUpper[e], index.edgeLower[e])).toBe(true);
    }
  });

  it("never goes up and then down", () => {
    const tree = buildChainIndex(
      toGraphology(
        view(
          ["root", "c1", "c2", "leaf"],
          [
            edge("root", "c1", "contains"),
            edge("root", "c2", "contains"),
            edge("c1", "leaf"),
          ],
        ),
      ),
    );
    const chain = walkChain(tree, tree.at.get("c1") ?? -1);
    expect(litIds(tree.ids, chainMembers(chain))).toEqual([
      "c1",
      "leaf",
      "root",
    ]);
  });

  it("follows all three families, each its own way up", () => {
    const mixed = buildChainIndex(
      toGraphology(
        view(
          ["file", "fn", "dep", "konst"],
          [
            edge("file", "fn", "contains"),
            edge("fn", "dep"),
            edge("fn", "konst", "defines_value_of"),
          ],
        ),
      ),
    );
    const chain = walkChain(mixed, mixed.at.get("fn") ?? -1);
    expect(chain.up[mixed.at.get("file") ?? -1]).toBe(1);
    expect(chain.up[mixed.at.get("konst") ?? -1]).toBe(1);
    expect(chain.down[mixed.at.get("dep") ?? -1]).toBe(1);
  });

  it("lights a cycle through the focus, but no edge from the lower side to the upper side", () => {
    // F uses X, Y uses F, and X uses Y: X is below F, Y above it.
    const loop = buildChainIndex(
      toGraphology(
        view(["F", "X", "Y"], [edge("F", "X"), edge("Y", "F"), edge("X", "Y")]),
      ),
    );
    const chain = walkChain(loop, loop.at.get("F") ?? -1);
    const lit = Array.from(loop.edgeUpper, (u, e) =>
      edgeLit(chain, u, loop.edgeLower[e]),
    );
    expect(lit).toEqual([true, true, true]);
    // On a cycle every node is both up and down, so the walk is still whole.
    expect(chain.up[loop.at.get("X") ?? -1]).toBe(1);
    expect(chain.down[loop.at.get("Y") ?? -1]).toBe(1);

    // Without the cycle, the cross edge X → Y lies off the chain.
    const cross = buildChainIndex(
      toGraphology(
        view(
          ["F", "X", "Y", "Z"],
          [edge("F", "X"), edge("Y", "F"), edge("Z", "Y"), edge("Z", "X")],
        ),
      ),
    );
    const crossChain = walkChain(cross, cross.at.get("F") ?? -1);
    const zx = 3;
    expect(edgeLit(crossChain, cross.edgeUpper[zx], cross.edgeLower[zx])).toBe(
      false,
    );
  });

  it("builds the index once per graph", () => {
    expect(chainIndexOf(graph)).toBe(chainIndexOf(graph));
  });
});

describe("drawnChainMembers", () => {
  // B uses X, X uses C; K contains X and is folded, so X is hidden.
  const folded = buildChainIndex(
    toGraphology(
      view(
        ["B", "K", "X", "C", "E"],
        [edge("B", "X"), edge("X", "C"), edge("K", "X", "contains")],
      ),
    ),
  );
  const at = (id: string) => folded.at.get(id) ?? -1;
  const hiddenX = new Uint8Array(folded.ids.length);
  hiddenX[at("X")] = 1;

  it("walks through a folded node and lights its container in its place", () => {
    const chain = walkChain(folded, at("B"));
    expect(
      litIds(folded.ids, drawnChainMembers(folded, chain, hiddenX)),
    ).toEqual(["B", "C", "K"]);
  });

  it("climbs past folded containers to the nearest drawn one", () => {
    // R contains M, M contains X; R is folded, so M and X are hidden.
    const deep = buildChainIndex(
      toGraphology(
        view(
          ["B", "R", "M", "X", "C"],
          [
            edge("B", "X"),
            edge("X", "C"),
            edge("R", "M", "contains"),
            edge("M", "X", "contains"),
          ],
        ),
      ),
    );
    const hidden = new Uint8Array(deep.ids.length);
    hidden[deep.at.get("M") ?? -1] = 1;
    hidden[deep.at.get("X") ?? -1] = 1;
    const chain = walkChain(deep, deep.at.get("B") ?? -1);
    expect(litIds(deep.ids, drawnChainMembers(deep, chain, hidden))).toEqual([
      "B",
      "C",
      "R",
    ]);
  });

  // X sits in K1 and in K2, and R holds K1. R is folded, so K1 and X are
  // hidden while K2 stays drawn.
  const twoHomes = buildChainIndex(
    toGraphology(
      view(
        ["B", "R", "K1", "K2", "X", "C"],
        [
          edge("B", "X"),
          edge("X", "C"),
          edge("R", "K1", "contains"),
          edge("K1", "X", "contains"),
          edge("K2", "X", "contains"),
        ],
      ),
    ),
  );
  const twoAt = (id: string) => twoHomes.at.get(id) ?? -1;
  const hiddenUnderR = new Uint8Array(twoHomes.ids.length);
  hiddenUnderR[twoAt("K1")] = 1;
  hiddenUnderR[twoAt("X")] = 1;

  it("keeps every container of a node, not only the first", () => {
    const onlyX = new Uint8Array(twoHomes.ids.length);
    onlyX[twoAt("X")] = 1;
    expect(
      standIns(
        twoHomes,
        onlyX,
      )(twoAt("X"))
        .map((i) => twoHomes.ids[i])
        .sort(),
    ).toEqual(["K1", "K2"]);
  });

  it("finds every stand-in in a containment cycle, whichever member is asked first", () => {
    // A and B contain each other (bad data); D contains A. Both are folded.
    const cycle = buildChainIndex(
      toGraphology(
        view(
          ["D", "A", "B"],
          [
            edge("A", "B", "contains"),
            edge("B", "A", "contains"),
            edge("D", "A", "contains"),
          ],
        ),
      ),
    );
    const hidden = new Uint8Array(3);
    hidden[cycle.at.get("A") ?? -1] = 1;
    hidden[cycle.at.get("B") ?? -1] = 1;
    for (const order of [
      ["A", "B"],
      ["B", "A"],
    ]) {
      const find = standIns(cycle, hidden);
      for (const id of order)
        expect(find(cycle.at.get(id) ?? -1).map((i) => cycle.ids[i])).toEqual([
          "D",
        ]);
    }
  });

  it("gives every node near a containment cycle its whole list, whichever is asked first", () => {
    // i is in A and in u; A is in v and in the drawn D; v is in A and in the
    // drawn E; u is in v. Every node but D and E is folded.
    const index = buildChainIndex(
      toGraphology(
        view(
          ["i", "A", "v", "u", "D", "E"],
          [
            edge("A", "i", "contains"),
            edge("u", "i", "contains"),
            edge("D", "A", "contains"),
            edge("v", "A", "contains"),
            edge("A", "v", "contains"),
            edge("E", "v", "contains"),
            edge("v", "u", "contains"),
          ],
        ),
      ),
    );
    const at = (id: string) => index.at.get(id) ?? -1;
    const hidden = new Uint8Array(index.ids.length);
    for (const id of ["i", "A", "v", "u"]) hidden[at(id)] = 1;
    for (const order of [
      ["i", "u"],
      ["u", "i"],
    ]) {
      const find = standIns(index, hidden);
      for (const id of order)
        expect(
          find(at(id))
            .map((k) => index.ids[k])
            .sort(),
        ).toEqual(["D", "E"]);
    }
  });

  it("matches a plain climb on 20,000 small random containment graphs with cycles", () => {
    let seed = 0x5eed;
    /** A seeded generator, so a failure is the same on every run. */
    const random = () => {
      seed = (seed + 0x6d2b79f5) | 0;
      let t = seed;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
    let mismatches = 0;
    for (let round = 0; round < 20_000; round += 1) {
      const n = 2 + Math.floor(random() * 6);
      const ids = Array.from({ length: n }, (_, k) => `n${k}`);
      const containers: number[][] = ids.map(() => []);
      const edges: GraphViewEdge[] = [];
      for (let a = 0; a < n; a += 1)
        for (let b = 0; b < n; b += 1)
          if (a !== b && random() < 0.3) {
            edges.push(edge(ids[a], ids[b], "contains"));
            containers[b].push(a);
          }
      const hiddenIds = ids.map(() => random() < 0.6);
      const index = buildChainIndex(toGraphology(view(ids, edges)));
      const hidden = new Uint8Array(n);
      ids.forEach((id, k) => {
        if (hiddenIds[k]) hidden[index.at.get(id) ?? -1] = 1;
      });
      /** The drawn containers reached up through folded ones, by a plain climb. */
      const climb = (start: number): string[] => {
        const seen = new Set([start]);
        const out = new Set<string>();
        const up = (v: number) => {
          for (const c of containers[v]) {
            if (!hiddenIds[c]) out.add(ids[c]);
            else if (!seen.has(c)) {
              seen.add(c);
              up(c);
            }
          }
        };
        up(start);
        return [...out].sort();
      };
      const find = standIns(index, hidden);
      const order = ids.map((_, k) => k).sort(() => random() - 0.5);
      for (const k of order) {
        const got = find(index.at.get(ids[k]) ?? -1)
          .map((p) => index.ids[p])
          .sort();
        if (got.join() !== climb(k).join()) mismatches += 1;
      }
    }
    expect(mismatches).toBe(0);
  });

  it("visits each node a bounded number of times under a folded root of 50,000", () => {
    const n = 50_000;
    // n0 contains n1, n1 contains n2, and so on; n0 is folded, so every other
    // node is hidden and n0 stands for all of them. Both node orders are
    // tried: the shallowest first, and the deepest first.
    for (const deepestFirst of [false, true]) {
      const ids = Array.from({ length: n }, (_, i) => `n${i}`);
      const edges = ids.slice(1).map((id, i) => edge(ids[i], id, "contains"));
      const index = buildChainIndex(
        toGraphology(view(deepestFirst ? [...ids].reverse() : ids, edges)),
      );
      const root = index.at.get("n0") ?? -1;
      const hidden = new Uint8Array(n).fill(1);
      hidden[root] = 0;
      const visits = new Uint32Array(n);
      const lit = drawnChainMembers(
        index,
        walkChain(index, root),
        hidden,
        (i) => {
          visits[i] += 1;
        },
      );
      expect(litIds(index.ids, lit)).toEqual(["n0"]);
      let total = 0;
      let most = 0;
      for (const v of visits) {
        total += v;
        most = Math.max(most, v);
      }
      expect(total).toBeGreaterThan(0);
      expect(most).toBeLessThanOrEqual(1);
      expect(total).toBeLessThanOrEqual(n);
    }
  });

  it("lights the nearest drawn container on each path up", () => {
    const chain = walkChain(twoHomes, twoAt("B"));
    expect(
      litIds(twoHomes.ids, drawnChainMembers(twoHomes, chain, hiddenUnderR)),
    ).toEqual(["B", "C", "K2", "R"]);
  });

  it("leaves the chain as walked when nothing is folded", () => {
    const chain = walkChain(folded, at("B"));
    const none = new Uint8Array(folded.ids.length);
    expect(drawnChainMembers(folded, chain, none)).toEqual(chainMembers(chain));
  });
});

describe("dependencyLevels", () => {
  it("puts what relies on nothing at 0 and a cycle on one level", () => {
    const index = buildChainIndex(
      toGraphology(
        view(
          ["A", "B", "C", "D"],
          [edge("A", "B"), edge("B", "A"), edge("B", "C"), edge("D", "A")],
        ),
      ),
    );
    const levels = dependencyLevels(index);
    const level = (id: string) => levels[index.at.get(id) ?? -1];
    expect(level("C")).toBe(0);
    expect(level("A")).toBe(1);
    expect(level("B")).toBe(1);
    expect(level("D")).toBe(2);
  });
});

describe("chain cost on a codebase-sized graph", () => {
  it("indexes 50,000 nodes and 150,000 edges and walks a chain", () => {
    const n = 50_000;
    const ids = Array.from({ length: n }, (_, i) => `n${i}`);
    const edges: GraphViewEdge[] = [];
    let seed = 7;
    const next = () => {
      seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
      return seed;
    };
    for (let i = 1; i < n; i += 1)
      edges.push(edge(ids[next() % i], ids[i], "contains"));
    while (edges.length < 150_000)
      edges.push(edge(ids[next() % n], ids[next() % n]));
    const graph = toGraphology(view(ids, edges));

    const t0 = performance.now();
    const index = buildChainIndex(graph);
    const t1 = performance.now();
    const chain = walkChain(index, index.at.get("n25000") ?? -1);
    const t2 = performance.now();
    const lit = chainMembers(chain).reduce((sum, v) => sum + v, 0);
    console.log(
      `chain cost: index ${(t1 - t0).toFixed(1)} ms, walk ${(t2 - t1).toFixed(1)} ms, ${lit} lit`,
    );
    expect(index.edgeUpper.length).toBe(150_000);
    expect(lit).toBeGreaterThan(1);
  });
});

describe("oneEdgeAway", () => {
  // P contains A; A uses B and C; V defines the value of A; A also contains C.
  const graph = toGraphology(
    view(
      ["P", "A", "B", "C", "V"],
      [
        edge("P", "A", "contains"),
        edge("A", "B"),
        edge("A", "C"),
        edge("A", "C", "contains"),
        edge("V", "A", "defines_value_of"),
      ],
    ),
  );
  const ids = (steps: { id: string }[]) => steps.map((s) => s.id).sort();

  it("goes up to the container and to what needs it", () => {
    expect(ids(oneEdgeAway(graph, "A", "up"))).toEqual(["P"]);
    // V defines A's value, so A needs V: V is below A, and A above V.
    expect(ids(oneEdgeAway(graph, "V", "up"))).toEqual(["A"]);
  });

  it("goes down to what it contains and what it uses", () => {
    expect(ids(oneEdgeAway(graph, "A", "down"))).toEqual(["B", "C", "V"]);
  });

  it("lists a node joined by two edges once, with both families", () => {
    const c = oneEdgeAway(graph, "A", "down").find((s) => s.id === "C");
    expect([...(c?.families ?? [])].sort()).toEqual(["contains", "depends_on"]);
  });

  it("finds nothing past the ends and for an unknown id", () => {
    expect(oneEdgeAway(graph, "P", "up")).toEqual([]);
    expect(oneEdgeAway(graph, "B", "down")).toEqual([]);
    expect(oneEdgeAway(graph, "nope", "up")).toEqual([]);
  });
});

describe("chainBuildTime", () => {
  it("builds in an idle callback where there is one, else after the layout settles", () => {
    const cases: [string, boolean, boolean, string][] = [
      ["idle callback, layout moving", true, false, "idle"],
      ["idle callback, layout settled", true, true, "idle"],
      ["no idle callback, layout moving", false, false, "after-settle"],
      ["no idle callback, layout settled", false, true, "now"],
    ];
    for (const [name, idle, settled, want] of cases) {
      expect(chainBuildTime(idle, settled), name).toBe(want);
    }
  });
});
