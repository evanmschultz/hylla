import { describe, expect, it } from "vitest";
import {
  type Circle,
  circleRect,
  coversCircle,
  LEADER_STEP_PX,
  leaderRect,
  type NamePick,
  type NameSite,
  nameRectAt,
  nameRects,
  overlaps,
  pickNames,
  placeCard,
  type Rect,
  SIDES,
} from "./placement";

const REM = 16;
const R = 15;

/** A circle of radius 15 at (x, y). */
const C = (x: number, y: number, r = R): Circle => ({ x, y, r });

/** A name beside a circle of radius 15 at (x, y). */
function site(
  index: number,
  x: number,
  y: number,
  text: string,
  rank = 0,
  must = false,
  width?: number,
): NameSite & { rects: ReturnType<typeof nameRects> } {
  return {
    index,
    text,
    width,
    circle: C(x, y),
    must,
    rank,
    rects: nameRects(text, x, y, R, REM, width),
  };
}

/** The box a picked name was written in. */
function written(s: NameSite, pick: NamePick): Rect {
  const spot = pick.spots.get(s.index);
  if (spot === undefined) throw new Error(`${s.index} was not written`);
  return nameRectAt(
    s.text,
    s.circle.x,
    s.circle.y,
    s.circle.r,
    REM,
    spot.side,
    s.width,
    spot.out,
  );
}

describe("coversCircle", () => {
  it("sees the circle, not its square: a box in the square's empty corner covers nothing", () => {
    const c = C(100, 100);
    // Inside the square's top-left corner, outside the circle.
    const corner: Rect = { left: 80, top: 80, right: 88, bottom: 88 };
    expect(overlaps(circleRect(100, 100, R), corner)).toBe(true);
    expect(coversCircle(c, corner)).toBe(false);
    // Reaching in towards the centre, it covers.
    expect(coversCircle(c, { left: 80, top: 80, right: 92, bottom: 92 })).toBe(
      true,
    );
    // A box straddling the edge on one axis.
    expect(
      coversCircle(c, { left: 110, top: 95, right: 140, bottom: 105 }),
    ).toBe(true);
    expect(
      coversCircle(c, { left: 115, top: 95, right: 140, bottom: 105 }),
    ).toBe(false);
  });
});

describe("nameRectAt", () => {
  it("is as wide as a short name, and wraps a long one to two lines in the column", () => {
    const short = nameRectAt("Card rules", 100, 0, R, REM, "below");
    const long = nameRectAt(
      "The address, and which file holds what and where",
      100,
      0,
      R,
      REM,
      "below",
    );
    expect(short.right - short.left).toBeLessThan(10 * REM);
    expect(long.right - long.left).toBe(10 * REM);
    expect(long.bottom - long.top).toBeCloseTo(2 * (short.bottom - short.top));
    // Centred under its circle.
    expect((long.left + long.right) / 2).toBe(100);
  });

  it("puts each side on its side of the circle, never on the circle itself", () => {
    const own = circleRect(100, 100, R);
    const at = nameRects("How a link crosses stores", 100, 100, R, REM);
    for (const side of SIDES) expect(overlaps(own, at[side])).toBe(false);
    expect(at.below.top).toBeGreaterThan(own.bottom);
    expect(at.above.bottom).toBeLessThan(own.top);
    expect(at.right.left).toBeGreaterThan(own.right);
    expect(at.left.right).toBeLessThan(own.left);
  });
});

describe("pickNames", () => {
  it("never writes two names on each other, and always writes what was asked for", () => {
    // A tight row of five, like the lit cluster a screenshot showed.
    const sites = [
      site(0, 100, 100, "How a link crosses stores", 3, true),
      site(1, 140, 100, "The address, and which file holds what", 9),
      site(2, 180, 100, "When the target changes", 5),
      site(3, 400, 100, "Plans and made links", 1),
      site(4, 100, 300, "Board search", 0),
    ];
    const pick = pickNames(sites, [], 24, REM);
    expect(pick.spots.has(0)).toBe(true);
    const rects = sites
      .filter((s) => pick.spots.has(s.index))
      .map((s) => written(s, pick));
    for (let i = 0; i < rects.length; i += 1)
      for (let j = i + 1; j < rects.length; j += 1)
        expect(overlaps(rects[i], rects[j])).toBe(false);
    // The far ones fit, so they are written.
    expect(pick.spots.has(3)).toBe(true);
    expect(pick.spots.has(4)).toBe(true);
  });

  it("keeps a name off a lit circle, and stops at the budget", () => {
    const sites = [
      site(0, 100, 100, "Resources", 1),
      site(1, 400, 100, "Other", 0),
    ];
    expect([...pickNames(sites, [C(100, 130)], 24, REM).spots.keys()]).toEqual([
      1,
    ]);
    expect([...pickNames(sites, [], 1, REM).spots.keys()]).toEqual([0]);
  });

  it("moves a name the reader asked for off a lit circle sitting under it", () => {
    // F1's name below would run across F2, lit just under it (the r3-04 picture).
    const f1 = site(0, 100, 100, "How a link crosses stores", 3, true);
    const f2 = C(100, 140);
    expect(coversCircle(f2, f1.rects.below)).toBe(true);
    const pick = pickNames([f1], [C(100, 100), f2], 24, REM);
    expect(pick.spots.get(0)).toEqual({ side: "above", out: 0 });
    expect(coversCircle(f2, written(f1, pick))).toBe(false);
    expect(pick.covering).toBe(0);
  });

  it("writes a name in the empty corner of a circle's square, which the square would refuse", () => {
    // The circle sits off the name's bottom-right corner: its square reaches
    // under the name, the circle itself stops short.
    const f1 = site(0, 300, 300, "Card rules", 3, true, 70);
    const below = f1.rects.below;
    const near = C(below.right + 9, below.bottom + 9, 12);
    expect(overlaps(circleRect(near.x, near.y, near.r), below)).toBe(true);
    expect(coversCircle(near, below)).toBe(false);
    const pick = pickNames([f1], [C(300, 300), near], 24, REM);
    expect(pick.spots.get(0)).toEqual({ side: "below", out: 0 });
    expect(pick.covering).toBe(0);
  });

  it("finds a side clear by the name's measured width where the estimate finds none", () => {
    // F1 and its lit neighbours as the real app drew them (r4 probe, CSS px).
    const lit = [
      C(1178, 700), // F1
      C(1133, 684), // B16
      C(1265, 659), // U1
      C(1262, 730), // F8
      C(1158, 743), // B13
      C(1113, 728), // F2
    ];
    const text = "How a link crosses stores";
    const at = (width?: number) => site(0, 1178, 700, text, 0, true, width);
    // Measured, it fits on one line, and the right is clear.
    const measured = pickNames([at(158)], lit, 24, REM);
    expect(measured.spots.get(0)).toEqual({ side: "right", out: 0 });
    expect(measured.covering).toBe(0);
    // Estimated, it wraps to two lines and touches F8 on the right, so no
    // side next to its circle is clear.
    const estimated = pickNames([at()], lit, 24, REM);
    expect(estimated.spots.get(0)?.out).toBeGreaterThan(0);
  });

  it("tries right and left too, and keeps an asked-for name off other names", () => {
    const f1 = site(0, 300, 300, "How a link crosses stores", 3, true);
    const cursor = site(1, 300, 240, "Card rules", 9, true);
    const lit = [
      C(300, 300),
      C(300, 340), // under F1
      C(300, 240), // the cursor's circle, over F1
    ];
    const pick = pickNames([f1, cursor], lit, 24, REM);
    // The cursor's own name goes first (higher rank) and takes below, where
    // F1's above would sit, so F1 takes the right.
    expect(pick.spots.get(1)).toEqual({ side: "below", out: 0 });
    expect(pick.spots.get(0)).toEqual({ side: "right", out: 0 });
    expect(pick.covering).toBe(0);
  });

  it("refuses a side whose only obstacle is a name already written", () => {
    // A's name, written first, runs under B's circle; B's own name below
    // would sit on A's name and on no circle at all.
    const a = site(0, 300, 300, "How a link crosses stores", 9, true, 160);
    const b = site(1, 240, 290, "Plans", 1, true, 40);
    const lit = [a.circle, b.circle];
    for (const c of lit) expect(coversCircle(c, b.rects.below)).toBe(false);
    expect(overlaps(a.rects.below, b.rects.below)).toBe(true);
    const pick = pickNames([a, b], lit, 24, REM);
    expect(pick.spots.get(0)).toEqual({ side: "below", out: 0 });
    expect(pick.spots.get(1)?.side).not.toBe("below");
    expect(overlaps(written(a, pick), written(b, pick))).toBe(false);
    expect(pick.covering).toBe(0);
  });

  it("leaves the view only when every side inside it is covered", () => {
    const f1 = site(0, 120, 30, "How a link crosses stores", 3, true);
    const view: Rect = { left: 0, top: 0, right: 800, bottom: 600 };
    // Below is covered and above is off the top: the right is clear.
    const pick = pickNames([f1], [C(120, 70)], 24, REM, view);
    expect(pick.spots.get(0)).toEqual({ side: "right", out: 0 });
    expect(pick.covering).toBe(0);
  });

  it("with no side clear next to its circle, moves the name out a little on a clear side, its leader line crossing nothing", () => {
    const f1 = site(0, 400, 300, "How a link crosses stores", 3, true, 160);
    const r = f1.rects;
    const lit = [
      C(400, 300),
      // Off the line's path, on the near half of below and of above.
      C(430, (r.below.top + r.below.bottom) / 2, 8),
      C(370, (r.above.top + r.above.bottom) / 2, 8),
      // Across the right and the left at every distance.
      C(460, 300, 10),
      C(340, 300, 10),
    ];
    for (const side of SIDES)
      expect(lit.slice(1).some((c) => coversCircle(c, r[side]))).toBe(true);
    const pick = pickNames([f1], lit, 24, REM);
    // Two steps out each near circle still reaches the name; three clears it.
    const out = 3 * LEADER_STEP_PX;
    expect(pick.spots.get(0)).toEqual({ side: "below", out });
    expect(pick.covering).toBe(0);
    const box = written(f1, pick);
    const line = leaderRect(f1.circle, "below", out);
    for (const c of lit.slice(1)) {
      expect(coversCircle(c, box)).toBe(false);
      expect(coversCircle(c, line)).toBe(false);
    }
    // The line runs from its circle's edge to the name.
    expect(line.top).toBeCloseTo(300 + R + 1);
    expect(line.bottom).toBeCloseTo(box.top);
  });

  it("with every side covered near and far, takes the side that covers least and counts it", () => {
    const f1 = site(0, 400, 300, "How a link crosses stores", 3, true);
    const r = f1.rects;
    // A small circle in the middle of each side: further out the name clears
    // it, but its leader line would run straight through it.
    const on = (b: Rect) =>
      C((b.left + b.right) / 2, (b.top + b.bottom) / 2, 5);
    const lit = [
      on(r.below),
      C(r.below.left + 6, r.below.top + 4, 3),
      on(r.above),
      on(r.right),
      on(r.left),
    ];
    const pick = pickNames([f1], lit, 24, REM);
    // Below covers two, the other three one each: the first of those wins.
    expect(pick.spots.get(0)).toEqual({ side: "above", out: 0 });
    expect(pick.covering).toBe(1);
  });
});

describe("placeCard", () => {
  const card = { w: 256, h: 110 };
  const view = { w: 1200, h: 800 };
  const hidden = (p: { left: number; top: number }, avoid: Rect[]) =>
    avoid.filter((a) =>
      overlaps(a, {
        left: p.left,
        top: p.top,
        right: p.left + card.w,
        bottom: p.top + card.h,
      }),
    ).length;

  it("goes above its node when nothing lit is there", () => {
    const p = placeCard({ x: 600, y: 400, r: 15 }, card, view, []);
    expect(p).toEqual({ left: 600 - 128, top: 400 - 15 - 10 - 110 });
  });

  it("moves off the chain: never over a lit member while a clear spot exists", () => {
    // Lit members ring the node above, below, left and right.
    const anchor = { x: 600, y: 400, r: 15 };
    const avoid: Rect[] = [circleRect(600, 400, 15)];
    for (let dx = -300; dx <= 300; dx += 60)
      for (const dy of [-120, -60, 60, 120])
        avoid.push(circleRect(600 + dx, 400 + dy, 15));
    avoid.push(circleRect(300, 400, 15), circleRect(900, 400, 15));
    const p = placeCard(anchor, card, view, avoid);
    expect(hidden(p, avoid)).toBe(0);
    // Inside the view.
    expect(p.left).toBeGreaterThanOrEqual(0);
    expect(p.top + card.h).toBeLessThanOrEqual(view.h);
  });

  it("hides as little as it can when every spot hides something", () => {
    const avoid: Rect[] = [];
    for (let x = 0; x < view.w; x += 100)
      for (let y = 0; y < view.h; y += 100) avoid.push(circleRect(x, y, 5));
    avoid.push(circleRect(600, 400, 300));
    const p = placeCard({ x: 600, y: 400, r: 15 }, card, view, avoid);
    expect(hidden(p, avoid)).toBeLessThan(
      hidden({ left: 472, top: 265 }, avoid),
    );
  });
});
