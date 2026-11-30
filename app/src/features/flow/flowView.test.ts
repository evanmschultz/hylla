import { describe, expect, it } from "vitest";
import {
  BAND_FLOOR_PX,
  type Camera,
  fitCamera,
  TITLE_PX,
  visibleRect,
  zoomAround,
  zoomBand,
  zoomLimits,
} from "./flowView";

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

describe("the camera", () => {
  it("fits the whole drawing in the view, centred, never past 1", () => {
    const cam = fitCamera(2000, 1000, 1000, 600, 20);
    expect(cam.k).toBeCloseTo(0.48);
    expect(cam.x + 2000 * cam.k).toBeCloseTo(1000 - cam.x);
    expect(fitCamera(100, 50, 1000, 600, 20).k).toBe(1);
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
