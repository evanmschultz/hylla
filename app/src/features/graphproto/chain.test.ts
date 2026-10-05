import { toGraphology } from "@/features/graph/toGraphology";
import type { GraphView } from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import {
  chainMembers,
  dependencyLevels,
  edgeLit,
  type Role,
  walkChain,
} from "./chain";

/** `[from, to]`: from relies on to. */
function graphOf(ids: string[], edges: [string, string][]) {
  const view: GraphView = {
    nodes: ids.map((id) => ({
      id,
      name: id,
      kind: "k",
      has_children: false,
      enriched: false,
    })),
    edges: edges.map(([from, to]) => ({
      from,
      to,
      edge_family: "depends_on",
      relation_kind: "calls",
    })),
    node_total: ids.length,
    edge_total: edges.length,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  };
  return toGraphology(view);
}

// a relies on b, b on c, c on d; e relies on b.
const line = () =>
  graphOf(
    ["a", "b", "c", "d", "e"],
    [
      ["a", "b"],
      ["b", "c"],
      ["c", "d"],
      ["e", "b"],
    ],
  );

describe("walkChain", () => {
  it("walks up through what a node relies on and down through what relies on it", () => {
    const chain = walkChain(line(), "b", "all");
    expect([...chain.up]).toEqual([
      ["c", 1],
      ["d", 2],
    ]);
    expect(new Map(chain.down)).toEqual(
      new Map([
        ["a", 1],
        ["e", 1],
      ]),
    );
  });

  it("stops at the asked depth", () => {
    expect([...walkChain(line(), "a", 1).up.keys()]).toEqual(["b"]);
    expect([...walkChain(line(), "a", 2).up.keys()]).toEqual(["b", "c"]);
    expect([...walkChain(line(), "a", "all").up.keys()]).toEqual([
      "b",
      "c",
      "d",
    ]);
  });

  it("ends on a cycle and never counts the focus as its own neighbour", () => {
    const g = graphOf(
      ["x", "y"],
      [
        ["x", "y"],
        ["y", "x"],
      ],
    );
    const chain = walkChain(g, "x", "all");
    expect([...chain.up.keys()]).toEqual(["y"]);
    expect([...chain.down.keys()]).toEqual(["y"]);
    expect(chainMembers(chain)).toEqual(new Set(["x", "y"]));
  });

  it("is empty for a node the graph does not hold", () => {
    const chain = walkChain(line(), "nope", "all");
    expect(chain.up.size + chain.down.size).toBe(0);
  });
});

describe("edgeLit", () => {
  /** The roles a chain gives, as GraphStage builds them. */
  function roles(focus: string, depth: 1 | 2 | "all", g = line()) {
    const chain = walkChain(g, focus, depth);
    const m = new Map<string, Role>();
    for (const id of chain.down.keys()) m.set(id, "down");
    for (const id of chain.up.keys()) m.set(id, "up");
    m.set(focus, "focus");
    return m;
  }

  it("lights every line the chain walks, both ways from the focus", () => {
    const m = roles("b", "all");
    // Up: b relies on c, c on d.
    expect(edgeLit("b", "c", m)).toBe(true);
    expect(edgeLit("c", "d", m)).toBe(true);
    // Down: a and e rely on b.
    expect(edgeLit("a", "b", m)).toBe(true);
    expect(edgeLit("e", "b", m)).toBe(true);
  });

  it("leaves dark a line with an end outside the chain", () => {
    // From a at one step only b is lit; b → c leaves the chain.
    const m = roles("a", 1);
    expect(edgeLit("a", "b", m)).toBe(true);
    expect(edgeLit("b", "c", m)).toBe(false);
    expect(edgeLit("e", "b", m)).toBe(false);
  });

  it("leaves dark a line between two lit nodes that is not the chain's way", () => {
    // c is up from b and a is down; a line between the sides, or from above
    // back into the focus, joins lit nodes but is no part of the chain.
    const m = roles("b", "all");
    expect(edgeLit("c", "a", m)).toBe(false);
    expect(edgeLit("a", "c", m)).toBe(false);
    expect(edgeLit("c", "b", m)).toBe(false);
    expect(edgeLit("b", "a", m)).toBe(false);
  });
});

describe("dependencyLevels", () => {
  it("puts what relies on nothing at 0 and each node one past the highest it relies on", () => {
    const levels = dependencyLevels(line());
    expect(Object.fromEntries(levels)).toEqual({
      d: 0,
      c: 1,
      b: 2,
      a: 3,
      e: 3,
    });
  });

  it("gives a cycle one shared level and keeps going above it", () => {
    const g = graphOf(
      ["base", "x", "y", "top"],
      [
        ["x", "base"],
        ["x", "y"],
        ["y", "x"],
        ["top", "y"],
      ],
    );
    const levels = dependencyLevels(g);
    expect(levels.get("base")).toBe(0);
    expect(levels.get("x")).toBe(1);
    expect(levels.get("y")).toBe(1);
    expect(levels.get("top")).toBe(2);
  });
});
