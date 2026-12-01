import { describe, expect, it } from "vitest";
import { benchGraph } from "./benchGraph";
import {
  drawOverview,
  EDGE_DASH,
  type EdgeStyle,
  edgeNotes,
  edgeNotesText,
  edgeStyle,
  FLAT_DASH,
  keyStyles,
  type OverviewInput,
  REVERSED_DASH,
  STRAIGHT_DASH,
  selfLoops,
  straightEnds,
  WAIT_DASH,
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
  /** The points the path moves and draws to. */
  pts: [number, number][] = [];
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
    pts: [number, number][];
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
    this.pts = [];
  }
  setLineDash(d: number[]) {
    this.dash = d;
  }
  moveTo(x: number, y: number) {
    this.moves += 1;
    this.calls += 1;
    this.pts.push([x, y]);
  }
  lineTo(x: number, y: number) {
    this.lines += 1;
    this.calls += 1;
    this.pts.push([x, y]);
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
      pts: this.pts,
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
    straight: straightEnds(index),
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
    expect(edgeNotesText({ straight: 3, flat: 0, notDrawn: 1 })).toBe(
      "3 edges drawn straight; 1 not drawn",
    );
    expect(edgeNotesText({ straight: 1, flat: 0, notDrawn: 0 })).toBe(
      "1 edge drawn straight",
    );
    expect(edgeNotesText({ straight: 0, flat: 0, notDrawn: 2 })).toBe(
      "2 edges not drawn",
    );
    expect(edgeNotesText({ straight: 0, flat: 0, notDrawn: 0 })).toBe("");
  });

  it("names the edges within one level and their long dashes, so none is silent", () => {
    expect(edgeNotesText({ straight: 0, flat: 1, notDrawn: 0 })).toBe(
      "1 edge within one level, in long dashes",
    );
    expect(edgeNotesText({ straight: 0, flat: 2, notDrawn: 0 })).toBe(
      "2 edges within one level, in long dashes",
    );
    expect(edgeNotesText({ straight: 3, flat: 2, notDrawn: 1 })).toBe(
      "3 edges drawn straight; 2 within one level, in long dashes; 1 not drawn",
    );
    expect(edgeNotesText({ straight: 0, flat: 2, notDrawn: 1 })).toBe(
      "2 edges within one level, in long dashes; 1 not drawn",
    );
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
      flat: 0,
      notDrawn: 1,
    });
  });

  it("counts an edge whose two ends share a level", () => {
    const layout = levelLayout(
      ["a", "b", "c"].map((id) => ({ id, width: 100, height: 40, level: 0 })),
      [
        { id: "ac", upper: "a", lower: "c", kind: "level" },
        { id: "ab", upper: "a", lower: "b", kind: "level" },
      ],
    );
    expect([...layout.route]).toEqual([EdgeRoute.flat, EdgeRoute.flat]);
    expect(edgeNotes(layout)).toEqual({ straight: 0, flat: 2, notDrawn: 0 });
  });

  it("styles an unrouted edge and a wait edge with no free route as straight", () => {
    expect(edgeStyle(EdgeRoute.unrouted, "level")).toBe("straight");
    expect(edgeStyle(EdgeRoute.waitDirect, "wait")).toBe("waitStraight");
    expect(edgeStyle(EdgeRoute.wait, "wait")).toBe("wait");
    expect(edgeStyle(EdgeRoute.routed, "level")).toBe("line");
  });

  it("styles an edge within one level as flat, a style of its own", () => {
    expect(edgeStyle(EdgeRoute.flat, "level")).toBe("flat");
  });

  it("styles an edge against the flow as reversed, a style of its own", () => {
    expect(edgeStyle(EdgeRoute.reversed, "level")).toBe("reversed");
  });

  it("gives every drawn edge style a dash rhythm a person tells apart at a glance", () => {
    const drawn: EdgeStyle[] = ["line", "wait", "flat", "reversed", "straight"];
    // Apart: one solid and one dashed; a different count of dashes in each
    // repeat; or a longest dash or a repeat at least half again as long.
    const apart = (a: readonly number[], b: readonly number[]) => {
      if (a.length === 0 || b.length === 0) return a.length !== b.length;
      if (a.length !== b.length) return true;
      const dash = (d: readonly number[]) =>
        Math.max(...d.filter((_, i) => i % 2 === 0));
      const repeat = (d: readonly number[]) => d.reduce((s, v) => s + v, 0);
      const ratio = (x: number, y: number) => Math.max(x, y) / Math.min(x, y);
      return (
        ratio(dash(a), dash(b)) >= 1.5 || ratio(repeat(a), repeat(b)) >= 1.5
      );
    };
    for (let i = 0; i < drawn.length; i += 1) {
      for (let j = i + 1; j < drawn.length; j += 1) {
        expect(
          apart(EDGE_DASH[drawn[i]], EDGE_DASH[drawn[j]]),
          `${drawn[i]} and ${drawn[j]}`,
        ).toBe(true);
      }
    }
    // Two dashes as near as 9 4 and 8 3 are not apart.
    expect(apart([9, 4], [8, 3])).toBe(false);
    // A wait edge with no free route keeps the dash-dot, in the wait hue.
    expect(EDGE_DASH.waitStraight).toEqual(EDGE_DASH.straight);
  });
});

describe("the key", () => {
  const layoutOf = (routes: number[]) =>
    ({
      route: Int32Array.from(routes),
      trunkStart: Uint32Array.of(0),
    }) as never;

  it("lists only the edge styles the graph draws, in a fixed order", () => {
    expect(
      keyStyles(layoutOf([EdgeRoute.routed]), [{ kind: "level" }]),
    ).toEqual(["line"]);
    expect(
      keyStyles(layoutOf([EdgeRoute.flat, EdgeRoute.wait, EdgeRoute.routed]), [
        { kind: "level" },
        { kind: "wait" },
        { kind: "level" },
      ]),
    ).toEqual(["line", "wait", "flat"]);
    expect(
      keyStyles(layoutOf([EdgeRoute.waitDirect]), [{ kind: "wait" }]),
    ).toEqual(["wait", "straight"]);
    expect(
      keyStyles(layoutOf([EdgeRoute.dropped]), [{ kind: "level" }]),
    ).toEqual([]);
    expect(
      keyStyles(
        layoutOf([
          EdgeRoute.unrouted,
          EdgeRoute.reversed,
          EdgeRoute.flat,
          EdgeRoute.wait,
          EdgeRoute.routed,
        ]),
        [
          { kind: "level" },
          { kind: "level" },
          { kind: "level" },
          { kind: "wait" },
          { kind: "level" },
        ],
      ),
    ).toEqual(["line", "wait", "flat", "reversed", "straight"]);
  });

  it("keys an edge against the flow as its own style, never as a plain line", () => {
    expect(
      keyStyles(layoutOf([EdgeRoute.reversed]), [{ kind: "level" }]),
    ).toEqual(["reversed"]);
  });

  it("counts a trunk as a plain line", () => {
    const layout = {
      route: Int32Array.of(EdgeRoute.wait),
      trunkStart: Uint32Array.of(0, 4),
    } as never;
    expect(keyStyles(layout, [{ kind: "wait" }])).toEqual(["line", "wait"]);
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
  });

  it("rings the selected box once and the pinned box twice, the primary ring outside, in rem", () => {
    const bench = benchGraph(200, 5);
    const layout = levelLayout(bench.graph);
    const k = 0.01;
    const remPx = 20;
    const rec = new Recorder();
    drawOverview(
      rec,
      input(layout, bench, {
        cam: { k, x: 0, y: 0 },
        remPx,
        selected: "n5",
        pinned: "n7",
        lit: new Set(["n7"]),
      }),
    );
    const least = remPx / 4 / k;
    const width = remPx / 8 / k;
    const gap = remPx / 16 / k;
    const ringsOf = (i: number) =>
      rec.strokes.filter((s) =>
        s.boxes.some(
          (b) =>
            Math.abs(b[0] + b[2] / 2 - (layout.x[i] + bench.width[i] / 2)) <
              1e-6 &&
            Math.abs(b[1] + b[3] / 2 - (layout.y[i] + bench.height[i] / 2)) <
              1e-6 &&
            b[2] > least,
        ),
      );
    const side = (i: number) => Math.max(bench.width[i], least);
    // The selected box: one ring in the text colour, a gap off the box.
    const selected = ringsOf(5);
    expect(selected.map((s) => s.color)).toEqual(["selected"]);
    expect(selected[0].width).toBeCloseTo(width, 9);
    expect(selected[0].boxes[0][2]).toBeCloseTo(
      side(5) + 2 * (gap + width / 2),
      6,
    );
    // The pinned box, lit: that ring, then the primary ring just outside it,
    // so the lit fill never hides it.
    const pinned = ringsOf(7);
    expect(pinned.map((s) => s.color)).toEqual(["selected", "pinned"]);
    for (const s of pinned) expect(s.width).toBeCloseTo(width, 9);
    expect(pinned[1].boxes[0][2] - pinned[0].boxes[0][2]).toBeCloseTo(
      2 * width,
      6,
    );
    // Selected and pinned at once: the pinned box's two rings, no third.
    const both = new Recorder();
    drawOverview(
      both,
      input(layout, bench, {
        cam: { k, x: 0, y: 0 },
        remPx,
        selected: "n7",
        pinned: "n7",
      }),
    );
    expect(
      both.strokes.filter(
        (s) => s.color === "selected" || s.color === "pinned",
      ),
    ).toHaveLength(2);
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

  it("draws an edge within one level straight, in long dashes of its own", () => {
    const bench = benchGraph(400, 8);
    const base = levelLayout(bench.graph);
    const route = base.route.slice();
    const flat = route.indexOf(EdgeRoute.routed);
    route[flat] = EdgeRoute.flat;
    const layout = { ...base, route };
    const points = layout.pointStart[flat + 1] - layout.pointStart[flat];
    const near = { cam: { k: 1, x: 0, y: 0 }, width: 1e6, height: 1e6 };
    const rec = new Recorder();
    drawOverview(rec, input(layout, bench, near));
    const dashed = rec.strokes.filter(
      (s) => s.color === "line" && s.dash.join() === FLAT_DASH.join(),
    );
    expect(dashed).toHaveLength(1);
    expect(dashed[0]).toMatchObject({
      moves: 1,
      lines: points - 1,
      curves: 0,
    });
    expect(FLAT_DASH.join()).not.toBe(STRAIGHT_DASH.join());
    // A wait edge is dotted: an edge within one level never looks like one.
    expect(FLAT_DASH.join()).not.toBe(WAIT_DASH.join());
    expect(FLAT_DASH[0]).toBeGreaterThan(2 * WAIT_DASH[0]);
  });

  it("draws an edge against the flow in its own dashes, as the page does", () => {
    const bench = benchGraph(400, 8);
    const base = levelLayout(bench.graph);
    const route = base.route.slice();
    const reversed = route.indexOf(EdgeRoute.routed);
    route[reversed] = EdgeRoute.reversed;
    const layout = { ...base, route };
    const near = { cam: { k: 1, x: 0, y: 0 }, width: 1e6, height: 1e6 };
    const rec = new Recorder();
    drawOverview(rec, input(layout, bench, near));
    const dashed = rec.strokes.filter(
      (s) => s.color === "line" && s.dash.join() === REVERSED_DASH.join(),
    );
    expect(dashed).toHaveLength(1);
    expect(dashed[0].moves).toBe(1);
    expect(REVERSED_DASH).toEqual(EDGE_DASH.reversed);
    // Lit, it keeps its dashes, as the page's lit line keeps its class.
    const lit = new Recorder();
    drawOverview(lit, input(layout, bench, { ...near, litEdges: [reversed] }));
    expect(
      lit.strokes.find(
        (s) => s.color === "lit" && s.dash.join() === REVERSED_DASH.join(),
      )?.moves,
    ).toBe(1);
  });

  it("draws every style in the dashes the page draws: one table for both", () => {
    expect(WAIT_DASH).toEqual(EDGE_DASH.wait);
    expect(FLAT_DASH).toEqual(EDGE_DASH.flat);
    expect(STRAIGHT_DASH).toEqual(EDGE_DASH.straight);
    const bench = benchGraph(400, 8);
    const layout = levelLayout(bench.graph);
    const rec = new Recorder();
    const near = { cam: { k: 1, x: 0, y: 0 }, width: 1e6, height: 1e6 };
    drawOverview(rec, input(layout, bench, near));
    const waits = rec.strokes.filter((s) => s.color === "wait" && s.moves > 0);
    expect(waits.length).toBeGreaterThan(0);
    for (const s of waits) {
      expect([EDGE_DASH.wait.join(), EDGE_DASH.straight.join()]).toContain(
        s.dash.join(),
      );
    }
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
    expect(rec.strokes).toHaveLength(6);
    const colours = Object.keys(COLORS.tone).length + 2;
    expect(rec.fills.length).toBeLessThanOrEqual(2 + 6 * colours);
    const pointPairs = (layout.points.length + layout.trunkPoints.length) / 2;
    expect(rec.calls).toBeLessThanOrEqual(50_000 + pointPairs);
    expect(rec.fills.reduce((n, f) => n + f.rects, 0)).toBe(50_000);
  }, 120_000);

  it("bounds a frame's own work by what is in view, at fit and at zoom 1, with no clock", () => {
    const bench = benchGraph(50_000, 100, { waitEvery: 20 });
    const layout = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
    const trunks = layout.trunkStart.length - 1;
    const edges = layout.route.length;
    const at = input(layout, bench, { width: 1600, height: 1000, dpr: 2 });
    // At fit everything is in view: one look at each box, edge and trunk,
    // and the whole drawing's lookup made once, not on every frame.
    const first = drawOverview(new Recorder(), at);
    expect(first.steps).toBeLessThanOrEqual(50_000 + edges + trunks);
    const fit = drawOverview(new Recorder(), {
      ...at,
      cam: { ...at.cam, x: at.cam.x + 1 },
    });
    expect(fit.steps).toBeLessThanOrEqual(50_000 + edges + trunks);
    expect(fit.visited + fit.scanned).toBe(0);
    // At zoom 1 round the middle box: a few thousand looks, where a scan of
    // the drawing would make over a hundred thousand.
    const cam = {
      k: 1,
      x: 800 - layout.x[25_000],
      y: 500 - layout.y[25_000],
    };
    const near = drawOverview(new Recorder(), { ...at, cam });
    const shown = queryVisible(at.index, {
      x0: -cam.x,
      y0: -cam.y,
      x1: 1600 - cam.x,
      y1: 1000 - cam.y,
    });
    const inView =
      shown.nodes.length + shown.edges.length + shown.trunks.length;
    expect(inView).toBeGreaterThan(0);
    expect(near.steps).toBeLessThanOrEqual(inView);
    expect(near.visited).toBeLessThanOrEqual(4 * shown.nodes.length + 128);
    expect(near.scanned).toBeLessThanOrEqual(
      4 * (shown.edges.length + shown.trunks.length) + 64,
    );
    expect(near.steps + near.visited + near.scanned).toBeLessThan(10_000);
  }, 120_000);

  it("ends an edge drawn straight on its boxes' borders, so its arrowhead is in sight", () => {
    // With no gap between the bands, the wait edge has no free route: the
    // engine gives it its boxes' centres.
    const nodes = ["a", "b", "c"].map((id) => ({ id, width: 100, height: 40 }));
    const layout = levelLayout(
      nodes,
      [
        { id: "ab", upper: "a", lower: "b", kind: "level" },
        { id: "bc", upper: "b", lower: "c", kind: "level" },
        { id: "ca", upper: "c", lower: "a", kind: "wait" },
      ],
      { levelGap: 0 },
    );
    expect(layout.route[2]).toBe(EdgeRoute.waitDirect);
    const index = buildFlowIndex(layout, [100, 100, 100], [40, 40, 40]);
    const ends = straightEnds(index).get(2);
    if (ends === undefined) throw new Error("no ends");
    const centre = (i: number) => [layout.x[i] + 50, layout.y[i] + 20];
    const onBorder = (x: number, y: number, i: number) => {
      const inX = x >= layout.x[i] - 1e-9 && x <= layout.x[i] + 100 + 1e-9;
      const inY = y >= layout.y[i] - 1e-9 && y <= layout.y[i] + 40 + 1e-9;
      const sideX =
        Math.abs(x - layout.x[i]) < 1e-9 ||
        Math.abs(x - layout.x[i] - 100) < 1e-9;
      const sideY =
        Math.abs(y - layout.y[i]) < 1e-9 ||
        Math.abs(y - layout.y[i] - 40) < 1e-9;
      return inX && inY && (sideX || sideY);
    };
    // From c to a, each end on its own box's border, on the line between centres.
    expect(onBorder(ends[0], ends[1], 2)).toBe(true);
    expect(onBorder(ends[2], ends[3], 0)).toBe(true);
    const [cx, cy] = centre(2);
    const [ax, ay] = centre(0);
    for (const [x, y] of [
      [ends[0], ends[1]],
      [ends[2], ends[3]],
    ]) {
      expect((x - cx) * (ay - cy) - (y - cy) * (ax - cx)).toBeCloseTo(0, 6);
    }
    // The canvas draws those ends.
    const bench = {
      width: Float64Array.of(100, 100, 100),
      height: Float64Array.of(40, 40, 40),
      nodes: nodes.map((n) => ({ id: n.id, title: n.id })),
      edges: [
        { id: "ab", kind: "level" as const },
        { id: "bc", kind: "level" as const },
        { id: "ca", kind: "wait" as const },
      ],
    } as unknown as ReturnType<typeof benchGraph>;
    const rec = new Recorder();
    drawOverview(rec, input(layout, bench, { cam: { k: 1, x: 0, y: 0 } }));
    const drawn = rec.strokes.find(
      (s) => s.color === "wait" && s.dash.join() === STRAIGHT_DASH.join(),
    );
    expect(drawn?.pts).toEqual([
      [ends[0], ends[1]],
      [ends[2], ends[3]],
    ]);
  });
});
