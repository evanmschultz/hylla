import { describe, expect, it } from "vitest";
import { hangOf } from "./pinnedWrap";

/**
 * A wrapped line's continuation rows hang at its own indent plus two, never
 * less and with no cap (N3): so a continuation always starts right of its own
 * line's first character, and never looks like a shallower statement.
 */
describe("the hang of a wrapped line", () => {
  it("is its own indent plus two", () => {
    expect(hangOf("fn read() {", 4)).toBe(2);
    expect(hangOf("    let a = 1;", 4)).toBe(6);
    expect(hangOf("        Err(WorkError::AttachmentChanged {", 4)).toBe(10);
  });

  it("counts a tab to its next stop", () => {
    expect(hangOf("\tlet a = 1;", 4)).toBe(6);
    expect(hangOf("  \tlet a = 1;", 4)).toBe(6);
    expect(hangOf("\t\tx", 2)).toBe(6);
  });

  it("has no cap: a deep line hangs deeper still", () => {
    expect(hangOf(`${" ".repeat(40)}deep`, 4)).toBe(42);
  });

  it("of a line of spaces only is its whole width plus two", () => {
    expect(hangOf("   ", 4)).toBe(5);
    expect(hangOf("", 4)).toBe(2);
  });
});
