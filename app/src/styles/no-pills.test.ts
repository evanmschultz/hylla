import { glob, readFile } from "node:fs/promises";
import path from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
import { APP, loadAppDesign } from "./tailwindDesign";

// Nothing but a circle is fully rounded (DL-545), and every other corner is
// the one corner size, `--radius` (DL-425), so setting it moves every surface.
// The compiler is the oracle: a utility counts by the CSS it emits, so a new
// spelling of a pill or a fixed corner is caught without being listed here.

type Kind = "full" | "variable" | "fixed";

/** A radius value: a pill's, one taken from `--radius`, or a fixed size. */
function kindOf(value: string): Kind {
  const v = value.trim();
  if (/infinity|9{3,}|50%/.test(v)) return "full";
  if (/var\(--radius\b/.test(v) || /^(0|0px|inherit|none)$/.test(v))
    return "variable";
  return "fixed";
}

function radiiIn(css: string): Kind[] {
  return [...css.matchAll(/border(?:-[a-z]+)*-radius:\s*([^;}]+)/g)].map((m) =>
    kindOf(m[1]),
  );
}

/** An element whose two sides are equal is a circle, not a pill. */
const CIRCLE = /(?:^|:)(?:size-|aspect-square$)/;

/** Tokens that could syntactically be a class at all. */
const TOKENISH = /^[A-Za-z0-9[\]!@#$%&*_:./>~+()'"=-]+$/;

// The frame Hylla draws for its own window where the OS gives none: it matches
// the platform's window corner, which no app setting moves.
const WINDOW_FRAME = /html\[data-chrome="borderless"\]/;

let cssFor: (token: string) => string | null;

beforeAll(async () => {
  const design = await loadAppDesign();
  cssFor = (token) => design.candidatesToCss([token])[0] ?? null;
}, 60_000);

/** Why a class string breaks the rule, or null when it does not. */
function judge(classString: string): string | null {
  const tokens = classString.trim().split(/\s+/).filter(Boolean);
  const circle = tokens.some((t) => CIRCLE.test(t));
  for (const token of tokens) {
    const css = cssFor(token);
    if (!css) continue;
    for (const kind of radiiIn(css)) {
      if (kind === "full" && !circle) return `${token} is a pill`;
      if (kind === "fixed") return `${token} is a fixed corner`;
    }
  }
  return null;
}

describe("corners", () => {
  // No step is ever larger than the corner size: a multiple of it rounds a
  // short button's ends into a pill whatever value is picked.
  it("every rounded step takes the one corner size, never more", () => {
    const want: Record<string, string> = {
      xs: "calc(var(--radius) / 4)",
      sm: "calc(var(--radius) / 2)",
    };
    for (const step of ["xs", "sm", "md", "lg", "xl", "2xl", "3xl", "4xl"]) {
      const css = cssFor(`rounded-${step}`) ?? "";
      const value = /border-radius:\s*([^;]+);/.exec(css)?.[1];
      expect(value, `rounded-${step}`).toBe(want[step] ?? "var(--radius)");
    }
  });

  // The positive control: the oracle fires on what it exists to refuse.
  it("refuses a pill, a fixed corner and an unequal circle", () => {
    expect(judge("rounded-full px-2 text-xs")).toMatch(/pill/);
    expect(judge("rounded-[9999px] px-2")).toMatch(/pill/);
    expect(judge("h-4 w-6 rounded-full")).toMatch(/pill/);
    expect(judge("rounded-[5px] border")).toMatch(/fixed/);
    expect(judge("rounded-[0.75rem]")).toMatch(/fixed/);
    expect(judge("size-2 rounded-full bg-primary")).toBeNull();
    expect(judge("rounded-lg border px-3")).toBeNull();
    expect(kindOf("12px")).toBe("fixed");
    expect(kindOf("calc(var(--radius) / 4)")).toBe("variable");
  });

  it("no class string in src/ draws a pill or a fixed corner", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$/.test(rel)) continue;
      const src = await readFile(path.join(APP, rel), "utf8");
      // Quoted strings, including those inside a template's `${}`; then each
      // template's own text with its `${}` parts taken out.
      const literals = [
        ...[
          ...src.matchAll(/"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'/g),
        ].map((m) => m[1] ?? m[2] ?? ""),
        ...[...src.matchAll(/`((?:[^`\\]|\\.)*)`/g)].map((m) =>
          m[1].replace(/\$\{[^}]*\}/g, " "),
        ),
      ];
      for (const literal of literals) {
        const tokens = literal.trim().split(/\s+/).filter(Boolean);
        if (!tokens.length || !tokens.every((t) => TOKENISH.test(t))) continue;
        if (!tokens.some((t) => t.includes("rounded"))) continue;
        judged += 1;
        const why = judge(literal);
        if (why) found.push(`${rel}: ${why}`);
      }
    }
    expect(judged).toBeGreaterThan(100);
    expect(found).toEqual([]);
  }, 60_000);

  it("no stylesheet or editor theme draws a pill or a fixed corner", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.css", { cwd: APP })) {
      const css = await readFile(path.join(APP, rel), "utf8");
      for (const rule of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (WINDOW_FRAME.test(rule[1])) continue;
        for (const kind of radiiIn(rule[2])) {
          judged += 1;
          if (kind !== "variable")
            found.push(`${rel}: ${rule[1].trim()} is ${kind}`);
        }
      }
    }
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$/.test(rel)) continue;
      const src = await readFile(path.join(APP, rel), "utf8");
      for (const m of src.matchAll(/^\s*borderRadius:\s*["'`]([^"'`]+)/gm)) {
        judged += 1;
        const kind = kindOf(m[1]);
        if (kind !== "variable") found.push(`${rel}: ${m[1]} is ${kind}`);
      }
    }
    expect(judged).toBeGreaterThan(20);
    expect(found).toEqual([]);
  }, 60_000);
});
