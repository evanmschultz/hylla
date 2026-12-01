// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { resolveCanvasBackground } from "./canvasBackground";

/**
 * A 2D context that takes only the fill styles it knows, as a canvas keeps
 * its last fill for a value it cannot parse, and paints each one known colour.
 */
function fakeContext(paint: Record<string, readonly number[]>) {
  let fill = "";
  return {
    get fillStyle() {
      return fill;
    },
    set fillStyle(value: string) {
      if (value in paint) fill = value;
    },
    fillRect: vi.fn(),
    getImageData: () => ({
      data: Uint8ClampedArray.from(paint[fill] ?? []),
    }),
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("resolveCanvasBackground", () => {
  it("reads the colour back from the canvas as 0-1 channels", () => {
    const context = fakeContext({
      "#000000": [0, 0, 0, 255],
      "oklch(1 0 0)": [255, 255, 255, 255],
    });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
      context as never,
    );
    expect(resolveCanvasBackground("oklch(1 0 0)")).toEqual([1, 1, 1, 1]);
    expect(context.fillRect).toHaveBeenCalledWith(0, 0, 1, 1);
  });

  it("reads black for a value the canvas cannot parse, never the last colour", () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
      fakeContext({
        "#000000": [0, 0, 0, 255],
        white: [255, 255, 255, 255],
      }) as never,
    );
    expect(resolveCanvasBackground("white")).toEqual([1, 1, 1, 1]);
    expect(resolveCanvasBackground("not a colour")).toEqual([0, 0, 0, 1]);
  });

  it("gives null for an empty value and where there is no 2D context", () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
      fakeContext({}) as never,
    );
    expect(resolveCanvasBackground("  ")).toBeNull();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    expect(resolveCanvasBackground("white")).toBeNull();
  });
});
