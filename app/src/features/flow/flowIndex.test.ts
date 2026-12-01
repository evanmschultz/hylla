import { describe, expect, it } from "vitest";
import { benchGraph } from "./benchGraph";
import {
  buildFlowIndex,
  edgeRun,
  type FlowLayout,
  flowIndexParts,
  joinFlowIndex,
  nodeAtPoint,
  queryVisible,
} from "./flowIndex";
import type { Rect } from "./flowView";
import { levelLayout } from "./layout/levelLayout";

/** Everything that touches rect, found by looking at every item. */
function bruteForce(
  layout: FlowLayout,
  width: ArrayLike<number>,
  height: ArrayLike<number>,
  rect: Rect,
) {
  const touches = (x0: number, y0: number, x1: number, y1: number) =>
    x0 <= rect.x1 && x1 >= rect.x0 && y0 <= rect.y1 && y1 >= rect.y0;
  const nodes: number[] = [];
  for (let i = 0; i < layout.x.length; i += 1) {
    if (
      touches(
        layout.x[i],
        layout.y[i],
        layout.x[i] + width[i],
        layout.y[i] + height[i],
      )
    )
      nodes.push(i);
  }
  const box = (pts: ArrayLike<number>, from: number, to: number) => {
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (let p = from; p < to; p += 1) {
      x0 = Math.min(x0, pts[2 * p]);
      x1 = Math.max(x1, pts[2 * p]);
      y0 = Math.min(y0, pts[2 * p + 1]);
      y1 = Math.max(y1, pts[2 * p + 1]);
    }
    return touches(x0, y0, x1, y1);
  };
  const edges: number[] = [];
  for (let k = 0; k < layout.pointStart.length - 1; k += 1) {
    const run = edgeRun(layout, k);
    if (run !== null && box(layout.points, run[0], run[1])) edges.push(k);
  }
  const trunks: number[] = [];
  for (let t = 0; t < layout.trunkStart.length - 1; t += 1) {
    const from = layout.trunkStart[t];
    const to = layout.trunkStart[t + 1];
    if (to - from >= 2 && box(layout.trunkPoints, from, to)) trunks.push(t);
  }
  return { nodes, edges, trunks };
}

const sorted = (xs: readonly number[]) => [...xs].sort((a, b) => a - b);

describe("the visible set", () => {
  it("finds exactly what touches the view, looking at few runs, on 50,000 boxes", () => {
    const bench = benchGraph(50_000, 100);
    const layout = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
    const index = buildFlowIndex(layout, bench.width, bench.height);
    // A 1600 by 1000 view round the middle box, as a screen at zoom 1 shows.
    const mx = layout.x[25_000];
    const my = layout.y[25_000];
    const views: Rect[] = [
      { x0: mx - 800, y0: my - 500, x1: mx + 800, y1: my + 500 },
      { x0: -50, y0: -50, x1: 900, y1: 700 },
      {
        x0: layout.width - 500,
        y0: layout.height - 400,
        x1: layout.width + 100,
        y1: layout.height + 100,
      },
      {
        x0: layout.width * 0.2,
        y0: layout.height * 0.1,
        x1: layout.width * 0.2 + 5000,
        y1: layout.height * 0.1 + 3000,
      },
    ];
    let found = 0;
    for (const view of views) {
      const got = queryVisible(index, view);
      const want = bruteForce(layout, bench.width, bench.height, view);
      expect(sorted(got.nodes)).toEqual(want.nodes);
      expect(sorted(got.edges)).toEqual(want.edges);
      expect(sorted(got.trunks)).toEqual(want.trunks);
      found += got.nodes.length;
    }
    expect(found).toBeGreaterThan(0);

    const view = queryVisible(index, views[0]);
    expect(view.nodes.length).toBeGreaterThan(10);
    // Its cost is the runs it looks at, near what it finds, never a scan of
    // the drawing; its time is in the opt-in bench.
    const runs = view.edges.length + view.trunks.length;
    expect(runs).toBeGreaterThan(0);
    expect(index.scanned).toBeLessThanOrEqual(4 * runs + 64);
    // And the bands and boxes it looks at, near the boxes it finds: a scan
    // of every box would look at 50,000.
    expect(index.visited).toBeLessThanOrEqual(4 * view.nodes.length + 128);
  }, 120_000);

  it("keeps a query in one slab cheap when one run there spans the whole flow across", () => {
    const bench = benchGraph(50_000, 100);
    const base = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
    // One edge's run stretched from the top of the drawing to its bottom, as
    // a wait edge on the top fallback row or a long gap curve can be.
    const k = base.route.findIndex((_, e) => {
      const run = edgeRun(base, e);
      return run !== null && run[1] - run[0] >= 2;
    });
    const run = edgeRun(base, k) as [number, number];
    const points = base.points.slice();
    points[2 * run[0] + 1] = 0;
    points[2 * (run[1] - 1) + 1] = base.height;
    const layout: FlowLayout = { ...base, points };
    const index = buildFlowIndex(layout, bench.width, bench.height);
    // A small view in that run's slab, far down the drawing.
    const ax = points[2 * run[0]];
    const view: Rect = {
      x0: ax - 200,
      y0: base.height * 0.8,
      x1: ax + 600,
      y1: base.height * 0.8 + 500,
    };
    const got = queryVisible(index, view);
    const want = bruteForce(layout, bench.width, bench.height, view);
    expect(sorted(got.edges)).toEqual(want.edges);
    expect(sorted(got.trunks)).toEqual(want.trunks);
    expect(got.edges).toContain(k);
    const found = got.edges.length + got.trunks.length;
    // A slab scan would look at every run of the slab: thousands here.
    expect(index.scanned).toBeLessThanOrEqual(4 * found + 64);
  }, 120_000);

  it("lists boxes level by level, and across within a level", () => {
    const bench = benchGraph(300, 6);
    const layout = levelLayout(bench.graph);
    const index = buildFlowIndex(layout, bench.width, bench.height);
    const got = queryVisible(index, { x0: -1e9, y0: -1e9, x1: 1e9, y1: 1e9 });
    expect(got.nodes).toHaveLength(300);
    for (let j = 1; j < got.nodes.length; j += 1) {
      const a = got.nodes[j - 1];
      const b = got.nodes[j];
      const order =
        layout.level[a] - layout.level[b] ||
        layout.y[a] - layout.y[b] ||
        layout.x[a] - layout.x[b];
      expect(order).toBeLessThan(0);
    }
  });

  it("finds the blocks that touch the view", () => {
    const bench = benchGraph(400, 5);
    const layout = levelLayout(bench.graph, { blockHeader: 28 });
    const index = buildFlowIndex(layout, bench.width, bench.height);
    const blocks = layout.blockStart.length - 1;
    expect(
      queryVisible(index, { x0: -1e9, y0: -1e9, x1: 1e9, y1: 1e9 }).blocks,
    ).toHaveLength(blocks);
    expect(
      queryVisible(index, { x0: -1e9, y0: -1e9, x1: -1e8, y1: -1e8 }).blocks,
    ).toHaveLength(0);
  });

  it("finds every edge and trunk in an index joined again from parts an earlier one queried", () => {
    const bench = benchGraph(400, 8);
    const layout = levelLayout(bench.graph);
    const parts = flowIndexParts(
      buildFlowIndex(layout, bench.width, bench.height),
    );
    const all: Rect = { x0: -1e9, y0: -1e9, x1: 1e9, y1: 1e9 };
    const first = joinFlowIndex(parts, layout, bench.width, bench.height);
    queryVisible(first, all);
    queryVisible(first, { x0: 0, y0: 0, x1: 300, y1: 300 });
    queryVisible(first, { x0: 200, y0: 100, x1: 900, y1: 700 });
    const again = joinFlowIndex(parts, layout, bench.width, bench.height);
    const want = bruteForce(layout, bench.width, bench.height, all);
    for (let q = 0; q < 3; q += 1) {
      const got = queryVisible(again, all);
      expect(sorted(got.edges)).toEqual(want.edges);
      expect(sorted(got.trunks)).toEqual(want.trunks);
    }
  });

  it("reads a DOWN layout with the axes swapped", () => {
    const bench = benchGraph(500, 8);
    const layout = levelLayout(bench.graph, { direction: "DOWN" });
    const index = buildFlowIndex(layout, bench.width, bench.height);
    const view = { x0: 100, y0: 100, x1: 900, y1: 700 };
    const got = queryVisible(index, view);
    const want = bruteForce(layout, bench.width, bench.height, view);
    expect(sorted(got.nodes)).toEqual(want.nodes);
    expect(sorted(got.edges)).toEqual(want.edges);
  });
});

describe("the box at a point", () => {
  it("takes the box that holds the point, else the nearest within reach, ties to the one drawn on top", () => {
    const bench = benchGraph(12, 3);
    const base = levelLayout(bench.graph, {});
    const right = base.direction === "RIGHT";
    const across = (i: number) => (right ? base.y[i] : base.x[i]);
    const size = (i: number) => (right ? bench.height[i] : bench.width[i]);
    const first = [...Array(base.x.length).keys()]
      .filter((i) => base.level[i] === 0)
      .sort((p, q) => across(p) - across(q));
    const [a, b] = first;
    // The two neighbours 1 unit apart; a reach of 2 takes in both.
    const moved = (right ? base.y : base.x).slice();
    moved[b] = across(a) + size(a) + 1;
    const layout = right ? { ...base, y: moved } : { ...base, x: moved };
    const index = buildFlowIndex(layout, bench.width, bench.height);
    const point = (i: number, at: number): [number, number] => {
      const along = right
        ? layout.x[i] + bench.width[i] / 2
        : layout.y[i] + bench.height[i] / 2;
      return right ? [along, at] : [at, along];
    };
    // Inside each, half a unit off the side that faces the other.
    expect(nodeAtPoint(index, ...point(b, moved[b] + 0.5), 2)).toBe(b);
    expect(nodeAtPoint(index, ...point(a, moved[a] + size(a) - 0.5), 2)).toBe(
      a,
    );
    // In the gap, nearer one: that one.
    expect(nodeAtPoint(index, ...point(a, moved[a] + size(a) + 0.25), 2)).toBe(
      a,
    );
    expect(nodeAtPoint(index, ...point(b, moved[b] - 0.25), 2)).toBe(b);
    // Halfway: the one drawn on top.
    const mid = moved[a] + size(a) + 0.5;
    expect(
      nodeAtPoint(index, ...point(a, mid), 2, (i) => (i === b ? 1 : 0)),
    ).toBe(b);
    expect(
      nodeAtPoint(index, ...point(a, mid), 2, (i) => (i === a ? 1 : 0)),
    ).toBe(a);
    // Past the reach: none.
    expect(nodeAtPoint(index, ...point(a, moved[a] - 3), 2)).toBe(-1);
  });
});
