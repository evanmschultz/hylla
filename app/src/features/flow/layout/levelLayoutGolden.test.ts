import { describe, expect, it } from "vitest";
import {
  type LevelEdge,
  type LevelLayoutResult,
  type LevelNode,
  levelLayout,
} from "./levelLayout";

/** A small seeded generator, so every run lays out the same graph. */
function random(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

/**
 * A small graph that reaches every input: sections, order and block keys,
 * given levels, wait edges, cycles, loops and edges to a missing node.
 */
function smallGraph(count: number, seed: number) {
  const next = random(seed);
  const nodes: LevelNode[] = [];
  for (let i = 0; i < count; i += 1) {
    const r = next();
    nodes.push({
      id: `n${Math.floor(next() * 1e6)}-${i}`,
      width: 40 + Math.floor(next() * 140),
      height: 20 + Math.floor(next() * 50),
      ...(r < 0.3 ? { group: `g${Math.floor(next() * 4)}` } : {}),
      ...(next() < 0.4 ? { order: Math.floor(next() * 50) } : {}),
      ...(next() < 0.1 ? { blockKey: Math.floor(next() * 5) } : {}),
      ...(next() < 0.05 ? { level: Math.floor(next() * 6) } : {}),
    });
  }
  const edges: LevelEdge[] = [];
  for (let i = 0; i < count; i += 1) {
    const out = Math.floor(next() * 3);
    for (let k = 0; k < out; k += 1) {
      const back = next() < 0.04;
      const j = back
        ? Math.max(0, i - 1 - Math.floor(next() * 6))
        : Math.min(count - 1, i + Math.floor(next() * 10));
      const missing = next() < 0.01;
      edges.push({
        id: `e${edges.length}`,
        upper: nodes[i].id,
        lower: missing ? "missing" : nodes[j].id,
        kind: next() < 0.1 ? "wait" : "level",
      });
    }
  }
  return { nodes, edges };
}

/** FNV-1a over every field of a result, its arrays as bytes. */
function hashResult(r: LevelLayoutResult): string {
  let h = 0x811c9dc5;
  const bytes = (b: Uint8Array) => {
    for (let i = 0; i < b.length; i += 1) {
      h ^= b[i];
      h = Math.imul(h, 0x01000193) >>> 0;
    }
  };
  const text = (s: string) => bytes(new TextEncoder().encode(s));
  const arrays: ArrayBufferView[] = [
    r.x,
    r.y,
    r.level,
    r.pointStart,
    r.points,
    r.route,
    r.trunkOf,
    r.shared,
    r.trunkStart,
    r.trunkPoints,
    r.trunkSource,
    r.blockStart,
    r.blockMembers,
    r.blockBox,
    r.blockHeader,
  ];
  for (const a of arrays) {
    text(`|${a.byteLength}|`);
    bytes(new Uint8Array(a.buffer, a.byteOffset, a.byteLength));
  }
  text(
    JSON.stringify([
      r.direction,
      r.bend,
      r.width,
      r.height,
      r.levels,
      r.broken,
      r.dropped,
      r.crossingsBefore,
      r.crossingsAfter,
      r.sweeps,
      r.waypoints,
    ]),
  );
  return h.toString(16).padStart(8, "0");
}

const CASES = [
  { count: 300, seed: 11, options: {} },
  {
    count: 800,
    seed: 23,
    options: { direction: "DOWN" as const, blockHeader: 24 },
  },
  { count: 1_400, seed: 37, options: { roots: "beforeChild" as const } },
];

describe("levelLayout small graphs", () => {
  // The recorded bytes hold every output: routed wait edges, each edge's own
  // points from where it leaves its trunk, the bend's corner, and the mark on
  // an edge from a box to itself. A change to
  // any of them is a change of output, recorded here on purpose.
  it("lays each small graph out to the recorded bytes", () => {
    const hashes = CASES.map(({ count, seed, options }) => {
      const { nodes, edges } = smallGraph(count, seed);
      const r = levelLayout(nodes, edges, options);
      // Small enough for the full sweeps, and every kind of edge is there.
      expect(count + r.waypoints).toBeLessThan(2_000);
      expect(r.broken.length).toBeGreaterThan(0);
      expect(r.dropped.length).toBeGreaterThan(0);
      return hashResult(r);
    });
    expect(hashes).toEqual(["fa44f125", "1edbd786", "b8465b22"]);
  });
});
