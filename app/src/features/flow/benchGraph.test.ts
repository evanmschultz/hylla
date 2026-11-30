import { describe, expect, it } from "vitest";
import { benchGraph } from "./benchGraph";
import { parseBenchQuery } from "./FlowBench";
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
});
