import { describe, expect, it } from "vitest";
import {
  bendControls,
  countBilayerCrossings,
  curvePieces,
  EdgeRoute,
  type LevelEdge,
  type LevelLayoutResult,
  type LevelNode,
  levelLayout,
  MAX_GIVEN_LEVEL,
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

const trunkPointsOf = (r: LevelLayoutResult, t: number): [number, number][] => {
  const out: [number, number][] = [];
  for (let p = r.trunkStart[t]; p < r.trunkStart[t + 1]; p += 1) {
    out.push([r.trunkPoints[2 * p], r.trunkPoints[2 * p + 1]]);
  }
  return out;
};

/** The drawn line of a point run: each cubic piece sampled at a few places. */
function sampled(
  r: LevelLayoutResult,
  run: Float64Array,
  from: number,
  to: number,
): [number, number][] {
  const pieces = curvePieces(run, from, to, r.direction, r.bend.control);
  const out: [number, number][] = [];
  for (let s = 0; s < pieces.length; s += 8) {
    const [x0, y0, ax, ay, bx, by, x1, y1] = pieces.subarray(s, s + 8);
    for (let i = 0; i <= 12; i += 1) {
      const u = i / 12;
      const v = 1 - u;
      out.push([
        v * v * v * x0 +
          3 * v * v * u * ax +
          3 * v * u * u * bx +
          u * u * u * x1,
        v * v * v * y0 +
          3 * v * v * u * ay +
          3 * v * u * u * by +
          u * u * u * y1,
      ]);
    }
  }
  return out;
}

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

  it("draws an edge flat or reversed when given levels contradict it", () => {
    const r = levelLayout(
      [
        node("a", { level: 3 }),
        node("b", { level: 1 }),
        node("c", { level: 3 }),
        node("d"),
      ],
      [edge("a", "b"), edge("a", "c"), edge("d", "a")],
    );
    expect([...r.level]).toEqual([3, 1, 3, 0]);
    expect(r.route[0]).toBe(EdgeRoute.reversed);
    expect(r.route[1]).toBe(EdgeRoute.flat);
    expect(r.route[2]).toBe(EdgeRoute.routed);
    expect(r.broken).toEqual([]);
    // The reversed edge runs from a, its upper end, back through level 2 to b.
    const back = pointsOf(r, 0);
    expect(back[0]).toEqual([r.x[0], r.y[0] + 20]);
    expect(back[back.length - 1]).toEqual([r.x[1] + 100, r.y[1] + 20]);
    expect(pointsOf(r, 1)).toEqual([
      [r.x[0] + 50, r.y[0] + 20],
      [r.x[2] + 50, r.y[2] + 20],
    ]);
  });

  it("refuses a repeated edge id, a bad size and a given level out of range", () => {
    expect(() =>
      levelLayout(
        [node("a"), node("b")],
        [edge("a", "b"), { ...edge("b", "a"), id: "a>b" }],
      ),
    ).toThrow("The flow layout got the edge id a>b twice.");
    for (const level of [MAX_GIVEN_LEVEL + 1, 2 ** 31, -1, 1.5]) {
      expect(() => levelLayout([node("a", { level })], [])).toThrow(RangeError);
    }
    expect(
      levelLayout([node("a", { level: MAX_GIVEN_LEVEL })], []).levels,
    ).toBe(MAX_GIVEN_LEVEL + 1);
    for (const [width, height] of [
      [Number.NaN, 40],
      [100, -1],
      [Number.POSITIVE_INFINITY, 40],
    ]) {
      expect(() => levelLayout([node("a", {}, width, height)], [])).toThrow(
        RangeError,
      );
    }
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

  it("lets no drawn edge or trunk pass through a box", () => {
    const { nodes, edges } = randomGraph(160, 2, 7);
    for (const direction of ["RIGHT", "DOWN"] as const) {
      const r = levelLayout(nodes, edges, { direction, levelGap: 40 });
      expect(r.trunkSource.length).toBeGreaterThan(0);
      const boxes = nodes.map((_, i) => boxOf(r, nodes, i));
      const check = (name: string, pts: [number, number][]) => {
        for (let s = 0; s + 1 < pts.length; s += 1) {
          boxes.forEach((b, i) => {
            const hit = segmentEntersBox(pts[s], pts[s + 1], b);
            if (hit)
              throw new Error(`${direction} ${name} enters ${nodes[i].id}`);
          });
        }
      };
      edges.forEach((e, k) => {
        if (
          r.route[k] !== EdgeRoute.routed &&
          r.route[k] !== EdgeRoute.reversed
        )
          return;
        check(e.id, pointsOf(r, k));
        check(
          `${e.id} drawn`,
          sampled(r, r.points, r.pointStart[k], r.pointStart[k + 1]),
        );
      });
      for (let t = 0; t < r.trunkSource.length; t += 1) {
        check(`trunk ${t}`, trunkPointsOf(r, t));
        check(
          `trunk ${t} drawn`,
          sampled(r, r.trunkPoints, r.trunkStart[t], r.trunkStart[t + 1]),
        );
      }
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
    expect(r.crossingsAfter).toBe(drawnCrossings(r, nodes, edges));
  });

  it("counts the crossings of a hub whose edges come in shuffled order", () => {
    const next = random(5);
    const children = 300;
    const nodes = [node("hub")];
    const edges: LevelEdge[] = [];
    const order = Array.from({ length: children }, (_, i) => i);
    for (let i = children - 1; i > 0; i -= 1) {
      const j = Math.floor(next() * (i + 1));
      [order[i], order[j]] = [order[j], order[i]];
    }
    for (let i = 0; i < children; i += 1) {
      nodes.push(node(`c${String(i).padStart(3, "0")}`));
      nodes.push(node(`g${String(i).padStart(3, "0")}`));
    }
    for (const i of order) edges.push(edge("hub", nodes[1 + 2 * i].id));
    for (let i = 0; i < children; i += 1) {
      const g = Math.floor(next() * children);
      edges.push(edge(nodes[1 + 2 * i].id, nodes[2 + 2 * g].id));
    }
    // The count before ordering runs on the first order, not yet the best one.
    const first = levelLayout(nodes, edges, { sweeps: 0 });
    expect(first.crossingsBefore).toBe(drawnCrossings(first, nodes, edges));
    expect(first.crossingsBefore).toBeGreaterThan(0);
    const r = levelLayout(nodes, edges);
    expect(r.crossingsAfter).toBe(drawnCrossings(r, nodes, edges));
  });

  it("orders a very wide level by its parents, with keys bunched in a few places", () => {
    // A root over 1000 parents, and 1000 children whose parents are mostly the
    // first ten, so the wide level sorts many equal and near keys.
    const width = 1000;
    const id = (prefix: string, i: number) =>
      `${prefix}${String(i).padStart(4, "0")}`;
    const nodes = [node("root")];
    for (let i = 0; i < width; i += 1) nodes.push(node(id("p", i)));
    for (let i = 0; i < width; i += 1) nodes.push(node(id("q", i)));
    const parentOf = (j: number) =>
      j < width - 10 ? (j * 7) % 10 : width - 1 - (j - (width - 10));
    const edges: LevelEdge[] = [];
    for (let i = 0; i < width; i += 1) edges.push(edge("root", id("p", i)));
    for (let j = 0; j < width; j += 1) {
      edges.push(edge(id("p", parentOf(j)), id("q", j)));
    }
    const r = levelLayout(nodes, edges);
    expect(r.crossingsBefore).toBeGreaterThan(0);
    expect(r.crossingsAfter).toBe(0);
    expect(drawnCrossings(r, nodes, edges)).toBe(0);
    // Every child sits in its parent's order.
    const children = Array.from({ length: width }, (_, j) => j).sort(
      (a, b) => r.y[1 + width + a] - r.y[1 + width + b],
    );
    for (let k = 1; k < width; k += 1) {
      expect(r.y[1 + parentOf(children[k])]).toBeGreaterThanOrEqual(
        r.y[1 + parentOf(children[k - 1])],
      );
    }
  });

  it("gives the same bytes for the same input", () => {
    const { nodes, edges } = randomGraph(400, 3, 13, 3);
    const a = levelLayout(nodes, edges);
    const b = levelLayout(nodes, edges);
    expect(a).toEqual(b);
  });
});

describe("levelLayout trunks", () => {
  // s reaches x2 and x3 past x1, so both long edges leave s on one trunk.
  const nodes = [node("s"), node("x1"), node("x2"), node("x3")];
  const edges = [
    edge("s", "x1"),
    edge("x1", "x2"),
    edge("x2", "x3"),
    edge("s", "x2"),
    edge("s", "x3"),
  ];

  it("shares one waypoint per level among the long edges of one node", () => {
    const r = levelLayout(nodes, edges);
    expect(r.waypoints).toBe(2);
    expect([...r.trunkSource]).toEqual([0]);
    expect([...r.trunkOf]).toEqual([-1, -1, -1, 0, 0]);
    // The trunk runs to the last level both edges cross: out of s and through level 1.
    const trunk = trunkPointsOf(r, 0);
    expect(trunk).toEqual([
      [r.x[0] + 100, r.y[0] + 20],
      [r.x[1], trunk[1][1]],
      [r.x[1] + 100, trunk[1][1]],
    ]);
    for (const k of [3, 4]) {
      const pts = pointsOf(r, k);
      expect(r.shared[k]).toBe(3);
      expect(pts.slice(0, r.shared[k])).toEqual(trunk);
    }
    expect(r.shared[0]).toBe(0);
  });

  it("gives an edge with no partner and an edge against the flow no trunk", () => {
    const r = levelLayout(
      [node("a"), node("b"), node("c"), node("d", { level: 0 })],
      [edge("a", "b"), edge("b", "c"), edge("a", "c"), edge("c", "d")],
    );
    expect(r.route[3]).toBe(EdgeRoute.reversed);
    expect([...r.trunkOf]).toEqual([-1, -1, -1, -1]);
    expect([...r.shared]).toEqual([0, 0, 0, 0]);
    expect(r.trunkSource.length).toBe(0);
    expect(r.waypoints).toBe(2);
  });

  it("uses fewer waypoints than one chain per edge, with the same levels", () => {
    const { nodes: many, edges: long } = randomGraph(400, 3, 21);
    const r = levelLayout(many, long);
    const index = new Map(many.map((n, i) => [n.id, i]));
    let perEdge = 0;
    long.forEach((e, k) => {
      if (r.route[k] !== EdgeRoute.routed && r.route[k] !== EdgeRoute.reversed)
        return;
      const a = r.level[index.get(e.upper) ?? 0];
      const b = r.level[index.get(e.lower) ?? 0];
      perEdge += Math.abs(b - a) - 1;
    });
    expect(r.waypoints).toBeLessThan(perEdge);
    for (let k = 0; k < long.length; k += 1) {
      if (r.trunkOf[k] < 0) continue;
      const trunk = trunkPointsOf(r, r.trunkOf[k]);
      expect(pointsOf(r, k).slice(0, r.shared[k])).toEqual(
        trunk.slice(0, r.shared[k]),
      );
    }
  });

  it("keeps every waypoint lane the waypoint gap away from the boxes it passes", () => {
    const { nodes: many, edges: long } = randomGraph(200, 2, 17);
    const waypointGap = 10;
    const r = levelLayout(many, long, { waypointGap });
    const boxes = many.map((_, i) => boxOf(r, many, i));
    const index = new Map(many.map((n, i) => [n.id, i]));
    long.forEach((e, k) => {
      if (r.route[k] !== EdgeRoute.routed) return;
      const ends = [index.get(e.upper), index.get(e.lower)];
      const pts = pointsOf(r, k);
      for (let s = 0; s + 1 < pts.length; s += 1) {
        const [p, q] = [pts[s], pts[s + 1]];
        if (p[1] !== q[1]) continue;
        boxes.forEach((b, i) => {
          if (ends.includes(i)) return;
          if (b.x1 <= p[0] || b.x0 >= q[0]) return;
          const away = Math.max(b.y0 - p[1], p[1] - b.y1);
          if (away < waypointGap - 1e-6)
            throw new Error(`${e.id} runs ${away} from ${many[i].id}`);
        });
      }
    });
  });
});

describe("levelLayout roots", () => {
  // r has no parent and one child deep in the chain.
  const nodes = [node("a"), node("b"), node("c"), node("d"), node("r")];
  const edges = [
    edge("a", "b"),
    edge("b", "c"),
    edge("c", "d"),
    edge("r", "d"),
  ];

  it("puts a node with no parent at level 0 by default", () => {
    const r = levelLayout(nodes, edges);
    expect([...r.level]).toEqual([0, 1, 2, 3, 0]);
    expect(r.waypoints).toBe(2);
    expect(r.x[4]).toBe(0);
  });

  it("puts it one level before its nearest child with beforeChild", () => {
    const r = levelLayout(nodes, edges, { roots: "beforeChild" });
    expect([...r.level]).toEqual([0, 1, 2, 3, 2]);
    expect(r.waypoints).toBe(0);
    expect(r.x[4]).toBe(r.x[2]);
    const near = levelLayout(
      [...nodes, node("e")],
      [...edges, edge("r", "e"), edge("a", "e")],
      { roots: "beforeChild" },
    );
    // e sits at level 1, so r stays at level 0.
    expect(near.level[4]).toBe(0);
  });

  it("moves no node that has a parent or a given level, and no edge against the flow", () => {
    const fixed = levelLayout(
      [node("a"), node("b"), node("c"), node("r", { level: 0 })],
      [edge("a", "b"), edge("b", "c"), edge("r", "c")],
      { roots: "beforeChild" },
    );
    expect(fixed.level[3]).toBe(0);
    for (let seed = 1; seed <= 10; seed += 1) {
      const { nodes: many, edges: some } = randomGraph(120, 1, seed);
      const plain = levelLayout(many, some);
      const moved = levelLayout(many, some, { roots: "beforeChild" });
      const index = new Map(many.map((n, i) => [n.id, i]));
      const hasParent = new Set(
        some
          .filter(
            (e, k) => e.kind === "level" && plain.route[k] === EdgeRoute.routed,
          )
          .map((e) => e.lower),
      );
      many.forEach((n, i) => {
        if (hasParent.has(n.id)) expect(moved.level[i]).toBe(plain.level[i]);
        else expect(moved.level[i]).toBeGreaterThanOrEqual(plain.level[i]);
      });
      some.forEach((e, k) => {
        if (moved.route[k] !== EdgeRoute.routed) return;
        const a = moved.level[index.get(e.upper) ?? 0];
        const b = moved.level[index.get(e.lower) ?? 0];
        expect(b).toBeGreaterThan(a);
      });
      expect(moved.waypoints).toBeLessThanOrEqual(plain.waypoints);
    }
  });
});

describe("levelLayout blocks", () => {
  // Two chains, c-d-e and a-b, and two lone nodes, f and g.
  const nodes = ["a", "b", "c", "d", "e", "f", "g"].map((id) => node(id));
  const edges = [edge("a", "b"), edge("c", "d"), edge("d", "e")];
  const membersOf = (r: LevelLayoutResult, b: number) =>
    [...r.blockMembers.subarray(r.blockStart[b], r.blockStart[b + 1])].map(
      (i) => nodes[i].id,
    );
  const rectOf = (into: Float64Array, b: number) => ({
    x0: into[4 * b],
    y0: into[4 * b + 1],
    x1: into[4 * b] + into[4 * b + 2],
    y1: into[4 * b + 1] + into[4 * b + 3],
  });
  const inside = (b: Box, outer: Box) =>
    b.x0 >= outer.x0 - 1e-6 &&
    b.y0 >= outer.y0 - 1e-6 &&
    b.x1 <= outer.x1 + 1e-6 &&
    b.y1 <= outer.y1 + 1e-6;

  it("lays each separate chain out as a block, the larger first, lone nodes last", () => {
    const r = levelLayout(nodes, edges, { blockGap: 50 });
    expect(r.blockStart.length - 1).toBe(4);
    expect([0, 1, 2, 3].map((b) => membersOf(r, b))).toEqual([
      ["c", "d", "e"],
      ["a", "b"],
      ["f"],
      ["g"],
    ]);
    // Stacked across the flow, the block gap apart, every box inside its block.
    const first = rectOf(r.blockBox, 0);
    const second = rectOf(r.blockBox, 1);
    expect(second.y0 - first.y1).toBe(50);
    expect([first.x0, second.x0]).toEqual([0, 0]);
    for (let b = 0; b < 4; b += 1) {
      for (const id of membersOf(r, b)) {
        const i = nodes.findIndex((n) => n.id === id);
        expect(inside(boxOf(r, nodes, i), rectOf(r.blockBox, b))).toBe(true);
      }
    }
    expect(r.y[5]).toBeGreaterThanOrEqual(second.y1 + 50);
    expect(r.y[5]).toBe(r.y[6]);
    expect(r.x[6]).toBeGreaterThan(r.x[5] + 100);
    expect(r.blockHeader.length).toBe(0);
  });

  it("orders blocks by the caller's key before size", () => {
    const keyed = nodes.map((n) => (n.id === "a" ? { ...n, blockKey: 1 } : n));
    const r = levelLayout(keyed, edges);
    expect(membersOf(r, 0)).toEqual(["a", "b"]);
    expect(membersOf(r, 1)).toEqual(["c", "d", "e"]);
  });

  it("keeps header room above each block on screen, in both directions", () => {
    for (const direction of ["RIGHT", "DOWN"] as const) {
      const r = levelLayout(nodes, edges, { blockHeader: 30, direction });
      for (let b = 0; b < 4; b += 1) {
        const head = rectOf(r.blockHeader, b);
        const body = rectOf(r.blockBox, b);
        expect(head.y1).toBeLessThanOrEqual(body.y0 + 1e-6);
        expect(head.y1 - head.y0).toBe(30);
        expect(head.x0).toBeLessThanOrEqual(body.x0 + 1e-6);
        expect(head.x1).toBeGreaterThanOrEqual(body.x1 - 1e-6);
        for (let c = 0; c < 4; c += 1) {
          const other = rectOf(r.blockBox, c);
          const apart =
            head.x1 <= other.x0 + 1e-6 ||
            other.x1 <= head.x0 + 1e-6 ||
            head.y1 <= other.y0 + 1e-6 ||
            other.y1 <= head.y0 + 1e-6;
          expect(apart).toBe(true);
        }
      }
    }
  });

  it("lets a wait edge join two blocks with its end points only, moving nothing", () => {
    const without = levelLayout(nodes, edges);
    const withWait = levelLayout(nodes, [...edges, edge("b", "e", "wait")]);
    expect(withWait.blockStart).toEqual(without.blockStart);
    expect([...withWait.x]).toEqual([...without.x]);
    expect([...withWait.y]).toEqual([...without.y]);
    expect(withWait.route[3]).toBe(EdgeRoute.wait);
    expect(pointsOf(withWait, 3)).toEqual([
      [without.x[1] + 50, without.y[1] + 20],
      [without.x[4] + 50, without.y[4] + 20],
    ]);
  });

  it("lays out each block as it would be alone", () => {
    const alone = levelLayout(nodes.slice(2, 5), edges.slice(1));
    const r = levelLayout(nodes, edges);
    const dy = r.y[2] - alone.y[0];
    expect([r.x[2], r.x[3], r.x[4]]).toEqual([...alone.x]);
    expect([r.y[2], r.y[3], r.y[4]]).toEqual([...alone.y].map((v) => v + dy));
  });
});

describe("levelLayout edge bends", () => {
  it("bends a gap step as an S curve, at least the control far, never past its end", () => {
    expect(bendControls(0, 0, 64, 30, "RIGHT", 24)).toEqual([32, 0, 32, 30]);
    expect(bendControls(0, 0, 40, 30, "RIGHT", 24)).toEqual([24, 0, 16, 30]);
    expect(bendControls(0, 0, 16, 30, "RIGHT", 24)).toEqual([16, 0, 0, 30]);
    expect(bendControls(5, 0, 9, 64, "DOWN", 24)).toEqual([5, 32, 9, 32]);
    // Against the flow, the controls point back along it.
    expect(bendControls(64, 0, 0, 30, "RIGHT", 24)).toEqual([32, 0, 32, 30]);
  });

  it("draws a straight step with its controls on its ends", () => {
    const pieces = curvePieces([0, 5, 10, 5, 74, 40], 0, 3, "RIGHT", 24);
    expect([...pieces]).toEqual([
      0, 5, 0, 5, 10, 5, 10, 5, 10, 5, 42, 5, 42, 40, 74, 40,
    ]);
  });

  it("names the bend rule and its control in the result", () => {
    const r = levelLayout([node("a")], [], { bendControl: 30 });
    expect(r.bend).toEqual({ shape: "curve", control: 30 });
    expect(levelLayout([node("a")], []).bend.control).toBe(24);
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

/** Crossings counted from the drawn points: a segment edges share counts once. */
function drawnCrossings(
  r: LevelLayoutResult,
  nodes: LevelNode[],
  edges: LevelEdge[],
): number {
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
  const unique = [...new Set(segs.map((s) => s.join(",")))].map((s) =>
    s.split(",").map(Number),
  );
  let drawn = 0;
  for (let i = 0; i < unique.length; i += 1) {
    for (let j = i + 1; j < unique.length; j += 1) {
      if (unique[i][0] !== unique[j][0]) continue;
      const d = (unique[i][1] - unique[j][1]) * (unique[i][2] - unique[j][2]);
      if (d < 0) drawn += 1;
    }
  }
  return drawn;
}
