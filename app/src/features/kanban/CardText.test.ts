import { describe, expect, it } from "vitest";
import { rendersDifferently } from "./CardText";

describe("rendersDifferently", () => {
  it.each([
    "**bold**",
    "line one\nline two",
    "# Heading",
    "See https://example.com",
    "$$\nx^2\n$$",
    "$$x^2$$",
    "$$x$$",
    "  $$x^2$$  ",
    "$$x $$",
    "$$ a$b $$",
  ])("offers the switch for %j", (text) => {
    expect(rendersDifferently(text)).toBe(true);
  });

  it("decides at once on a long line that opens $$ and never closes it", () => {
    // Card text is anyone's, and the check runs as the card draws: a check
    // that slows with the square of a line's length freezes the board.
    const text = `$$${"a".repeat(50_000)}`;
    const started = performance.now();
    expect(rendersDifferently(text)).toBe(false);
    expect(performance.now() - started).toBeLessThan(250);
  });

  it.each([
    "Plain words.",
    "Pay $5 or $10.",
    "Costs $$ a lot.",
    // Rendered as written: math is only a line holding one `$$…$$` alone.
    "$$x$$ then words.",
    "$$x$$ and $$y$$",
    "$$ $$",
    "$$x$$$",
    "",
  ])("offers no switch for %j", (text) => {
    expect(rendersDifferently(text)).toBe(false);
  });
});
