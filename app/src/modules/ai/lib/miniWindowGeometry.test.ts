import { describe, expect, it } from "vitest";
import {
  applyDrag,
  applyResize,
  clampGeom,
  defaultGeom,
  type Geom,
  MIN_H,
  MIN_W,
  type Viewport,
} from "./miniWindowGeometry";

const vp: Viewport = { vw: 1440, vh: 900 };

describe("defaultGeom", () => {
  it("anchors to the bottom-right and stays on screen", () => {
    const g = defaultGeom(vp);
    expect(g.x + g.w).toBeLessThanOrEqual(vp.vw);
    expect(g.y + g.h).toBeLessThanOrEqual(vp.vh);
    expect(g.x).toBeGreaterThanOrEqual(0);
    expect(g.y).toBeGreaterThanOrEqual(0);
  });

  it("uses equal right and bottom clearance on a normal viewport", () => {
    expect(defaultGeom(vp)).toEqual({ x: 924, y: 284, w: 500, h: 600 });
  });

  it("anchors to the measured available region, not the viewport bottom", () => {
    const region = { x: 20, y: 48, w: 1400, h: 780 };
    const g = defaultGeom(vp, region, 20);
    expect(g).toEqual({ x: 900, y: 208, w: 500, h: 600 });
    expect(region.x + region.w - g.x - g.w).toBe(20);
    expect(region.y + region.h - g.y - g.h).toBe(20);
  });

  it("leaves both edge gaps when the region is between minimum and default size", () => {
    expect(defaultGeom(vp, { x: 20, y: 48, w: 450, h: 350 }, 20)).toEqual({
      x: 40,
      y: 68,
      w: 410,
      h: 310,
    });
  });

  it.each([
    { vw: 320, vh: 200 },
    { vw: 399, vh: 900 },
    { vw: 1440, vh: 279 },
    { vw: 0, vh: 0 },
  ])("fits a small viewport %j", (small) => {
    const g = defaultGeom(small);
    expect(g.w).toBe(Math.min(500, small.vw));
    expect(g.h).toBe(Math.min(600, small.vh));
    expect(g.x).toBeGreaterThanOrEqual(0);
    expect(g.y).toBeGreaterThanOrEqual(0);
    expect(g.x + g.w).toBeLessThanOrEqual(small.vw);
    expect(g.y + g.h).toBeLessThanOrEqual(small.vh);
  });
});

describe("clampGeom", () => {
  it("keeps the window fully within the viewport", () => {
    const g = clampGeom({ x: 5000, y: 5000, w: 500, h: 400 }, vp);
    expect(g.x).toBe(vp.vw - 500);
    expect(g.y).toBe(vp.vh - 400);
  });

  it("enforces the minimum size", () => {
    const g = clampGeom({ x: 0, y: 0, w: 10, h: 10 }, vp);
    expect(g.w).toBe(MIN_W);
    expect(g.h).toBe(MIN_H);
  });
});

describe("applyDrag", () => {
  const start: Geom = { x: 800, y: 400, w: 500, h: 300 };

  it("moves by the delta", () => {
    expect(applyDrag(start, -100, -50, vp)).toMatchObject({ x: 700, y: 350 });
  });

  it("cannot be dragged off the right or bottom edge", () => {
    const g = applyDrag(start, 9999, 9999, vp);
    expect(g.x).toBe(vp.vw - start.w);
    expect(g.y).toBe(vp.vh - start.h);
  });

  it("cannot be dragged off the top or left edge", () => {
    const g = applyDrag(start, -9999, -9999, vp);
    expect(g).toMatchObject({ x: 0, y: 0 });
  });
});

describe("small viewport gestures", () => {
  const small = { vw: 320, vh: 200 };
  const start = { x: 0, y: 0, w: 320, h: 200 };

  it("keeps dragging within the viewport", () => {
    expect(applyDrag(start, 9999, -9999, small)).toEqual(start);
  });

  it.each([
    "n",
    "s",
    "e",
    "w",
    "ne",
    "nw",
    "se",
    "sw",
  ] as const)("%s keeps the window within the viewport in both directions", (dir) => {
    for (const delta of [-9999, 9999]) {
      expect(applyResize(start, dir, delta, delta, small)).toEqual(start);
    }
  });
});

describe("applyResize", () => {
  const start: Geom = { x: 800, y: 300, w: 500, h: 400 };

  it("grows width from the east handle", () => {
    expect(applyResize(start, "e", 120, 0, vp).w).toBe(620);
  });

  it("west handle keeps the right edge anchored", () => {
    const g = applyResize(start, "w", -100, 0, vp);
    expect(g.w).toBe(600);
    expect(g.x + g.w).toBe(start.x + start.w);
  });

  it("north handle keeps the bottom edge anchored", () => {
    const g = applyResize(start, "n", 0, -80, vp);
    expect(g.h).toBe(480);
    expect(g.y + g.h).toBe(start.y + start.h);
    expect(g.y).toBe(start.y - 80);
  });

  it("clamps to the minimum size", () => {
    expect(applyResize(start, "se", -9999, -9999, vp)).toMatchObject({
      w: MIN_W,
      h: MIN_H,
    });
  });

  it("north-west corner stops at the viewport edges", () => {
    const g = applyResize(start, "nw", -9999, -9999, vp);
    expect(g.x).toBe(0);
    expect(g.y).toBe(0);
    expect(g.x + g.w).toBe(start.x + start.w);
    expect(g.y + g.h).toBe(start.y + start.h);
  });

  it("south-east corner resizes both axes, clamped to the viewport", () => {
    const g = applyResize(start, "se", 9999, 9999, vp);
    expect(g.x + g.w).toBe(vp.vw);
    expect(g.y + g.h).toBe(vp.vh);
  });

  it("east handle never moves the top edge", () => {
    expect(applyResize(start, "e", 50, 50, vp).y).toBe(start.y);
  });
});
