import { describe, expect, it } from "vitest";
import {
  circleRect,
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

/** A name beside a circle of radius 15 at (x, y). */
function site(
  index: number,
  x: number,
  y: number,
  text: string,
  rank = 0,
  must = false,
): NameSite {
  return { index, rects: nameRects(text, x, y, R, REM), must, rank };
}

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
    const { sides } = pickNames(sites, [], 24);
    expect(sides.has(0)).toBe(true);
    const rects = sites
      .filter((s) => sides.has(s.index))
      .map((s) => s.rects[sides.get(s.index) ?? "below"]);
    for (let i = 0; i < rects.length; i += 1)
      for (let j = i + 1; j < rects.length; j += 1)
        expect(overlaps(rects[i], rects[j])).toBe(false);
    // The far ones fit, so they are written.
    expect(sides.has(3)).toBe(true);
    expect(sides.has(4)).toBe(true);
  });

  it("keeps a name off a lit circle, and stops at the budget", () => {
    const circle = circleRect(100, 130, R);
    const sites = [
      site(0, 100, 100, "Resources", 1),
      site(1, 400, 100, "Other", 0),
    ];
    expect([...pickNames(sites, [circle], 24).sides.keys()]).toEqual([1]);
    expect([...pickNames(sites, [], 1).sides.keys()]).toEqual([0]);
  });

  it("moves a name the reader asked for off a lit circle sitting under it", () => {
    // F1's name below would run across F2, lit just under it (the r3-04 picture).
    const f1 = site(0, 100, 100, "How a link crosses stores", 3, true);
    const f2 = circleRect(100, 140, R);
    expect(overlaps(f1.rects.below, f2)).toBe(true);
    const pick = pickNames([f1], [circleRect(100, 100, R), f2], 24);
    const side = pick.sides.get(0);
    expect(side).toBe("above");
    expect(overlaps(f1.rects.above, f2)).toBe(false);
    expect(pick.covering).toBe(0);
  });

  it("finds a side clear by the name's measured width where the estimate finds none", () => {
    // F1 and its lit neighbours as the real app drew them (r4 probe, CSS px).
    const lit = [
      circleRect(1178, 700, R), // F1
      circleRect(1133, 684, R), // B16
      circleRect(1265, 659, R), // U1
      circleRect(1262, 730, R), // F8
      circleRect(1158, 743, R), // B13
      circleRect(1113, 728, R), // F2
    ];
    const text = "How a link crosses stores";
    const at = (width?: number): NameSite => ({
      index: 0,
      rects: nameRects(text, 1178, 700, R, REM, width),
      must: true,
      rank: 0,
    });
    // Measured, it fits on one line, and the right is clear.
    const measured = pickNames([at(158)], lit, 24);
    expect(measured.sides.get(0)).toBe("right");
    expect(measured.covering).toBe(0);
    // Estimated, it wraps to two lines and touches F8 on the right.
    expect(pickNames([at()], lit, 24).covering).toBe(1);
  });

  it("tries right and left too, and keeps an asked-for name off other names", () => {
    const f1 = site(0, 300, 300, "How a link crosses stores", 3, true);
    const cursor = site(1, 300, 240, "Card rules", 9, true);
    const lit = [
      circleRect(300, 300, R),
      circleRect(300, 340, R), // under F1
      circleRect(300, 240, R), // the cursor's circle, over F1
    ];
    const pick = pickNames([f1, cursor], lit, 24);
    // The cursor's own name goes first (higher rank) and takes below, where
    // F1's above would sit, so F1 takes the right.
    expect(pick.sides.get(1)).toBe("below");
    expect(pick.sides.get(0)).toBe("right");
    expect(pick.covering).toBe(0);
  });

  it("leaves the view only when every side inside it is covered", () => {
    const f1 = site(0, 120, 30, "How a link crosses stores", 3, true);
    const view: Rect = { left: 0, top: 0, right: 800, bottom: 600 };
    // Below is covered and above is off the top: the right is clear.
    const pick = pickNames([f1], [circleRect(120, 70, R)], 24, view);
    expect(pick.sides.get(0)).toBe("right");
    expect(pick.covering).toBe(0);
  });

  it("with every side covered, takes the side that covers least and counts it", () => {
    const f1 = site(0, 400, 300, "How a link crosses stores", 3, true);
    const r = f1.rects;
    const centre = (b: Rect) => [
      (b.left + b.right) / 2,
      (b.top + b.bottom) / 2,
    ];
    const on = (b: Rect) => {
      const [x, y] = centre(b);
      return circleRect(x, y, 5);
    };
    const lit = [
      on(r.below),
      circleRect(r.below.left + 6, r.below.top + 4, 3),
      on(r.above),
      on(r.right),
      on(r.left),
    ];
    const pick = pickNames([f1], lit, 24);
    // Below covers two, the other three one each: the first of those wins.
    expect(pick.sides.get(0)).toBe("above");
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
