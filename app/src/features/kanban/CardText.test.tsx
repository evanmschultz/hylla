import { describe, expect, it } from "vitest";
import { rendersDifferently } from "./CardText";

/**
 * The Rendered and Raw switch shows only where the two differ: plain words
 * offer it nothing to switch; any mark Markdown draws offers it.
 */
describe("whether card text shows differently rendered", () => {
  it("is false for plain words, a blank, and paragraphs split by a blank line", () => {
    for (const text of ["", "   ", "Just words.", "One.\n\nTwo."]) {
      expect(rendersDifferently(text)).toBe(false);
    }
  });

  it("is true for each mark rendering draws", () => {
    for (const text of [
      "*stress*",
      "a `code` word",
      "[a link](./ref/r1)",
      "# A heading",
      "> quoted",
      "- one",
      "1. first",
      "see https://example.com",
      "one line\nthen another",
      "a | b",
      "a & b",
    ]) {
      expect(rendersDifferently(text), text).toBe(true);
    }
  });
});
