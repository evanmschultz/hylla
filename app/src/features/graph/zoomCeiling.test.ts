// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  installZoomCeiling,
  judgeWheel,
  MAX_ZOOM,
  shouldSnapBack,
  wheelStep,
} from "./zoomCeiling";

describe("wheelStep", () => {
  it("matches the d3-zoom wheel delta for pixel, line and page modes", () => {
    expect(
      wheelStep({ deltaY: -100, deltaMode: 0, ctrlKey: false }),
    ).toBeCloseTo(0.2, 12);
    expect(wheelStep({ deltaY: -3, deltaMode: 1, ctrlKey: false })).toBeCloseTo(
      0.15,
      12,
    );
    expect(wheelStep({ deltaY: -2, deltaMode: 2, ctrlKey: false })).toBeCloseTo(
      2,
      12,
    );
  });

  it("multiplies by ten with the ctrl key (a trackpad pinch)", () => {
    expect(wheelStep({ deltaY: -10, deltaMode: 0, ctrlKey: true })).toBeCloseTo(
      0.2,
      12,
    );
  });
});

describe("shouldSnapBack", () => {
  it("gives no snap for a click or pan that ends where it began, above the ceiling", () => {
    expect(shouldSnapBack(760, 760)).toBe(false);
  });

  it("snaps a pinch that raised the zoom past the ceiling", () => {
    expect(shouldSnapBack(30, 55)).toBe(true);
  });

  it("gives no snap for a zoom out that ends above the ceiling", () => {
    expect(shouldSnapBack(760, 500)).toBe(false);
  });

  it("gives no snap within the tolerance of the ceiling", () => {
    expect(shouldSnapBack(30, MAX_ZOOM * 1.0005)).toBe(false);
  });
});

describe("judgeWheel", () => {
  const big = { deltaY: -2000, deltaMode: 0, ctrlKey: false };

  it("replaces a zoom-in that would pass the ceiling with one that lands on it", () => {
    const verdict = judgeWheel(39, big);
    expect(verdict.kind).toBe("replace");
    if (verdict.kind !== "replace") return;
    const step = wheelStep({
      deltaY: verdict.deltaY,
      deltaMode: 0,
      ctrlKey: false,
    });
    expect(Math.abs(39 * 2 ** step - MAX_ZOOM)).toBeLessThan(1e-9);
  });

  it("lands on the ceiling with the ctrl key too", () => {
    const verdict = judgeWheel(10, { ...big, ctrlKey: true });
    if (verdict.kind !== "replace") throw new Error("expected a replacement");
    const step = wheelStep({
      deltaY: verdict.deltaY,
      deltaMode: 0,
      ctrlKey: true,
    });
    expect(Math.abs(10 * 2 ** step - MAX_ZOOM)).toBeLessThan(1e-9);
  });

  it("passes a zoom-in that stays under the ceiling", () => {
    expect(
      judgeWheel(2, { deltaY: -100, deltaMode: 0, ctrlKey: false }).kind,
    ).toBe("pass");
  });

  it("always passes a zoom-out", () => {
    expect(
      judgeWheel(39, { deltaY: 2000, deltaMode: 0, ctrlKey: false }).kind,
    ).toBe("pass");
    expect(
      judgeWheel(MAX_ZOOM, { deltaY: 2000, deltaMode: 0, ctrlKey: false }).kind,
    ).toBe("pass");
  });

  it("swallows a zoom-in at the ceiling", () => {
    expect(judgeWheel(MAX_ZOOM, big).kind).toBe("swallow");
  });
});

describe("installZoomCeiling", () => {
  function fixture(zoom: number) {
    const host = document.createElement("div");
    const canvas = document.createElement("canvas");
    host.append(canvas);
    document.body.append(host);
    const seen: WheelEvent[] = [];
    canvas.addEventListener("wheel", (e) => seen.push(e));
    const remove = installZoomCeiling(host, () => zoom);
    const wheel = (deltaY: number) => {
      const e = new WheelEvent("wheel", {
        deltaY,
        bubbles: true,
        cancelable: true,
      });
      canvas.dispatchEvent(e);
      return e;
    };
    return { host, seen, remove, wheel };
  }

  it("prevents a big zoom-in and sends exactly one replacement landing on the ceiling", () => {
    const { host, seen, wheel } = fixture(39);
    const original = wheel(-2000);
    expect(original.defaultPrevented).toBe(true);
    expect(seen).toHaveLength(1);
    expect(seen[0]).not.toBe(original);
    const step = wheelStep(seen[0]);
    expect(Math.abs(39 * 2 ** step - MAX_ZOOM)).toBeLessThan(1e-9);
    host.remove();
  });

  it("does not replace the replacement", () => {
    const { host, seen, wheel } = fixture(39);
    wheel(-2000);
    expect(seen).toHaveLength(1);
    expect(seen[0].defaultPrevented).toBe(false);
    host.remove();
  });

  it("lets a zoom-out through untouched", () => {
    const { host, seen, wheel } = fixture(39);
    const e = wheel(2000);
    expect(e.defaultPrevented).toBe(false);
    expect(seen).toEqual([e]);
    host.remove();
  });

  it("swallows a zoom-in at the ceiling with no replacement", () => {
    const { host, seen, wheel } = fixture(MAX_ZOOM);
    const e = wheel(-2000);
    expect(e.defaultPrevented).toBe(true);
    expect(seen).toHaveLength(0);
    host.remove();
  });

  it("stops guarding once removed", () => {
    const { host, seen, remove, wheel } = fixture(MAX_ZOOM);
    remove();
    const e = wheel(-2000);
    expect(e.defaultPrevented).toBe(false);
    expect(seen).toEqual([e]);
    host.remove();
  });
});
