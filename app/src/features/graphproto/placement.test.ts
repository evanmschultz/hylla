import { describe, expect, it } from "vitest";
import {
  circleRect,
  type NameSite,
  nameRect,
  overlaps,
  pickNames,
  placeCard,
  type Rect,
} from "./placement";

const REM = 16;

/** A name under a circle of radius 15 at (x, y). */
function site(
  index: number,
  x: number,
  y: number,
  text: string,
  rank = 0,
  must = false,
): NameSite {
  return { index, rect: nameRect(text, x, y + 15, REM), must, rank };
}

describe("nameRect", () => {
  it("is as wide as a short name, and wraps a long one to two lines in the column", () => {
    const short = nameRect("Card rules", 100, 0, REM);
    const long = nameRect(
      "The address, and which file holds what and where",
      100,
      0,
      REM,
    );
    expect(short.right - short.left).toBeLessThan(10 * REM);
    expect(long.right - long.left).toBe(10 * REM);
    expect(long.bottom - long.top).toBeCloseTo(2 * (short.bottom - short.top));
    // Centred under its circle.
    expect((long.left + long.right) / 2).toBe(100);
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
    const kept = pickNames(sites, [], 24);
    expect(kept.has(0)).toBe(true);
    const rects = sites.filter((s) => kept.has(s.index)).map((s) => s.rect);
    for (let i = 0; i < rects.length; i += 1)
      for (let j = i + 1; j < rects.length; j += 1)
        expect(overlaps(rects[i], rects[j])).toBe(false);
    // The far ones fit, so they are written.
    expect(kept.has(3)).toBe(true);
    expect(kept.has(4)).toBe(true);
  });

  it("keeps a name off a lit circle, and stops at the budget", () => {
    const circle = circleRect(100, 130, 15);
    const sites = [
      site(0, 100, 100, "Resources", 1),
      site(1, 400, 100, "Other", 0),
    ];
    expect(pickNames(sites, [circle], 24)).toEqual(new Set([1]));
    expect(pickNames(sites, [], 1)).toEqual(new Set([0]));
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
