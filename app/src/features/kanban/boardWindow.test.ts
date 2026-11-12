import { describe, expect, it } from "vitest";
import { GROW_BOUND, growStep, WINDOW_PAGE } from "./boardWindow";

/**
 * How much a cut column draws when the reader sees past its drawn end (card
 * speed-1-window-the-board-2026-11-12): enough to pass the view, in steps no
 * draw can freeze on.
 */
describe("growStep", () => {
  it("adds a page when the view ends at or above the drawn end", () => {
    expect(growStep(30, 0, 3000, 2500)).toBe(WINDOW_PAGE);
    expect(growStep(30, 0, 3000, 3000)).toBe(WINDOW_PAGE);
  });

  it("adds the tiles short of the view, counted in the drawn tiles' mean height, and a page", () => {
    // 30 tiles of 100px; the view ends 1,050px below: 11 tiles short.
    expect(growStep(30, 0, 3000, 4050)).toBe(11 + WINDOW_PAGE);
    // Measured from where the tiles start, not from zero.
    expect(growStep(30, 500, 3500, 4050)).toBe(6 + WINDOW_PAGE);
  });

  it("never adds more than the bound, however far the view is", () => {
    expect(GROW_BOUND).toBe(2 * WINDOW_PAGE);
    expect(growStep(30, 0, 3000, 80_000)).toBe(GROW_BOUND);
  });

  it("adds a page when nothing drawn has a height to count in", () => {
    expect(growStep(0, 0, 0, 5000)).toBe(WINDOW_PAGE);
    expect(growStep(30, 0, 0, 5000)).toBe(WINDOW_PAGE);
  });
});
