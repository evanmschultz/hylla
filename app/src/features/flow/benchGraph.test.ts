import { describe, expect, it } from "vitest";
import { benchGraph } from "./benchGraph";
import { parseBenchQuery } from "./FlowBench";
import { chainOf, flowAdjacency } from "./flowChain";
import { EdgeKind, levelLayout } from "./layout/levelLayout";

describe("benchGraph", () => {
  it("gives every box its own level, so a box no edge reaches stays there", () => {
    const bench = benchGraph(120, 6);
    const layout = levelLayout(bench.graph);
    expect([...layout.level]).toEqual([...(bench.graph.level ?? [])]);
    expect(layout.levels).toBe(6);
  });

  it("makes separate chains on request, each its own block", () => {
    const bench = benchGraph(60, 5, { blocks: 3 });
    const layout = levelLayout(bench.graph);
    expect(layout.blockStart.length - 1).toBeGreaterThanOrEqual(3);
    // No edge joins two of the three runs of boxes.
    const run = (i: number) => Math.floor((i * 3) / 60);
    for (let e = 0; e < bench.upper.length; e += 1) {
      expect(run(bench.upper[e])).toBe(run(bench.lower[e]));
    }
  });

  it("sends more wait edges and longer titles on request, and the same graph for the same options", () => {
    const few = benchGraph(200, 5).graph.kind.filter(
      (k) => k === EdgeKind.wait,
    ).length;
    const many = benchGraph(200, 5, { waitEvery: 6 }).graph.kind.filter(
      (k) => k === EdgeKind.wait,
    ).length;
    expect(many).toBeGreaterThan(few);
    const long = benchGraph(10, 2, { longTitles: true });
    expect(long.nodes[0].title.length).toBeGreaterThan(40);
    expect(benchGraph(50, 4, { blocks: 2 }).nodes).toEqual(
      benchGraph(50, 4, { blocks: 2 }).nodes,
    );
  });
});

describe("parseBenchQuery", () => {
  it("reads the size, the direction, the graph's options and the boxes chosen", () => {
    const q = parseBenchQuery(
      "?flowbench=40x5&dir=down&blocks=3&waits=6&titles=long&select=9&pin=12&measure=1",
    );
    expect(q).toEqual({
      count: 40,
      levels: 5,
      direction: "DOWN",
      options: { blocks: 3, waitEvery: 6, longTitles: true },
      select: "n9",
      pin: "n12",
      measure: true,
    });
  });

  it("falls back to the defaults and drops what it cannot read", () => {
    const q = parseBenchQuery("?flowbench=40x5&blocks=x&select=99&waits=0");
    expect(q.direction).toBe("RIGHT");
    expect(q.options).toEqual({});
    expect(q.select).toBeNull();
    expect(q.pin).toBeNull();
    expect(q.measure).toBe(false);
  });

  it("finds a box's chain from an index built once, at the size of a large bench", () => {
    const small = benchGraph(300, 6, { waitEvery: 7 });
    const links = flowAdjacency(small);
    // Every box and level edge above and below box 40, found by looking at every edge.
    const reach = (from: Int32Array, to: Int32Array) => {
      const nodes = new Set([40]);
      const edges = new Set<number>();
      for (let grew = true; grew; ) {
        grew = false;
        small.edges.forEach((e, k) => {
          if (e.kind === "wait" || !nodes.has(from[k]) || edges.has(k)) return;
          edges.add(k);
          nodes.add(to[k]);
          grew = true;
        });
      }
      return { nodes, edges };
    };
    const down = reach(small.upper, small.lower);
    const up = reach(small.lower, small.upper);
    const chain = chainOf(small, links.down, links.up, 40);
    expect([...chain.nodes].sort()).toEqual(
      [...new Set([...down.nodes, ...up.nodes])].map((i) => `n${i}`).sort(),
    );
    expect([...chain.edges].sort()).toEqual(
      [...new Set([...down.edges, ...up.edges])].map((k) => `e${k}`).sort(),
    );

    const large = benchGraph(200_000, 100);
    const all = flowAdjacency(large);
    // Every read of the index is counted: the walk reads each box and edge
    // of the chain a few times, never every edge for every box.
    let reads = 0;
    const counted = <T extends object>(array: T): T =>
      new Proxy(array, {
        get(target, key) {
          if (typeof key === "string" && /^\d+$/.test(key)) reads += 1;
          return Reflect.get(target, key);
        },
      });
    const watch = (a: typeof all.down) => ({
      start: counted(a.start),
      edges: counted(a.edges),
    });
    const found = chainOf(large, watch(all.down), watch(all.up), 100_000);
    expect(found.nodes.size).toBeGreaterThan(1);
    expect(reads).toBeLessThanOrEqual(
      4 * (found.nodes.size + found.edges.size) + 8,
    );
  }, 60_000);
});
