import { describe, expect, it } from "vitest";
import {
  BAND_FLOOR_PX,
  blockLabelFor,
  type Camera,
  fitCamera,
  HOME_MIN_K,
  homeCamera,
  keyCorner,
  MAX_BLOCK_LABEL,
  pageRem,
  type Rect,
  TITLE_PX,
  titleLines,
  visibleRect,
  zoomAround,
  zoomBand,
  zoomLimits,
} from "./flowView";

describe("blockLabelFor", () => {
  it("reaches past the widest label's characters at the largest header size, plus padding", () => {
    // "Chain 12": 8 characters at 0.65 of 21 units, and 8 units of padding.
    expect(blockLabelFor(["Chain 1", "Chain 12"], 16)).toBe(
      Math.ceil(8 * 0.65 * 21 + 8),
    );
    expect(blockLabelFor([], 16)).toBe(8);
    // A larger text size reaches further.
    expect(blockLabelFor(["Chain 12"], 20)).toBeGreaterThan(
      blockLabelFor(["Chain 12"], 16),
    );
  });

  it("reads the header's own size when it is given, the fallback when not", () => {
    // The surface's page role at 1.5 rem: 8 characters at 0.65 of 24 units.
    expect(blockLabelFor(["Chain 12"], 16, 1.5)).toBe(
      Math.ceil(8 * 0.65 * 24 + 8),
    );
    expect(blockLabelFor(["Chain 12"], 16, undefined)).toBe(
      blockLabelFor(["Chain 12"], 16),
    );
  });

  it("stops at the most a label may reach, where the view cuts it", () => {
    const sixty = "x".repeat(60);
    expect(blockLabelFor([sixty], 16)).toBe(MAX_BLOCK_LABEL);
  });

  it("counts a character outside the basic plane once", () => {
    expect(blockLabelFor(["\u{1F600}"], 16)).toBe(blockLabelFor(["a"], 16));
  });
});

describe("pageRem", () => {
  it("reads the page role's size in rem, from px or rem", () => {
    expect(pageRem("18px", 16)).toBe(1.125);
    expect(pageRem(" 21px ", 14)).toBe(1.5);
    expect(pageRem("1.25rem", 16)).toBe(1.25);
  });

  it("gives nothing when the role is not set or is no plain length", () => {
    expect(pageRem("", 16)).toBeUndefined();
    expect(pageRem("var(--x)", 16)).toBeUndefined();
    expect(pageRem("2em", 16)).toBeUndefined();
    expect(pageRem("0px", 16)).toBeUndefined();
    expect(pageRem("18px", 0)).toBeUndefined();
  });
});

describe("zoomBand", () => {
  it("shows every line while the title reads at its own size", () => {
    expect(zoomBand(1, 56)).toBe("full");
    expect(zoomBand(BAND_FLOOR_PX / TITLE_PX, 56)).toBe("full");
  });

  it("keeps the title alone once the title would drop under 12 px", () => {
    expect(zoomBand(BAND_FLOOR_PX / TITLE_PX - 0.01, 56)).toBe("title");
    expect(zoomBand(0.5, 56)).toBe("title");
  });

  it("drops to a mark when the box cannot hold a 12 px title", () => {
    expect(zoomBand(0.2, 56)).toBe("mark");
    expect(zoomBand(0.01, 56)).toBe("mark");
  });

  it("gives a taller box its title further out", () => {
    expect(zoomBand(0.3, 40)).toBe("mark");
    expect(zoomBand(0.3, 120)).toBe("title");
  });

  it("never goes up a band as the zoom drops", () => {
    const rank = { full: 2, title: 1, mark: 0 } as const;
    let last = 2;
    for (let k = 4; k > 0.001; k *= 0.9) {
      const band = rank[zoomBand(k, 56)];
      expect(band).toBeLessThanOrEqual(last);
      last = band;
    }
  });
});

describe("titleLines", () => {
  it("gives the title two lines while the box holds two at the floor size", () => {
    expect(titleLines(0.75, 56)).toBe(2);
    expect(titleLines(0.5, 56)).toBe(1);
    expect(titleLines(0.5, 120)).toBe(2);
  });
});

describe("the camera", () => {
  it("fits the whole drawing in the view, centred, never past 1", () => {
    const cam = fitCamera(2000, 1000, 1000, 600, 20);
    expect(cam.k).toBeCloseTo(0.48);
    expect(cam.x + 2000 * cam.k).toBeCloseTo(1000 - cam.x);
    expect(fitCamera(100, 50, 1000, 600, 20).k).toBe(1);
  });

  it("opens fitted while the boxes read there", () => {
    expect(homeCamera(2000, 1000, 1600, 900, 20, "RIGHT")).toEqual(
      fitCamera(2000, 1000, 1600, 900, 20),
    );
  });

  it("opens at the start of a flow too big to read whole, centred across when it fits", () => {
    const right = homeCamera(20_000, 600, 1200, 800, 20, "RIGHT");
    expect(right.k).toBe(HOME_MIN_K);
    expect(right.x).toBe(20);
    expect(right.y).toBeCloseTo((800 - 600 * HOME_MIN_K) / 2);
    const tall = homeCamera(20_000, 90_000, 1200, 800, 20, "RIGHT");
    expect(tall).toEqual({ k: HOME_MIN_K, x: 20, y: 20 });
    const first = homeCamera(20_000, 9_000, 1200, 800, 20, "RIGHT", {
      start: 4_000,
      end: 4_400,
    });
    // The first level's boxes sit centred: their middle at the view's middle.
    expect(first.y + 4_200 * HOME_MIN_K).toBeCloseTo(400);
    const down = homeCamera(600, 20_000, 1200, 800, 20, "DOWN");
    expect(down.y).toBe(20);
    expect(down.x).toBeCloseTo((1200 - 600 * HOME_MIN_K) / 2);
  });

  it("zooms around the pointer: the point under it stays put", () => {
    const cam: Camera = { x: 30, y: -40, k: 0.5 };
    const at = { x: 300, y: 200 };
    const layoutX = (at.x - cam.x) / cam.k;
    const next = zoomAround(cam, 2, at.x, at.y, { min: 0.1, max: 4 });
    expect(next.k).toBe(1);
    expect(next.x + layoutX * next.k).toBeCloseTo(at.x);
  });

  it("clamps the zoom to its range", () => {
    const limits = zoomLimits(0.01);
    const cam: Camera = { x: 0, y: 0, k: 1 };
    expect(zoomAround(cam, 1000, 0, 0, limits).k).toBe(limits.max);
    expect(zoomAround(cam, 1e-9, 0, 0, limits).k).toBe(limits.min);
    expect(limits.min).toBeLessThanOrEqual(0.01);
  });

  it("maps the screen to layout units, with a margin", () => {
    const r = visibleRect({ x: -100, y: 50, k: 2 }, 800, 600, 0);
    expect(r).toEqual({ x0: 50, y0: -25, x1: 450, y1: 275 });
    const m = visibleRect({ x: -100, y: 50, k: 2 }, 800, 600, 0.5);
    expect(m.x0).toBe(-150);
    expect(m.x1).toBe(650);
  });
});

describe("keyCorner", () => {
  // A view of 1000 by 600 at zoom 2, moved 100 px right: layout x is
  // (screen x - 100) / 2.
  const cam: Camera = { k: 2, x: 100, y: 0 };
  const counter = (boxes: Rect[]) => (r: Rect) =>
    boxes.filter(
      (b) => b.x0 < r.x1 && r.x0 < b.x1 && b.y0 < r.y1 && r.y0 < b.y1,
    ).length;
  const at = (boxes: Rect[]) =>
    keyCorner(counter(boxes), cam, 1000, 600, 200, 100, 8);

  it("takes the bottom left when no box is under it", () => {
    expect(at([])).toBe("bottom-left");
  });

  it("moves to the next free corner when a box would be under the key", () => {
    // Screen x 50 to 150 near the bottom: the bottom-left corner's key.
    const bottomLeft = { x0: -25, y0: 260, x1: 25, y1: 280 };
    expect(at([bottomLeft])).toBe("bottom-right");
    // Screen x 900 near the bottom.
    const bottomRight = { x0: 400, y0: 260, x1: 420, y1: 280 };
    expect(at([bottomLeft, bottomRight])).toBe("top-right");
  });

  it("measures the key in screen px through the camera", () => {
    // Just past the key's top edge (screen y 492, layout 246): not under it.
    expect(at([{ x0: -25, y0: 200, x1: 25, y1: 245 }])).toBe("bottom-left");
    expect(at([{ x0: -25, y0: 200, x1: 25, y1: 247 }])).toBe("bottom-right");
  });

  it("takes the corner with the fewest boxes when none is free", () => {
    const all: Rect = { x0: -1000, y0: -1000, x1: 1000, y1: 1000 };
    const topLeft = { x0: -25, y0: 10, x1: 25, y1: 20 };
    expect(at([all, topLeft])).toBe("bottom-left");
    const bottoms = [
      { x0: -25, y0: 260, x1: 25, y1: 280 },
      { x0: 400, y0: 260, x1: 420, y1: 280 },
      { x0: 400, y0: 10, x1: 420, y1: 20 },
    ];
    expect(at([all, ...bottoms])).toBe("top-left");
  });
});
