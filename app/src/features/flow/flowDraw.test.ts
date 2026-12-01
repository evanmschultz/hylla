import { describe, expect, it } from "vitest";
import { benchGraph } from "./benchGraph";
import {
  drawOverview,
  edgeNotes,
  edgeNotesText,
  edgeStyle,
  type OverviewInput,
  STRAIGHT_DASH,
  selfLoops,
} from "./flowDraw";
import { buildFlowIndex, type FlowLayout, queryVisible } from "./flowIndex";
import { fitCamera } from "./flowView";
import { EdgeRoute, levelLayout } from "./layout/levelLayout";

type Rect4 = [x: number, y: number, w: number, h: number];

/** A 2D context that records each stroke and fill with what its path holds. */
class Recorder {
  strokeStyle: unknown = "";
  fillStyle: unknown = "";
  globalAlpha = 1;
  lineWidth = 1;
  dash: number[] = [];
  moves = 0;
  lines = 0;
  curves = 0;
  boxes: Rect4[] = [];
  /** Every path call, so a test can count the work of a frame. */
  calls = 0;
  readonly strokes: {
    color: unknown;
    dash: number[];
    width: number;
    moves: number;
    lines: number;
    curves: number;
    boxes: Rect4[];
  }[] = [];
  readonly fills: {
    color: unknown;
    alpha: number;
    rects: number;
    boxes: Rect4[];
  }[] = [];
  setTransform() {}
  clearRect() {}
  beginPath() {
    this.moves = 0;
    this.lines = 0;
    this.curves = 0;
    this.boxes = [];
  }
  setLineDash(d: number[]) {
    this.dash = d;
  }
  moveTo() {
    this.moves += 1;
    this.calls += 1;
  }
  lineTo() {
    this.lines += 1;
    this.calls += 1;
  }
  bezierCurveTo() {
    this.curves += 1;
    this.calls += 1;
  }
  rect(x: number, y: number, w: number, h: number) {
    this.boxes.push([x, y, w, h]);
    this.calls += 1;
  }
  stroke() {
    this.strokes.push({
      color: this.strokeStyle,
      dash: this.dash,
      width: this.lineWidth,
      moves: this.moves,
      lines: this.lines,
      curves: this.curves,
      boxes: this.boxes,
    });
  }
  fill() {
    this.fills.push({
      color: this.fillStyle,
      alpha: this.globalAlpha,
      rects: this.boxes.length,
      boxes: this.boxes,
    });
  }
}

const COLORS = {
  line: "line",
  lit: "lit",
  wait: "wait",
  box: "box",
  card: "card",
  selected: "selected",
  pinned: "pinned",
  tone: {
    blue: "blue",
    red: "red",
    green: "green",
    cyan: "cyan",
    yellow: "yellow",
    magenta: "magenta",
  },
};

function input(
  layout: FlowLayout,
  bench: ReturnType<typeof benchGraph>,
  more: Partial<OverviewInput> = {},
): OverviewInput {
  const index = buildFlowIndex(layout, bench.width, bench.height);
  return {
    index,
    nodes: bench.nodes,
    edges: bench.edges,
    lit: null,
    litEdges: [],
    dimmed: false,
    selected: null,
    pinned: null,
    loops: selfLoops(index),
    cam: fitCamera(layout.width, layout.height, 1200, 800, 32),
    width: 1200,
    height: 800,
    dpr: 1,
    remPx: 16,
    colors: COLORS,
    ...more,
  };
}

describe("edge notes", () => {
  it("says what the engine drew straight and what it could not draw, in plain words", () => {
    expect(edgeNotesText({ straight: 3, notDrawn: 1 })).toBe(
      "3 edges drawn straight; 1 not drawn",
    );
    expect(edgeNotesText({ straight: 1, notDrawn: 0 })).toBe(
      "1 edge drawn straight",
    );
    expect(edgeNotesText({ straight: 0, notDrawn: 2 })).toBe(
      "2 edges not drawn",
    );
    expect(edgeNotesText({ straight: 0, notDrawn: 0 })).toBe("");
  });

  it("takes the engine's own counts", () => {
    const layout = levelLayout(
      [
        { id: "a", width: 100, height: 40 },
        { id: "b", width: 100, height: 40 },
      ],
      [
        { id: "ab", upper: "a", lower: "b", kind: "level" },
        { id: "gone", upper: "a", lower: "nobody", kind: "level" },
      ],
    );
    expect(edgeNotes({ ...layout, unrouted: 2, waitsDirect: 1 })).toEqual({
      straight: 3,
      notDrawn: 1,
    });
  });

  it("styles an unrouted edge and a wait edge with no free route as straight", () => {
    expect(edgeStyle(EdgeRoute.unrouted, "level")).toBe("straight");
    expect(edgeStyle(EdgeRoute.waitDirect, "wait")).toBe("waitStraight");
    expect(edgeStyle(EdgeRoute.wait, "wait")).toBe("wait");
    expect(edgeStyle(EdgeRoute.routed, "level")).toBe("line");
  });
});

describe("self loops", () => {
  it("draws an edge from a box to itself as a loop outside the box's far side", () => {
    for (const direction of ["RIGHT", "DOWN"] as const) {
      const nodes = [
        { id: "a", width: 120, height: 40 },
        { id: "b", width: 120, height: 40 },
      ];
      const layout = levelLayout(
        nodes,
        [
          { id: "ab", upper: "a", lower: "b", kind: "level" },
          { id: "aa", upper: "a", lower: "a", kind: "level" },
        ],
        { direction },
      );
      const index = buildFlowIndex(layout, [120, 120], [40, 40]);
      const loops = selfLoops(index);
      expect([...loops.keys()]).toEqual([1]);
      const loop = loops.get(1);
      if (loop === undefined) throw new Error("no loop");
      const right = direction === "RIGHT";
      const far = right ? layout.x[0] + 120 : layout.y[0] + 40;
      // Both ends on the far side, and the curve beyond it.
      expect(right ? loop.x0 : loop.y0).toBe(far);
      expect(right ? loop.x1 : loop.y1).toBe(far);
      expect(right ? loop.c1x : loop.c1y).toBeGreaterThan(far);
      expect(right ? loop.y0 : loop.x0).not.toBe(right ? loop.y1 : loop.x1);
    }
  });
});

describe("self loops from the engine's mark", () => {
  it("finds every loop on boxes of fractional size, where a centre's sum is not exact", () => {
    const count = 40;
    const nodes = Array.from({ length: count }, (_, i) => ({
      id: `n${i}`,
      width: 100.1 + i * 0.37,
      height: 30.3 + i * 0.13,
    }));
    const edges = [
      ...nodes.slice(1).map((n, i) => ({
        id: `e${i}`,
        upper: nodes[i].id,
        lower: n.id,
        kind: "level" as const,
      })),
      ...nodes.map((n) => ({
        id: `self-${n.id}`,
        upper: n.id,
        lower: n.id,
        kind: "level" as const,
      })),
    ];
    const layout = levelLayout(nodes, edges);
    const index = buildFlowIndex(
      layout,
      nodes.map((n) => n.width),
      nodes.map((n) => n.height),
    );
    const loops = selfLoops(index);
    expect(loops.size).toBe(count);
    for (let i = 0; i < count; i += 1) {
      const loop = loops.get(count - 1 + i);
      if (loop === undefined) throw new Error(`no loop on n${i}`);
      // Its ends sit on its own box's far side.
      expect(loop.x0).toBeCloseTo(layout.x[i] + nodes[i].width, 9);
    }
  });
});

describe("the far-out canvas", () => {
  it("draws an edge it counts as straight as straight lines, on the canvas and when lit", () => {
    const bench = benchGraph(400, 8);
    const base = levelLayout(bench.graph);
    // A routed edge with a gap step, which a bend would draw as a curve.
    const k = base.route.findIndex((r, e) => {
      if (r !== EdgeRoute.routed || base.trunkOf[e] >= 0) return false;
      const from = base.pointStart[e];
      const to = base.pointStart[e + 1];
      for (let p = from; p + 1 < to; p += 1) {
        if (
          base.points[2 * p] !== base.points[2 * p + 2] &&
          base.points[2 * p + 1] !== base.points[2 * p + 3]
        )
          return true;
      }
      return false;
    });
    expect(k).toBeGreaterThanOrEqual(0);
    const route = base.route.slice();
    route[k] = EdgeRoute.unrouted;
    const layout = { ...base, route };
    const points = layout.pointStart[k + 1] - layout.pointStart[k];
    // Near enough that every other line bends.
    const near = { cam: { k: 1, x: 0, y: 0 }, width: 1e6, height: 1e6 };
    const rec = new Recorder();
    drawOverview(rec, input(layout, bench, near));
    const dashed = rec.strokes.filter(
      (s) => s.color === "line" && s.dash.join() === STRAIGHT_DASH.join(),
    );
    expect(dashed).toHaveLength(1);
    expect(dashed[0]).toMatchObject({
      moves: 1,
      lines: points - 1,
      curves: 0,
    });
    expect(rec.strokes.some((s) => s.curves > 0)).toBe(true);
    const lit = new Recorder();
    drawOverview(lit, input(layout, bench, { ...near, litEdges: [k] }));
    expect(lit.strokes.find((s) => s.color === "lit")).toMatchObject({
      moves: 1,
      lines: points - 1,
      curves: 0,
    });
  });

  it("keeps the selected, the pinned and the lit boxes in sight at fit: drawn last, in their colours, at least a quarter rem", () => {
    const bench = benchGraph(200, 5);
    const layout = levelLayout(bench.graph);
    const k = 0.01;
    const rec = new Recorder();
    drawOverview(
      rec,
      input(layout, bench, {
        cam: { k, x: 0, y: 0 },
        selected: "n5",
        pinned: "n7",
        lit: new Set(["n9"]),
      }),
    );
    // A quarter of a 16 px rem, in layout px at this zoom.
    const least = 16 / 4 / k;
    const centred = (i: number) => (b: Rect4) =>
      Math.abs(b[0] + b[2] / 2 - (layout.x[i] + bench.width[i] / 2)) < 1e-6 &&
      Math.abs(b[1] + b[3] / 2 - (layout.y[i] + bench.height[i] / 2)) < 1e-6 &&
      b[2] >= least - 1e-6 &&
      b[3] >= least - 1e-6;
    const fillOf = (i: number) =>
      rec.fills.findIndex((f) => f.boxes.some(centred(i)));
    const plain = rec.fills.reduce(
      (last, f, j) => (f.boxes.every((b) => b[2] < least) ? j : last),
      -1,
    );
    expect(plain).toBeGreaterThanOrEqual(0);
    for (const i of [5, 7, 9]) expect(fillOf(i)).toBeGreaterThan(plain);
    expect(rec.fills[fillOf(9)].color).toBe("lit");
    const ring = (color: string, i: number) =>
      rec.strokes.find(
        (s) =>
          s.color === color &&
          s.boxes.some(
            (b) =>
              Math.abs(b[0] + b[2] / 2 - (layout.x[i] + bench.width[i] / 2)) <
                1e-6 &&
              Math.abs(b[1] + b[3] / 2 - (layout.y[i] + bench.height[i] / 2)) <
                1e-6 &&
              b[2] > least,
          ),
      );
    expect(ring("selected", 5)).toBeDefined();
    expect(ring("pinned", 7)).toBeDefined();
    expect(ring("selected", 7)).toBeUndefined();
  });

  it("draws straight edges in their own dash-dot, and every lit edge whose trunk is in view", () => {
    const bench = benchGraph(400, 8);
    const base = levelLayout(bench.graph);
    const route = base.route.slice();
    const straight = route.indexOf(EdgeRoute.routed);
    route[straight] = EdgeRoute.unrouted;
    const layout = { ...base, route };
    const rec = new Recorder();
    drawOverview(rec, input(layout, bench));
    const dashed = rec.strokes.filter(
      (s) =>
        s.dash.join() ===
        STRAIGHT_DASH.map(
          (d) => d / fitCamera(layout.width, layout.height, 1200, 800, 32).k,
        ).join(),
    );
    expect(dashed.map((s) => s.moves)).toContain(1);

    // A lit edge on a trunk, its own points out of view, its trunk in view.
    const k = layout.trunkOf.findIndex((t) => t >= 0);
    expect(k).toBeGreaterThanOrEqual(0);
    const t = layout.trunkOf[k];
    const from = layout.trunkStart[t];
    const x = layout.trunkPoints[2 * from];
    const y = layout.trunkPoints[2 * from + 1];
    // A camera at zoom 1 on the trunk's first point; the edge's own end lies further on.
    const lit = new Recorder();
    const cam = { k: 1, x: 2 - x, y: 2 - y };
    const own = layout.points[2 * layout.pointStart[k]];
    expect(Math.abs(own - x)).toBeGreaterThan(0);
    const at = input(layout, bench, {
      cam,
      width: 4,
      height: 4,
      litEdges: [k],
    });
    const view = { x0: x - 2, y0: y - 2, x1: x + 2, y1: y + 2 };
    expect(queryVisible(at.index, view).edges).not.toContain(k);
    expect(queryVisible(at.index, view).trunks).toContain(t);
    drawOverview(lit, at);
    const litStroke = lit.strokes.find((s) => s.color === "lit");
    expect(litStroke?.moves).toBe(1);
  });

  it("draws a box under a third of a rem as one fill in its tone, a larger one as a card under it", () => {
    const bench = benchGraph(200, 5);
    const layout = levelLayout(bench.graph);
    const far = new Recorder();
    drawOverview(far, input(layout, bench, { cam: { k: 0.01, x: 0, y: 0 } }));
    expect(far.fills.some((f) => f.color === "card")).toBe(false);
    expect(far.fills.reduce((n, f) => n + f.rects, 0)).toBe(200);
    const near = new Recorder();
    drawOverview(
      near,
      input(layout, bench, {
        cam: { k: 0.5, x: 0, y: 0 },
        width: 1e6,
        height: 1e6,
      }),
    );
    expect(
      near.fills
        .filter((f) => f.color === "card")
        .reduce((n, f) => n + f.rects, 0),
    ).toBe(200);
  });

  it("draws 50,000 boxes at fit in a handful of paths, one call per point or box", () => {
    const bench = benchGraph(50_000, 100, { waitEvery: 20 });
    const layout = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
    const rec = new Recorder();
    drawOverview(
      rec,
      input(layout, bench, { width: 1600, height: 1000, dpr: 2 }),
    );
    // One stroke per edge style and one for the lit edges; one fill per
    // colour and strength, never one per box. Its time is in the opt-in bench.
    expect(rec.strokes).toHaveLength(5);
    const colours = Object.keys(COLORS.tone).length + 2;
    expect(rec.fills.length).toBeLessThanOrEqual(2 + 6 * colours);
    const pointPairs = (layout.points.length + layout.trunkPoints.length) / 2;
    expect(rec.calls).toBeLessThanOrEqual(50_000 + pointPairs);
    expect(rec.fills.reduce((n, f) => n + f.rects, 0)).toBe(50_000);
  }, 120_000);
});
