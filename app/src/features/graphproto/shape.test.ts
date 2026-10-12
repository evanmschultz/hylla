import { describe, expect, it } from "vitest";
import { MAX_SPREAD, spreadToShape } from "./shape";

function bounds(p: ArrayLike<number>) {
  const xs = Array.from(p).filter((_, i) => i % 2 === 0);
  const ys = Array.from(p).filter((_, i) => i % 2 === 1);
  return {
    w: Math.max(...xs) - Math.min(...xs),
    h: Math.max(...ys) - Math.min(...ys),
  };
}

/** Two groups side by side, each a 20 by 20 square of four points. */
const PAIR = [
  [0, 0],
  [20, 0],
  [0, 20],
  [20, 20],
  [60, 0],
  [80, 0],
  [60, 20],
  [80, 20],
].flat();
const half = (i: number) => (i < 4 ? 0 : 1);

describe("spreadToShape", () => {
  it("widens the gap between groups on a wide canvas, never a group itself", () => {
    // 80 wide and 20 tall now; the canvas wants 8 to 1, so 160 wide.
    const out = spreadToShape(PAIR, half, 8);
    expect(bounds(out).w).toBeCloseTo(160, 0);
    expect(bounds(out).h).toBeCloseTo(20);
    expect(out[2] - out[0]).toBeCloseTo(20);
    expect(out[10] - out[8]).toBeCloseTo(20);
  });

  it("makes a picture taller on a canvas less wide than it", () => {
    // Grouped by row: the top four points and the bottom four, 20 apart.
    const row = (i: number) => [0, 0, 1, 1, 0, 0, 1, 1][i];
    const b = bounds(spreadToShape(PAIR, row, 2));
    expect(b.w / b.h).toBeCloseTo(2, 1);
    expect(b.w).toBeCloseTo(80);
  });

  it("stops at its widest spread rather than drawing lines long and flat", () => {
    const out = spreadToShape(PAIR, half, 100);
    // At most MAX_SPREAD times the 60 between the groups' centres, plus a group's 20.
    expect(bounds(out).w).toBeCloseTo(60 * MAX_SPREAD + 20);
  });

  it("leaves a picture already the canvas's shape as it is", () => {
    const out = spreadToShape(PAIR, half, 4);
    expect(Array.from(out)).toEqual(PAIR);
  });

  it("moves a point with no group as a group of its own", () => {
    const out = spreadToShape([0, 0, 10, 0, 0, 10], () => undefined, 4);
    const b = bounds(out);
    expect(b.w / b.h).toBeCloseTo(3, 0);
  });
});
