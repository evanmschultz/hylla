import { describe, expect, it } from "vitest";
import { isSearchMatch, searchPattern } from "./searchMatch";

describe("the query the desktop's matcher reads", () => {
  it("fuzzy sends the words as typed", () => {
    expect(searchPattern("  ma ts ", "fuzzy")).toBe("ma ts");
  });

  it("consecutive asks for each word's letters side by side", () => {
    expect(searchPattern("ma ts", "consecutive")).toBe("'ma 'ts");
  });

  it("consecutive leaves a word the matcher already reads as its own kind", () => {
    expect(searchPattern("!test ^src 'lib \\'x main", "consecutive")).toBe(
      "!test ^src 'lib \\'x 'main",
    );
  });

  it("one letter is a query too", () => {
    expect(searchPattern("m", "fuzzy")).toBe("m");
    expect(searchPattern("m", "consecutive")).toBe("'m");
  });

  it("knows the two ways and nothing else", () => {
    expect(
      ["fuzzy", "consecutive", "exact", "", null].map(isSearchMatch),
    ).toEqual([true, true, false, false, false]);
  });
});
