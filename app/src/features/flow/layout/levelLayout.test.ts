import { describe, expect, it } from "vitest";
import {
  countBilayerCrossings,
  EdgeRoute,
  type LevelEdge,
  type LevelLayoutResult,
  type LevelNode,
  levelLayout,
} from "./levelLayout";

const node = (
  id: string,
  extra: Partial<LevelNode> = {},
  width = 100,
  height = 40,
): LevelNode => ({ id, width, height, ...extra });

const edge = (
  upper: string,
  lower: string,
  kind: LevelEdge["kind"] = "level",
): LevelEdge => ({ id: `${upper}>${lower}`, upper, lower, kind });

/** A small seeded generator, so every run tests the same graphs. */
function random(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

/** A random graph with mixed box sizes; edges mostly run down a few levels. */
function randomGraph(
  count: number,
  edgesPerNode: number,
  seed: number,
  groups = 0,
): { nodes: LevelNode[]; edges: LevelEdge[] } {
  const next = random(seed);
  const nodes: LevelNode[] = [];
  for (let i = 0; i < count; i += 1) {
    nodes.push({
      id: `n${i}`,
      width: 60 + Math.floor(next() * 120),
      height: 20 + Math.floor(next() * 40),
      ...(groups > 0
        ? { group: `g${Math.floor(next() * groups)}`, order: i }
        : {}),
    });
  }
  const edges: LevelEdge[] = [];
  for (let i = 0; i < count; i += 1) {
    for (let k = 0; k < edgesPerNode; k += 1) {
      const j = Math.min(count - 1, i + 1 + Math.floor(next() * 12));
      if (j === i) continue;
      edges.push({
        id: `e${edges.length}`,
        upper: `n${i}`,
        lower: `n${j}`,
        kind: next() < 0.1 ? "wait" : "level",
      });
    }
  }
  return { nodes, edges };
}

const pointsOf = (r: LevelLayoutResult, k: number): [number, number][] => {
  const out: [number, number][] = [];
  for (let p = r.pointStart[k]; p < r.pointStart[k + 1]; p += 1) {
    out.push([r.points[2 * p], r.points[2 * p + 1]]);
  }
  return out;
};

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

const boxOf = (r: LevelLayoutResult, nodes: LevelNode[], i: number): Box => ({
  x0: r.x[i],
  y0: r.y[i],
  x1: r.x[i] + nodes[i].width,
  y1: r.y[i] + nodes[i].height,
});

/** True when the segment p-q enters the box's interior, shrunk by eps (Liang-Barsky). */
function segmentEntersBox(
  p: [number, number],
  q: [number, number],
  b: Box,
  eps = 0.01,
): boolean {
  const [x0, y0, x1, y1] = [b.x0 + eps, b.y0 + eps, b.x1 - eps, b.y1 - eps];
  const dx = q[0] - p[0];
  const dy = q[1] - p[1];
  let lo = 0;
  let hi = 1;
  const clip = (den: number, num: number) => {
    if (den === 0) return num <= 0;
    const t = num / den;
    if (den < 0) {
      if (t > hi) return false;
      if (t > lo) lo = t;
    } else {
      if (t < lo) return false;
      if (t < hi) hi = t;
    }
    return true;
  };
  return (
    clip(-dx, p[0] - x1) &&
    clip(dx, x0 - p[0]) &&
    clip(-dy, p[1] - y1) &&
    clip(dy, y0 - p[1]) &&
    lo < hi
  );
}

describe("levelLayout levels", () => {
  it("sets each level by the longest path from the sources", () => {
    const r = levelLayout(
      [node("a"), node("b"), node("c"), node("d")],
      [edge("a", "b"), edge("b", "c"), edge("a", "c"), edge("d", "c")],
    );
    expect([...r.level]).toEqual([0, 1, 2, 0]);
    expect(r.levels).toBe(3);
  });

  it("keeps a given level over the longest path", () => {
    const r = levelLayout(
      [node("a"), node("b", { level: 4 }), node("c")],
      [edge("a", "b"), edge("b", "c")],
    );
    expect([...r.level]).toEqual([0, 4, 5]);
    expect(r.levels).toBe(6);
  });

  it("lets a wait edge move no level and no box", () => {
    const nodes = [node("a"), node("b"), node("c"), node("d")];
    const plain = [edge("a", "b"), edge("b", "c"), edge("a", "d")];
    const without = levelLayout(nodes, plain);
    const withWait = levelLayout(nodes, [
      ...plain,
      edge("c", "a", "wait"),
      edge("d", "b", "wait"),
    ]);
    expect([...withWait.level]).toEqual([...without.level]);
    expect([...withWait.x]).toEqual([...without.x]);
    expect([...withWait.y]).toEqual([...without.y]);
    expect(withWait.route[3]).toBe(EdgeRoute.wait);
    expect(pointsOf(withWait, 3)).toHaveLength(2);
    expect(withWait.broken).toEqual([]);
  });

  it("breaks a cycle at the edge that closes it, reports it and still lays out", () => {
    const nodes = [node("a"), node("b"), node("c")];
    const edges = [edge("a", "b"), edge("b", "c"), edge("c", "a")];
    const r = levelLayout(nodes, edges);
    expect(r.broken).toEqual(["c>a"]);
    expect([...r.level]).toEqual([0, 1, 2]);
    expect(r.route[2]).toBe(EdgeRoute.reversed);
    const back = pointsOf(r, 2);
    // It runs from c, its upper end, back to a.
    expect(back[0][0]).toBe(r.x[2]);
    expect(back[back.length - 1][0]).toBe(r.x[0] + 100);
  });

  it("reports a loop as broken and draws it flat", () => {
    const r = levelLayout([node("a")], [edge("a", "a")]);
    expect(r.broken).toEqual(["a>a"]);
    expect(r.route[0]).toBe(EdgeRoute.flat);
  });

  it("drops an edge to a missing node and says so", () => {
    const r = levelLayout([node("a")], [edge("a", "zz")]);
    expect(r.dropped).toEqual(["a>zz"]);
    expect(r.route[0]).toBe(EdgeRoute.dropped);
    expect(r.pointStart[1] - r.pointStart[0]).toBe(0);
  });
});

describe("levelLayout geometry", () => {
  it("routes a long edge through one waypoint per crossed level", () => {
    const nodes = [node("a"), node("b"), node("c"), node("d")];
    const r = levelLayout(nodes, [
      edge("a", "b"),
      edge("b", "c"),
      edge("c", "d"),
      edge("a", "d"),
    ]);
    expect(r.waypoints).toBe(2);
    const long = pointsOf(r, 3);
    for (const crossed of [1, 2]) {
      const band = r.x[crossed];
      // It crosses the band from edge to edge at one height.
      const entry = long.find((p) => p[0] === band);
      const exit = long.find((p) => p[0] === band + 100);
      expect(entry).toBeDefined();
      expect(exit?.[1]).toBe(entry?.[1]);
    }
    expect(long[0]).toEqual([r.x[0] + 100, r.y[0] + 20]);
    expect(long[long.length - 1]).toEqual([r.x[3], r.y[3] + 20]);
  });

  it("lets no edge segment pass through a box", () => {
    const { nodes, edges } = randomGraph(160, 2, 7);
    for (const direction of ["RIGHT", "DOWN"] as const) {
      const r = levelLayout(nodes, edges, { direction });
      const boxes = nodes.map((_, i) => boxOf(r, nodes, i));
      edges.forEach((e, k) => {
        if (
          r.route[k] !== EdgeRoute.routed &&
          r.route[k] !== EdgeRoute.reversed
        )
          return;
        const pts = pointsOf(r, k);
        for (let s = 0; s + 1 < pts.length; s += 1) {
          boxes.forEach((b, i) => {
            const hit = segmentEntersBox(pts[s], pts[s + 1], b);
            if (hit)
              throw new Error(`${direction} ${e.id} enters ${nodes[i].id}`);
          });
        }
      });
    }
  });

  it("puts no two boxes over each other", () => {
    const { nodes, edges } = randomGraph(300, 2, 11);
    const r = levelLayout(nodes, edges);
    const boxes = nodes.map((_, i) => boxOf(r, nodes, i));
    for (let i = 0; i < boxes.length; i += 1) {
      for (let j = i + 1; j < boxes.length; j += 1) {
        const a = boxes[i];
        const b = boxes[j];
        const apart =
          a.x1 <= b.x0 + 1e-6 ||
          b.x1 <= a.x0 + 1e-6 ||
          a.y1 <= b.y0 + 1e-6 ||
          b.y1 <= a.y0 + 1e-6;
        if (!apart) throw new Error(`${nodes[i].id} overlaps ${nodes[j].id}`);
      }
    }
    expect(Math.min(...r.x)).toBe(0);
    expect(Math.min(...r.y)).toBeCloseTo(0, 6);
    expect(Math.max(...boxes.map((b) => b.x1))).toBeCloseTo(r.width, 6);
    expect(Math.max(...boxes.map((b) => b.y1))).toBeLessThanOrEqual(
      r.height + 1e-6,
    );
  });

  it("keeps each section together, in the order of its key", () => {
    const { nodes, edges } = randomGraph(240, 2, 5, 4);
    const r = levelLayout(nodes, edges);
    const rankOf = new Map<string, number>();
    for (const n of nodes) {
      const g = n.group as string;
      rankOf.set(
        g,
        Math.min(rankOf.get(g) ?? Number.POSITIVE_INFINITY, n.order ?? 0),
      );
    }
    for (let l = 0; l < r.levels; l += 1) {
      const inLevel = nodes
        .map((n, i) => ({ g: n.group as string, y: r.y[i], l: r.level[i] }))
        .filter((v) => v.l === l)
        .sort((a, b) => a.y - b.y);
      const ranks = inLevel.map((v) => rankOf.get(v.g) ?? 0);
      for (let i = 1; i < ranks.length; i += 1) {
        expect(ranks[i]).toBeGreaterThanOrEqual(ranks[i - 1]);
      }
    }
  });

  it("lays DOWN out as RIGHT with the axes swapped", () => {
    const { nodes, edges } = randomGraph(120, 2, 3);
    const swapped = nodes.map((n) => ({
      ...n,
      width: n.height,
      height: n.width,
    }));
    const lr = levelLayout(nodes, edges, { direction: "RIGHT" });
    const tb = levelLayout(swapped, edges, { direction: "DOWN" });
    expect([...tb.x]).toEqual([...lr.y]);
    expect([...tb.y]).toEqual([...lr.x]);
    expect([tb.width, tb.height]).toEqual([lr.height, lr.width]);
    expect([...tb.pointStart]).toEqual([...lr.pointStart]);
    const swap = new Float64Array(lr.points.length);
    for (let i = 0; i < swap.length; i += 2) {
      swap[i] = lr.points[i + 1];
      swap[i + 1] = lr.points[i];
    }
    expect([...tb.points]).toEqual([...swap]);
  });

  it("handles no node, one node and a node with no edge", () => {
    const empty = levelLayout([], []);
    expect([empty.width, empty.height, empty.levels]).toEqual([0, 0, 0]);
    const one = levelLayout([node("a")], []);
    expect([one.x[0], one.y[0], one.level[0]]).toEqual([0, 0, 0]);
    expect([one.width, one.height]).toEqual([100, 40]);
    const loose = levelLayout(
      [node("a"), node("b"), node("c")],
      [edge("a", "b")],
    );
    expect([...loose.level]).toEqual([0, 1, 0]);
    expect(loose.y[2]).not.toBe(loose.y[0]);
  });
});

describe("levelLayout order", () => {
  it("counts bilayer crossings as a brute-force count does", () => {
    const next = random(42);
    for (let g = 0; g < 200; g += 1) {
      const nc = 1 + Math.floor(next() * 8);
      const sc = 1 + Math.floor(next() * 8);
      const m = Math.floor(next() * 20);
      const north: number[] = [];
      const south: number[] = [];
      for (let k = 0; k < m; k += 1) {
        north.push(Math.floor(next() * nc));
        south.push(Math.floor(next() * sc));
      }
      let brute = 0;
      for (let a = 0; a < m; a += 1) {
        for (let b = a + 1; b < m; b += 1) {
          const d = (north[a] - north[b]) * (south[a] - south[b]);
          if (d < 0) brute += 1;
        }
      }
      expect(countBilayerCrossings(nc, sc, north, south)).toBe(brute);
    }
  });

  it("never returns more crossings than the first order", () => {
    for (let seed = 1; seed <= 20; seed += 1) {
      const { nodes, edges } = randomGraph(80, 2, seed, seed % 3);
      const r = levelLayout(nodes, edges);
      expect(r.crossingsAfter).toBeLessThanOrEqual(r.crossingsBefore);
    }
  });

  it("reports the crossings that are drawn", () => {
    const { nodes, edges } = randomGraph(100, 2, 9);
    const r = levelLayout(nodes, edges);
    // Each routed edge's height in each level band it passes, from its points.
    const index = new Map(nodes.map((n, i) => [n.id, i]));
    const segs: [number, number, number][] = [];
    edges.forEach((e, k) => {
      if (r.route[k] !== EdgeRoute.routed && r.route[k] !== EdgeRoute.reversed)
        return;
      const pts = pointsOf(r, k);
      const u = index.get(e.upper) ?? -1;
      const v = index.get(e.lower) ?? -1;
      const a = Math.min(r.level[u], r.level[v]);
      const b = Math.max(r.level[u], r.level[v]);
      const height: number[] = [];
      for (let l = a; l <= b; l += 1) {
        const from = bandStart(r, l) - 1e-9;
        const to = bandEnd(r, nodes, l) + 1e-9;
        const inBand = pts.find((p) => p[0] >= from && p[0] <= to);
        if (inBand === undefined) throw new Error(`${e.id} skips level ${l}`);
        height.push(inBand[1]);
      }
      for (let l = a; l < b; l += 1) {
        segs.push([l, height[l - a], height[l - a + 1]]);
      }
    });
    let drawn = 0;
    for (let i = 0; i < segs.length; i += 1) {
      for (let j = i + 1; j < segs.length; j += 1) {
        if (segs[i][0] !== segs[j][0]) continue;
        const d = (segs[i][1] - segs[j][1]) * (segs[i][2] - segs[j][2]);
        if (d < 0) drawn += 1;
      }
    }
    expect(r.crossingsAfter).toBe(drawn);
  });

  it("gives the same bytes for the same input", () => {
    const { nodes, edges } = randomGraph(400, 3, 13, 3);
    const a = levelLayout(nodes, edges);
    const b = levelLayout(nodes, edges);
    expect(a).toEqual(b);
  });
});

function bandStart(r: LevelLayoutResult, l: number): number {
  let x = Number.POSITIVE_INFINITY;
  for (let i = 0; i < r.level.length; i += 1) {
    if (r.level[i] === l) x = Math.min(x, r.x[i]);
  }
  return x;
}

function bandEnd(r: LevelLayoutResult, nodes: LevelNode[], l: number): number {
  let x = Number.NEGATIVE_INFINITY;
  for (let i = 0; i < r.level.length; i += 1) {
    if (r.level[i] === l) x = Math.max(x, r.x[i] + nodes[i].width);
  }
  return x;
}
