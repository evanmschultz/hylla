// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { dropPointToCss } from "./dropPoint";

afterEach(() => {
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

describe("dropPointToCss", () => {
  it("divides a window point by the zoom the webview took", () => {
    document.documentElement.style.setProperty("--app-zoom", "1.5");
    vi.stubGlobal("devicePixelRatio", 3);
    expect(dropPointToCss({ x: 300, y: 150 }, false)).toEqual({
      x: 200,
      y: 100,
    });
  });

  // Windows reports physical pixels; devicePixelRatio already carries both
  // the display scale and the page zoom.
  it("divides a physical pixel by devicePixelRatio", () => {
    document.documentElement.style.setProperty("--app-zoom", "1.5");
    vi.stubGlobal("devicePixelRatio", 2.25);
    expect(dropPointToCss({ x: 450, y: 225 }, true)).toEqual({
      x: 200,
      y: 100,
    });
  });

  it("reads 100% before any zoom was applied", () => {
    expect(dropPointToCss({ x: 30, y: 40 }, false)).toEqual({ x: 30, y: 40 });
  });
});
