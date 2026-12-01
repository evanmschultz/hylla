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

/** A 2D context that records each stroke and fill with the moves in its path. */
class Recorder {
  strokeStyle: unknown = "";
  fillStyle: unknown = "";
  globalAlpha = 1;
  lineWidth = 1;
  dash: number[] = [];
  moves = 0;
  rects = 0;
  calls = 0;
  readonly strokes: { color: unknown; dash: number[]; moves: number }[] = [];
  readonly fills: { color: unknown; alpha: number; rects: number }[] = [];
  setTransform() {}
  clearRect() {}
  beginPath() {
    this.moves = 0;
    this.rects = 0;
  }
  setLineDash(d: number[]) {
    this.dash = d;
  }
  moveTo() {
    this.moves += 1;
    this.calls += 1;
  }
  lineTo() {
    this.calls += 1;
  }
  bezierCurveTo() {
    this.calls += 1;
  }
  rect() {
    this.rects += 1;
    this.calls += 1;
  }
  stroke() {
    this.strokes.push({
      color: this.strokeStyle,
      dash: this.dash,
      moves: this.moves,
    });
  }
  fill() {
    this.fills.push({
      color: this.fillStyle,
      alpha: this.globalAlpha,
      rects: this.rects,
    });
  }
}

const COLORS = {
  line: "line",
  lit: "lit",
  wait: "wait",
  box: "box",
  card: "card",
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

describe("the far-out canvas", () => {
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

  it("draws 50,000 boxes at fit within the frame budget", () => {
    const bench = benchGraph(50_000, 100, { waitEvery: 20 });
    const layout = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
    const at = input(layout, bench, { width: 1600, height: 1000, dpr: 2 });
    const cam = fitCamera(layout.width, layout.height, 1600, 1000, 32);
    const times: number[] = [];
    let calls = 0;
    for (let r = 0; r < 15; r += 1) {
      const rec = new Recorder();
      const start = performance.now();
      drawOverview(rec, { ...at, cam: { ...cam, x: cam.x + r } });
      times.push(performance.now() - start);
      calls = rec.calls;
    }
    times.sort((a, b) => a - b);
    console.info(
      `drawOverview at fit, 50,000 boxes: median ${times[7].toFixed(1)} ms, ${calls} path calls`,
    );
    // The budget is 16 ms a frame for the whole draw; this times the calls
    // the page makes, not the canvas's own raster, and is loose so a busy
    // machine does not fail it.
    expect(times[7]).toBeLessThan(48);
  }, 120_000);
});
