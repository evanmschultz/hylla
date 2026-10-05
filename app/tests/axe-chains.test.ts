import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

/**
 * An axe scan that names tags and then rules runs the rules ONLY:
 * `@axe-core/playwright`'s `withRules` replaces the `runOnly` that `withTags`
 * set, so `.withTags(WCAG).withRules(["target-size"])` checks one rule and
 * reads as checking all of WCAG. `target-size` is in `wcag22aa` already.
 */

/** Each `new AxeBuilder(...)` chain up to its `.analyze()`, with its line. */
function axeChains(source: string): { line: number; chain: string }[] {
  const out: { line: number; chain: string }[] = [];
  const start = /new AxeBuilder\(/g;
  for (let m = start.exec(source); m; m = start.exec(source)) {
    const end = source.indexOf(".analyze()", m.index);
    if (end < 0) continue;
    out.push({
      line: source.slice(0, m.index).split("\n").length,
      chain: source.slice(m.index, end),
    });
  }
  return out;
}

/** Whether a chain's tag set is silently replaced by a rule list. */
function rulesReplaceTags(chain: string): boolean {
  return chain.includes(".withTags(") && chain.includes(".withRules(");
}

describe("axe scans", () => {
  it("the check sees a chain that names both, and passes one that names tags", () => {
    const both = axeChains(
      'const s = await new AxeBuilder({ page })\n  .withTags(T)\n  .withRules(["target-size"])\n  .analyze();',
    );
    expect(both.map((c) => rulesReplaceTags(c.chain))).toEqual([true]);
    const tags = axeChains(
      "const s = await new AxeBuilder({ page }).withTags(T).analyze();",
    );
    expect(tags.map((c) => rulesReplaceTags(c.chain))).toEqual([false]);
  });

  it("no spec narrows a WCAG tag scan to a rule list", () => {
    const dir = path.join(import.meta.dirname, "e2e");
    const files = readdirSync(dir).filter((f) => f.endsWith(".ts"));
    const chains = files.flatMap((f) =>
      axeChains(readFileSync(path.join(dir, f), "utf8")).map((c) => ({
        ...c,
        at: `${f}:${c.line}`,
      })),
    );
    // The directory holds scans, so a zero here is the check reading nothing.
    expect(chains.length).toBeGreaterThan(10);
    expect(
      chains.filter((c) => rulesReplaceTags(c.chain)).map((c) => c.at),
    ).toEqual([]);
  });
});
