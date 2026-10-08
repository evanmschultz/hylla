import { describe, expect, it } from "vitest";
import { fitsSticky, STICKY_SHARE } from "./useFitsSticky";

describe("fitsSticky", () => {
  it("a header up to half its view sticks; a taller one scrolls away", () => {
    expect(STICKY_SHARE).toBe(0.5);
    // Filters open at 200% zoom: 375 px of header in a 341 px panel.
    expect(fitsSticky(375, 341)).toBe(false);
    expect(fitsSticky(171, 341)).toBe(false);
    expect(fitsSticky(170.5, 341)).toBe(true);
    expect(fitsSticky(120, 800)).toBe(true);
    // Hidden (a card is open): nothing to cover.
    expect(fitsSticky(0, 341)).toBe(true);
  });
});
