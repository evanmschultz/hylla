import { describe, expect, it } from "vitest";
import {
  EdgeKind,
  type LevelEdge,
  type LevelLayoutOptions,
  type LevelNode,
  levelLayout,
  NO_GROUP,
  NO_LEVEL,
  type PackedLevelGraph,
  type PackedLevelLayoutResult,
  packLevelGraph,
} from "./levelLayout";

/** A small seeded generator, so every run tests the same graphs. */
function random(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

/** A random graph with sections, keys, given levels, waits and a missing end. */
function mixedGraph(count: number, seed: number) {
  const next = random(seed);
  const nodes: LevelNode[] = [];
  for (let i = 0; i < count; i += 1) {
    nodes.push({
      id: `n${(i * 7919) % count}`,
      width: 40 + Math.floor(next() * 100),
      height: 20 + Math.floor(next() * 30),
      ...(next() < 0.3 ? { group: `g${Math.floor(next() * 3)}` } : {}),
      ...(next() < 0.3 ? { order: Math.floor(next() * 20) } : {}),
      ...(next() < 0.1 ? { blockKey: Math.floor(next() * 4) } : {}),
      ...(next() < 0.05 ? { level: Math.floor(next() * 4) } : {}),
    });
  }
  const edges: LevelEdge[] = [];
  for (let i = 0; i < count; i += 1) {
    for (let k = 0; k < 2; k += 1) {
      const j = (i + 1 + Math.floor(next() * 8)) % count;
      edges.push({
        id: `e${edges.length}`,
        upper: nodes[i].id,
        lower: next() < 0.02 ? "missing" : nodes[j].id,
        kind: next() < 0.1 ? "wait" : "level",
      });
    }
  }
  return { nodes, edges };
}

/** Every typed array of a result, by name. */
const arraysOf = (r: PackedLevelLayoutResult) =>
  Object.fromEntries(
    Object.entries(r).filter(([, v]) => ArrayBuffer.isView(v)),
  ) as Record<string, ArrayBufferView>;

const sameArrays = (a: PackedLevelLayoutResult, b: PackedLevelLayoutResult) => {
  const x = arraysOf(a);
  const y = arraysOf(b);
  expect(Object.keys(x).sort()).toEqual(Object.keys(y).sort());
  for (const name of Object.keys(x))
    expect([name, y[name]]).toEqual([name, x[name]]);
};

describe("levelLayout packed input", () => {
  it("lays a packed graph out as it lays out the objects it came from", () => {
    const { nodes, edges } = mixedGraph(300, 5);
    const fromObjects = levelLayout(nodes, edges, { blockHeader: 20 });
    const packed = levelLayout(packLevelGraph(nodes, edges), {
      blockHeader: 20,
    });
    sameArrays(fromObjects, packed);
    expect(packed.crossingsAfter).toBe(fromObjects.crossingsAfter);
    expect(fromObjects.broken.length).toBeGreaterThan(0);
    expect(fromObjects.dropped.length).toBeGreaterThan(0);
    expect(fromObjects.broken).toEqual(
      Array.from(packed.brokenEdges, (k) => edges[k].id),
    );
    expect(fromObjects.dropped).toEqual(
      Array.from(packed.droppedEdges, (k) => edges[k].id),
    );
  });

  it("returns typed arrays and numbers only, in input order, with no id", () => {
    const graph: PackedLevelGraph = {
      width: Float64Array.of(100, 100, 100),
      height: Float64Array.of(40, 40, 40),
      upper: Int32Array.of(0, 1, 2, 0),
      lower: Int32Array.of(1, 2, 0, 9),
      kind: Uint8Array.of(EdgeKind.level, EdgeKind.level, EdgeKind.level, 0),
    };
    const r = levelLayout(graph);
    expect([...r.level]).toEqual([0, 1, 2]);
    expect([...r.brokenEdges]).toEqual([2]);
    expect([...r.droppedEdges]).toEqual([3]);
    for (const [name, value] of Object.entries(r)) {
      const plain =
        ArrayBuffer.isView(value) ||
        typeof value === "number" ||
        name === "direction" ||
        name === "bend";
      expect([name, plain]).toEqual([name, true]);
    }
  });

  it("reads NO_LEVEL, NO_GROUP and an Infinity key as the field left out", () => {
    const { nodes, edges } = mixedGraph(120, 9);
    const plain = nodes.map(({ id, width, height }) => ({ id, width, height }));
    const bare = packLevelGraph(plain, edges);
    const n = plain.length;
    const filled: PackedLevelGraph = {
      ...packLevelGraph(plain, edges),
      level: new Int32Array(n).fill(NO_LEVEL),
      group: new Int32Array(n).fill(NO_GROUP),
      order: new Float64Array(n).fill(Number.POSITIVE_INFINITY),
      blockKey: new Float64Array(n).fill(Number.POSITIVE_INFINITY),
    };
    sameArrays(levelLayout(bare), levelLayout(filled));
  });

  it("breaks ties by input order when no tie rank is given", () => {
    const graph: PackedLevelGraph = {
      width: Float64Array.of(10, 10, 10),
      height: Float64Array.of(10, 10, 10),
      upper: new Int32Array(0),
      lower: new Int32Array(0),
      kind: new Uint8Array(0),
    };
    const byIndex = levelLayout({ ...graph, level: Int32Array.of(0, 0, 0) });
    const reversed = levelLayout({
      ...graph,
      level: Int32Array.of(0, 0, 0),
      tieRank: Int32Array.of(2, 1, 0),
    });
    expect(byIndex.y[0]).toBeLessThan(byIndex.y[2]);
    expect(reversed.y[0]).toBeGreaterThan(reversed.y[2]);
  });

  it("refuses arrays of the wrong length, a bad kind, level, section or tie rank", () => {
    const base = packLevelGraph(
      [
        { id: "a", width: 10, height: 10 },
        { id: "b", width: 10, height: 10 },
      ],
      [{ id: "e", upper: "a", lower: "b", kind: "level" }],
    );
    const bad: [Partial<PackedLevelGraph>, string][] = [
      [{ height: new Float64Array(1) }, "1 values in height for 2 nodes"],
      [{ kind: new Uint8Array(2) }, "2 values in kind for 1 edges"],
      [{ kind: Uint8Array.of(2) }, "kind 2 for edge 0"],
      [{ level: Int32Array.of(0, -2) }, "level -2 for node 1"],
      [{ level: Int32Array.of(0, 100_001) }, "level 100001 for node 1"],
      [{ group: Int32Array.of(-3, 0) }, "section -3 for node 0"],
      [{ tieRank: Int32Array.of(0, 0) }, "tie rank 0 for node 1"],
      [{ tieRank: Int32Array.of(0, 2) }, "tie rank 2 for node 1"],
    ];
    for (const [change, words] of bad) {
      expect(() => levelLayout({ ...base, ...change })).toThrow(words);
    }
  });
});

describe("levelLayout checks", () => {
  const options = [
    "levelGap",
    "nodeGap",
    "blockGap",
    "blockHeader",
    "blockLabel",
    "waypointGap",
    "sweeps",
    "straighten",
    "bendControl",
  ] as const;
  const nodes: LevelNode[] = [
    { id: "a", width: 10, height: 10 },
    { id: "b", width: 10, height: 10 },
  ];

  it("refuses an option that is NaN, negative or infinite, and names it", () => {
    for (const name of options) {
      for (const value of [Number.NaN, -1, Number.POSITIVE_INFINITY]) {
        const given = { [name]: value } as LevelLayoutOptions;
        expect(() => levelLayout(nodes, [], given)).toThrow(RangeError);
        expect(() => levelLayout(nodes, [], given)).toThrow(
          `got ${name} ${value};`,
        );
      }
      expect(() =>
        levelLayout(nodes, [], { [name]: 0 } as LevelLayoutOptions),
      ).not.toThrow();
    }
  });

  it("refuses an order or block key that is NaN, and names the node's index", () => {
    for (const key of ["order", "blockKey"] as const) {
      const withNaN = [nodes[0], { ...nodes[1], [key]: Number.NaN }];
      expect(() => levelLayout(withNaN, [])).toThrow(RangeError);
      expect(() => levelLayout(withNaN, [])).toThrow(
        `got ${key} NaN for node 1;`,
      );
    }
  });
});

describe("levelLayout sweeps", () => {
  it("stops when a sweep moves nothing, with the same order as the full count", () => {
    // Two parents on two children: one crossing no order removes.
    const nodes = ["a", "b", "c", "d"].map((id) => ({
      id,
      width: 10,
      height: 10,
    }));
    const edges: LevelEdge[] = [
      { id: "ac", upper: "a", lower: "c", kind: "level" },
      { id: "ad", upper: "a", lower: "d", kind: "level" },
      { id: "bc", upper: "b", lower: "c", kind: "level" },
      { id: "bd", upper: "b", lower: "d", kind: "level" },
    ];
    const r = levelLayout(nodes, edges);
    expect(r.crossingsAfter).toBe(1);
    expect(r.sweeps).toBe(24);
    expect(r.sweepsRun).toBe(1);
  });

  it("stops sweeping a large graph once a sweep gains under half a percent", () => {
    // Deep, with roots at level 0: long edges give over 50,000 waypoints, and
    // the first sweep gives nearly all the gain.
    const next = random(3);
    const count = 3_000;
    const levels = 200;
    const levelOf = (i: number) => Math.floor((i * levels) / count);
    const nodes: LevelNode[] = [];
    const edges: LevelEdge[] = [];
    for (let i = 0; i < count; i += 1) {
      nodes.push({ id: `n${i}`, width: 50, height: 20 });
    }
    for (let i = 0; i < count; i += 1) {
      const out = next() < 0.5 ? 2 : 1;
      for (let k = 0; k < out; k += 1) {
        const want = levelOf(i) + (next() < 0.15 ? 2 : 1);
        if (want >= levels) continue;
        const first = Math.ceil((want * count) / levels);
        const j = first + Math.floor(next() * (count / levels));
        if (j >= count || levelOf(j) !== want) continue;
        edges.push({
          id: `e${edges.length}`,
          upper: `n${i}`,
          lower: `n${j}`,
          kind: "level",
        });
      }
    }
    const r = levelLayout(nodes, edges, { sweeps: 24 });
    expect(nodes.length + r.waypoints).toBeGreaterThan(50_000);
    expect(r.sweepsRun).toBeGreaterThan(1);
    expect(r.sweepsRun).toBeLessThan(24);
    expect(r.crossingsAfter).toBeLessThan(r.crossingsBefore);
  });
});
