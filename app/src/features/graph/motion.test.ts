// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { motionMs } from "./motion";

function matchMediaReturning(matches: boolean) {
  const query = vi.fn((q: string) => ({ matches, media: q }));
  vi.stubGlobal("matchMedia", query);
  return query;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("motionMs", () => {
  it("is 0 when the reader asks for reduced motion", () => {
    const query = matchMediaReturning(true);
    expect(motionMs(500)).toBe(0);
    expect(query).toHaveBeenCalledWith("(prefers-reduced-motion: reduce)");
  });

  it("keeps the duration when motion is not reduced", () => {
    matchMediaReturning(false);
    expect(motionMs(500)).toBe(500);
  });
});
