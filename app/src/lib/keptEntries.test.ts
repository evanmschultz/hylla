import { describe, expect, it } from "vitest";
import { keptItems } from "./keptEntries";

describe("keptItems", () => {
  const a = { id: "a" };
  const b = { id: "b" };

  it("is the held list while it holds the very same items in order", () => {
    const was = [a, b];
    expect(keptItems(was, [a, b])).toBe(was);
    expect(keptItems([], [])).toEqual([]);
  });

  it("is the new list when any item differs, even one equal to the held", () => {
    const was = [a, b];
    const now = [a, { id: "b" }];
    expect(keptItems(was, now)).toBe(now);
  });

  it("is the new list when an item is added, removed or moved", () => {
    const was = [a, b];
    for (const now of [[a, b, { id: "c" }], [a], [b, a]])
      expect(keptItems(was, now)).toBe(now);
  });
});
