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

/** The one file allowed to reach axe without going through the at-rest wait. */
const INSTRUMENT = "a11y-scan.ts";

/**
 * Each line that reaches axe directly: the package by any import form, or the
 * engine's own `axe.run`. A scan that does either skips the wait for the page
 * to come to rest, and judges colours part-way through a fade.
 */
function directAxe(source: string): number[] {
  const reach =
    /from\s+["']@axe-core\/playwright["']|(?:import|require)\(\s*["']@axe-core\/playwright["']\s*\)|\baxe\.run\(/;
  return source
    .split("\n")
    .flatMap((text, i) => (reach.test(text) ? [i + 1] : []));
}

/** Every `.ts`/`.tsx` under `dir`, as paths relative to it. */
function sources(dir: string): string[] {
  return readdirSync(dir, { recursive: true, encoding: "utf8" }).filter(
    (f) => f.endsWith(".ts") || f.endsWith(".tsx"),
  );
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

  it("the reach check sees every way in, and passes the shared instrument's import", () => {
    expect(
      directAxe(
        [
          'import AxeBuilder from "@axe-core/playwright";',
          "import { AxeBuilder } from '@axe-core/playwright';",
          'const m = await import("@axe-core/playwright");',
          'const m = require( "@axe-core/playwright" );',
          "await page.evaluate(() => window.axe.run(document));",
          'import { AxeBuilder } from "./a11y-scan";',
          "// `@axe-core/playwright` is pinned exact",
        ].join("\n"),
      ),
    ).toEqual([1, 2, 3, 4, 5]);
  });

  it("every e2e scan goes through the shared instrument, which waits for rest", () => {
    const dir = path.join(import.meta.dirname, "e2e");
    const files = sources(dir);
    // The instrument itself reaches axe, so a miss here is the check reading nothing.
    expect(
      directAxe(readFileSync(path.join(dir, INSTRUMENT), "utf8")),
    ).not.toEqual([]);
    expect(
      files
        .filter((f) => f !== INSTRUMENT)
        .flatMap((f) =>
          directAxe(readFileSync(path.join(dir, f), "utf8")).map(
            (line) => `${f}:${line}`,
          ),
        ),
    ).toEqual([]);
  });
});
