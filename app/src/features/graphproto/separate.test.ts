import { describe, expect, it } from "vitest";
import { closest, fitScale, roomForNames, separate, spread } from "./separate";

describe("spread", () => {
  it("scales a layout so its typical nearest neighbour sits at the target, keeping its shape", () => {
    // A small square, sides 2, about centre (1, 1).
    const square = Float32Array.from([0, 0, 2, 0, 0, 2, 2, 2]);
    const out = spread(square, 100);
    expect(closest(out)).toBeCloseTo(100);
    expect(Array.from(out)).toEqual([-49, -49, 51, -49, -49, 51, 51, 51]);
  });
});

describe("roomForNames", () => {
  // Four linked points in a tight knot, and two linked to nothing far away.
  const pos = Float32Array.from([
    0, 0, 1, 0, 0, 1, 1, 1, 9000, 9000, -9000, 40,
  ]);
  const linked = [true, true, true, true, false, false];

  it("keeps every point a gap apart and puts the unlinked in a row below", () => {
    const out = roomForNames(pos, linked, 100);
    expect(closest(out)).toBeGreaterThanOrEqual(99.5);
    const lowestLinked = Math.max(out[1], out[3], out[5], out[7]);
    expect(out[9]).toBeGreaterThan(lowestLinked);
    expect(out[11]).toBeCloseTo(out[9]);
    // Pulled in from the far edge, so the picture is not mostly empty space.
    expect(Math.abs(out[8])).toBeLessThan(1000);
  });

  it("puts the row on the other side when the space's y grows upward", () => {
    const out = roomForNames(pos, linked, 100, -1);
    expect(out[9]).toBeLessThan(Math.min(out[1], out[3], out[5], out[7]));
  });

  // Eight points a step apart and a ninth nearly on top of one of them: scaling
  // sets the typical gap, and only pushing apart can open the close pair.
  const crowd = Float32Array.from([
    0, 0, 1, 0, 2, 0, 0, 1, 1, 1, 2, 1, 0, 2, 1, 2, 2, 1.02,
  ]);
  const allLinked = Array.from({ length: 9 }, () => true);

  it("pushes apart a pair that scaling alone leaves on top of each other", () => {
    // The precondition: without the push, two names would overlap.
    expect(closest(spread(crowd, 110))).toBeLessThan(10);
    expect(closest(roomForNames(crowd, allLinked, 100))).toBeGreaterThanOrEqual(
      99.5,
    );
  });

  it("opens a knot until it reads on screen when the picture is fitted", () => {
    // A knot of eight and one long arm: fitted whole, the knot is a smudge.
    const knot = new Float32Array(18);
    for (let i = 0; i < 8; i += 1) {
      knot[i * 2] = (i % 4) * 1;
      knot[i * 2 + 1] = Math.floor(i / 4) * 1;
    }
    knot[16] = 400;
    knot[17] = 0;
    const view = { width: 1000, height: 700, padding: 0.06, minPx: 46 };
    const plain = roomForNames(knot, allLinked, 10);
    expect(closest(plain) * fitScale(plain, view)).toBeLessThan(46);
    const out = roomForNames(knot, allLinked, 10, 1, view);
    expect(closest(out) * fitScale(out, view)).toBeGreaterThanOrEqual(46);
  });
});

describe("separate", () => {
  it("leaves no two points closer than the gap, even points on one spot", () => {
    // A tight knot of 30 points, two of them exactly on top of each other.
    const knot = new Float32Array(60);
    for (let i = 0; i < 30; i += 1) {
      knot[i * 2] = 100 + (i % 6) * 3;
      knot[i * 2 + 1] = 100 + Math.floor(i / 6) * 3;
    }
    knot[2] = knot[0];
    knot[3] = knot[1];
    expect(closest(knot)).toBe(0);
    const out = separate(knot, 50);
    expect(closest(out)).toBeGreaterThanOrEqual(49.5);
  });

  it("moves nothing that is already apart", () => {
    const apart = Float32Array.from([0, 0, 100, 0, 0, 100]);
    expect(Array.from(separate(apart, 50))).toEqual(Array.from(apart));
  });
});
