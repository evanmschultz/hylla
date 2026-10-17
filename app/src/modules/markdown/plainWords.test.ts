import { describe, expect, it } from "vitest";
import vectors from "./plain-words-vectors.json";
import { plainWords } from "./plainWords";

// The desktop says the same words for refusals and pushes (`plain_words` in
// hylla-work), held to these same pairs, so neither side can drift alone.
describe("an item's words as the desktop says them", () => {
  it.each(
    vectors.pairs.map((p) => [p.markdown, p.plain]),
  )("%j reads as %j", (markdown, plain) => {
    expect(plainWords(markdown)).toBe(plain);
  });
});

// A name, a title, a notice or a refusal says an item's words as a reader
// sees them rendered: a link is its label, never its address.
describe("an item's words as plain text", () => {
  it("keep only a link's label", () => {
    expect(plainWords("Same rule as [the other card](./ref/c1)?")).toBe(
      "Same rule as the other card?",
    );
    expect(
      plainWords("See [docs](https://example.com/a_b) and [x](./ref/r1)."),
    ).toBe("See docs and x.");
  });

  it("keep a picture's words and nothing of its address", () => {
    expect(plainWords("Look: ![the chart](./chart.png) here")).toBe(
      "Look: the chart here",
    );
  });

  it("drop the marks that only style the words", () => {
    expect(plainWords("**One** `two` ~~three~~ _four_")).toBe(
      "One two three four",
    );
    expect(plainWords("# Heading\n> quoted")).toBe("Heading quoted");
  });

  it("keep an underscore inside a word, as a name holds one", () => {
    expect(plainWords("Set file_name in max_bytes_limit")).toBe(
      "Set file_name in max_bytes_limit",
    );
  });

  it("say it on one line", () => {
    expect(plainWords("  first\n\n  second  ")).toBe("first second");
  });

  it("leave brackets that make no link as written", () => {
    expect(plainWords("Pick [a] or (b)")).toBe("Pick [a] or (b)");
  });
});
