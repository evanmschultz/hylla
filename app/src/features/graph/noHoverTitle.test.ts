import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// Nothing happens on hover in the graph, and a native tooltip is something
// that happens on hover. A name goes to `aria-label`; a reason or a whole id
// is shown in words, in sight.

const HERE = path.dirname(fileURLToPath(import.meta.url));

/** Components whose `title` is the visible words they draw, not a tooltip. */
const TITLE_IS_WORDS: ReadonlySet<string> = new Set([
  "Fold",
  "LoadFailedBoundary",
]);

/** Each `title=` attribute in `source`, with the tag it sits on. */
function titles(source: string): { tag: string; line: number }[] {
  const found: { tag: string; line: number }[] = [];
  for (const match of source.matchAll(/(?<![\w-])title=/g)) {
    const before = source.slice(0, match.index);
    const tag = /<([A-Za-z][\w.]*)[^<]*$/.exec(before)?.[1] ?? "?";
    found.push({ tag, line: before.split("\n").length });
  }
  return found;
}

describe("the graph shows nothing on hover", () => {
  it("finds a title attribute where one is written", () => {
    expect(titles('<button\n  title="Pin">')).toEqual([
      { tag: "button", line: 2 },
    ]);
    expect(titles('<Fold title="More">')).toEqual([{ tag: "Fold", line: 1 }]);
    expect(titles('<h2 data-panel-title="">')).toEqual([]);
  });

  it("has no title attribute in any of its components", async () => {
    const files = (await readdir(HERE)).filter((name) => name.endsWith(".tsx"));
    expect(files.length).toBeGreaterThan(0);
    const tooltips: string[] = [];
    for (const name of files) {
      const source = await readFile(path.join(HERE, name), "utf8");
      for (const { tag, line } of titles(source)) {
        if (!TITLE_IS_WORDS.has(tag)) tooltips.push(`${name}:${line} <${tag}>`);
      }
    }
    expect(tooltips).toEqual([]);
  });
});
