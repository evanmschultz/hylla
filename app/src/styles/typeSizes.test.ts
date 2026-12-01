import { glob, readFile } from "node:fs/promises";
import path from "node:path";
import { TEXT_ROLE_NAMES } from "@/modules/settings/fontSettings";
import { beforeAll, describe, expect, it } from "vitest";
import { APP, loadAppDesign } from "./tailwindDesign";

// ONE TYPE SCALE, TWO WEIGHTS. Every text size in src/ is a role
// (`text-small` … `text-page`, each reading `--fs-<role>`), and every weight is
// the chosen one or bold. The compiler is the oracle for what a class draws:
// a size or weight any other class sets is refused, whatever it is spelled as.

type Design = Awaited<ReturnType<typeof loadAppDesign>>;

let design: Design;
let cssFor: (token: string) => string | null;

beforeAll(async () => {
  design = await loadAppDesign();
  const cache = new Map<string, string | null>();
  cssFor = (token) => {
    if (!cache.has(token))
      cache.set(token, design.candidatesToCss([token])[0] ?? null);
    return cache.get(token) ?? null;
  };
}, 60_000);

/** A token's own utility, without its variants or its `!`. */
function utilityOf(token: string): string {
  let depth = 0;
  let cut = 0;
  for (let i = 0; i < token.length; i++) {
    const c = token[i];
    if (c === "[" || c === "(") depth++;
    else if (c === "]" || c === ")") depth--;
    else if (c === ":" && depth === 0) cut = i + 1;
  }
  return token.slice(cut).replace(/^!|!$/g, "");
}

const ROLE_CLASS = new Map(TEXT_ROLE_NAMES.map((r) => [`text-${r}`, r]));
const SIZE = /(?<![\w-])font-size:\s*([^;}]+)/g;
const WEIGHT = /(?<![\w-])font-weight:\s*([^;}]+)/g;

/** Why a class token breaks the rule, or null when it does not. */
function judge(token: string): string | null {
  const css = cssFor(token);
  if (css === null) return null;
  const utility = utilityOf(token);
  for (const m of css.matchAll(SIZE)) {
    const value = m[1].trim();
    // Inheriting is no size of its own: the role around it decides.
    if (value === "inherit") continue;
    const role = ROLE_CLASS.get(utility);
    if (role === undefined) return `${token} sets a size no role gives`;
    if (!value.startsWith(`var(--fs-${role}`))
      return `${token} draws ${value}, not --fs-${role}`;
  }
  for (const m of css.matchAll(WEIGHT)) {
    const value = m[1].trim();
    if (utility === "font-normal" && value.startsWith("var(--weight-normal"))
      continue;
    if (utility === "font-bold" && value.startsWith("var(--weight-bold"))
      continue;
    return `${token} sets a weight that is neither the chosen one nor bold`;
  }
  return null;
}

/** Source with whole-line `//` comments taken out: commented code draws nothing. */
function withoutLineComments(src: string): string {
  return src.replace(/^\s*\/\/.*$/gm, "");
}

/** Every token of every string literal in `src`: a class list is one. */
function tokensIn(src: string): string[] {
  const literals = [
    ...[...src.matchAll(/"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'/g)].map(
      (m) => m[1] ?? m[2] ?? "",
    ),
    ...[...src.matchAll(/`((?:[^`\\]|\\.)*)`/g)].map((m) =>
      m[1].replace(/\$\{[^}]*\}/g, " "),
    ),
  ];
  return literals.flatMap((l) => l.trim().split(/\s+/).filter(Boolean));
}

/**
 * Sizes set in a stylesheet that are no role, each for a reason good UI calls
 * for, by file and the value that marks it: the whole value, or a part of it
 * where the rest of the value is a role.
 */
interface SizeException {
  file: string;
  has: string;
  match: "whole" | "part";
  why: string;
}

/** A value with its runs of whitespace made one space, so a reflow is no change. */
const collapsed = (v: string) => v.replace(/\s+/g, " ").trim();

/** Whether a stylesheet's size value is the exception's. */
function exceptionAllows(e: SizeException, value: string): boolean {
  return e.match === "whole"
    ? collapsed(value) === collapsed(e.has)
    : value.includes(e.has);
}

/** Every font-size value in a stylesheet, its comments and !important left out. */
function sizeValuesIn(css: string): string[] {
  return [...css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(SIZE)].map((m) =>
    m[1].replace(/!important/, "").trim(),
  );
}

const CSS_SIZE_EXCEPTIONS: ReadonlyArray<SizeException> = [
  {
    file: "src/mobile/phoneInputs.css",
    has: "max(16px,",
    match: "part",
    why: "iOS zooms the page into a field under 16px and never zooms back: fields are floored at 16px, a larger role kept",
  },
  {
    file: "src/features/kanban/pdf/pdfView.css",
    has: "var(--font-height)",
    match: "part",
    why: "a PDF's selectable text layer is sized to the page's own glyphs, under the drawn page",
  },
  {
    file: "src/features/flow/flow.css",
    has: "min(var(--fs-page, 1.125rem), max(var(--fs-section, 0.875rem), calc(var(--fs-body, 0.75rem) / var(--flow-k, 1))))",
    match: "whole",
    why: "the flow view is drawn under a zoom; a title is its role divided by the zoom, floored at a role, so it stays readable on screen at any zoom",
  },
  {
    file: "src/features/flow/flow.css",
    has: "max(var(--fs-section, 0.875rem), calc(var(--fs-body, 0.75rem) / var(--flow-k, 1)))",
    match: "whole",
    why: "the flow view is drawn under a zoom; a title is its role divided by the zoom, floored at a role, so it stays readable on screen at any zoom",
  },
  {
    file: "src/features/flow/flow.css",
    has: "max(var(--fs-body, 0.75rem), calc(var(--fs-small, 0.6875rem) / var(--flow-k, 1)))",
    match: "whole",
    why: "the flow view is drawn under a zoom; a title is its role divided by the zoom, floored at a role, so it stays readable on screen at any zoom",
  },
];

/** Weights set in a stylesheet that are no General weight, each for a reason. */
const CSS_WEIGHT_EXCEPTIONS: ReadonlyArray<{
  file: string;
  value: string;
  why: string;
}> = [
  {
    file: "src/features/kanban/pdf/pdfView.css",
    value: "normal",
    why: "a PDF's invisible text layer is measured by pdf.js at normal weight; drawn at another, Find's marks land letters off the page's words",
  },
];

describe("text sizes and weights", () => {
  it("every role is a class that reads its own variable", () => {
    for (const role of TEXT_ROLE_NAMES) {
      expect(cssFor(`text-${role}`), role).toMatch(
        new RegExp(`font-size:\\s*var\\(--fs-${role}`),
      );
    }
  });

  // Bold is thicker, never larger.
  it("bold and normal set a weight and nothing else", () => {
    for (const w of ["font-bold", "font-normal"]) {
      const css = cssFor(w) ?? "";
      expect(css).not.toMatch(SIZE);
      expect(css, w).toMatch(WEIGHT);
    }
    expect(cssFor("font-bold")).toMatch(/font-weight:\s*var\(--weight-bold/);
    expect(cssFor("font-normal")).toMatch(
      /font-weight:\s*var\(--weight-normal/,
    );
  });

  // Markup the app does not write (Streamdown's bold, headings and table
  // heads are `font-semibold`) is bold at the bold weight, never the normal
  // one; its lighter steps are the chosen weight. The app's own source still
  // writes only `font-bold` and `font-normal` (below).
  it.each([
    ["font-semibold", "bold"],
    ["font-extrabold", "bold"],
    ["font-black", "bold"],
    ["font-medium", "normal"],
    ["font-light", "normal"],
    ["font-extralight", "normal"],
    ["font-thin", "normal"],
  ])("markup the app does not write: %s is the %s weight", (token, weight) => {
    const css = cssFor(token) ?? "";
    expect(css).not.toMatch(SIZE);
    expect(css).toMatch(
      new RegExp(`font-weight:\\s*var\\(--weight-${weight}[,)]`),
    );
  });

  // The positive control: the oracle refuses what it exists to refuse, under
  // every spelling.
  it.each([
    ["text-sm", /no role/],
    ["text-xs", /no role/],
    ["text-2xl", /no role/],
    ["text-[13px]", /no role/],
    ["text-[0.75rem]", /no role/],
    ["md:text-[0.8125rem]", /no role/],
    ["data-[x=y]:text-base", /no role/],
    ["text-[length:13px]", /no role/],
    ["font-medium", /weight/],
    ["font-semibold", /weight/],
    ["hover:font-light", /weight/],
    ["font-[550]", /weight/],
  ])("refuses %s", (token, why) => {
    expect(judge(token)).toMatch(why);
  });

  it.each([
    "text-small",
    "text-body",
    "text-label",
    "text-section",
    "text-panel",
    "text-page",
    "md:text-section",
    "text-label!",
    "font-bold",
    "font-normal",
    "text-[length:inherit]",
    "text-muted-foreground",
    "text-left",
    "font-mono",
  ])("allows %s", (token) => {
    expect(judge(token)).toBeNull();
  });

  it("no class in src/ sets a size no role gives, or a third weight", async () => {
    const found = new Set<string>();
    let judged = 0;
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$|\.test-support\.tsx?$/.test(rel)) continue;
      const src = withoutLineComments(
        await readFile(path.join(APP, rel), "utf8"),
      );
      for (const token of tokensIn(src)) {
        if (!/(^|:|!)(text-|font-)/.test(token)) continue;
        judged += 1;
        const why = judge(token);
        if (why) found.add(`${rel}: ${why}`);
      }
    }
    expect(judged).toBeGreaterThan(1_000);
    expect([...found].sort()).toEqual([]);
  }, 120_000);

  it("no inline style sets a size or weight outside the roles and weights", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$|\.test-support\.tsx?$/.test(rel)) continue;
      const src = withoutLineComments(
        await readFile(path.join(APP, rel), "utf8"),
      );
      for (const m of src.matchAll(/\bfontSize:\s*([^,\n]+)/g)) {
        judged += 1;
        const v = m[1].trim();
        // A literal size: a string or a number written into the source.
        const literal = /^["'`]/.test(v) || /^\d/.test(v);
        if (!literal) continue;
        if (
          /var\(--(fs-|editor-font-size)/.test(v) ||
          /^`\$\{\w+\}px`$/.test(v)
        )
          continue;
        found.push(`${rel}: fontSize ${v}`);
      }
      for (const m of src.matchAll(/\bfontWeight:\s*([^,\n]+)/g)) {
        judged += 1;
        const v = m[1].trim();
        if (!/^["'`]/.test(v) && !/^\d/.test(v)) continue;
        if (/var\(--(weight-|code-font-weight|terminal-font-weight)/.test(v))
          continue;
        found.push(`${rel}: fontWeight ${v}`);
      }
    }
    expect(judged).toBeGreaterThan(10);
    expect(found).toEqual([]);
  }, 60_000);

  it("no stylesheet sets a size or weight outside the roles and weights", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.css", { cwd: APP })) {
      const css = (await readFile(path.join(APP, rel), "utf8")).replace(
        /\/\*[\s\S]*?\*\//g,
        "",
      );
      for (const rule of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        // A face's own weight range is a descriptor, not a weight drawn.
        if (/@font-face/.test(rule[1])) continue;
        for (const m of rule[2].matchAll(SIZE)) {
          judged += 1;
          const v = m[1].replace(/!important/, "").trim();
          if (/var\(--(fs-|editor-font-size)/.test(v) && !/max\(/.test(v))
            continue;
          if (v === "inherit") continue;
          if (
            CSS_SIZE_EXCEPTIONS.some(
              (e) => e.file === rel && exceptionAllows(e, v),
            )
          )
            continue;
          found.push(`${rel}: ${rule[1].trim()} font-size ${v}`);
        }
        for (const m of rule[2].matchAll(WEIGHT)) {
          judged += 1;
          const v = m[1].replace(/!important/, "").trim();
          if (
            v === "inherit" ||
            /^var\(--(weight-|code-font-weight|terminal-font-weight)/.test(v) ||
            CSS_WEIGHT_EXCEPTIONS.some((e) => e.file === rel && v === e.value)
          )
            continue;
          found.push(`${rel}: ${rule[1].trim()} font-weight ${v}`);
        }
      }
    }
    expect(judged).toBeGreaterThan(15);
    expect(found).toEqual([]);
  }, 60_000);

  // Each exception is still where it says, so a stale entry cannot hide one.
  it("every stylesheet exception is still in its file", async () => {
    for (const e of CSS_SIZE_EXCEPTIONS) {
      const css = await readFile(path.join(APP, e.file), "utf8");
      expect(
        sizeValuesIn(css).some((v) => exceptionAllows(e, v)),
        `${e.file}: ${e.why}`,
      ).toBe(true);
    }
  });

  // The whole value only: an exception inside a larger value, or a value
  // wrapped around one, is no exception; whitespace alone changes nothing.
  it("takes a whole-value exception only as the whole value", () => {
    const inner: SizeException = {
      file: "x.css",
      has: "max(var(--fs-section, 0.875rem), calc(var(--fs-body, 0.75rem) / var(--flow-k, 1)))",
      match: "whole",
      why: "",
    };
    const outer = `min(var(--fs-page, 1.125rem), ${inner.has})`;
    expect(exceptionAllows(inner, inner.has)).toBe(true);
    expect(
      exceptionAllows(inner, inner.has.replace(", calc", ",\n    calc")),
    ).toBe(true);
    expect(exceptionAllows(inner, outer)).toBe(false);
    expect(exceptionAllows(inner, `min(2rem, ${inner.has})`)).toBe(false);
    // A stale entry is not found inside another declaration's value.
    expect(
      sizeValuesIn(`.a { font-size: ${outer}; }`).some((v) =>
        exceptionAllows(inner, v),
      ),
    ).toBe(false);
    // A part entry still matches inside its value.
    const part: SizeException = {
      file: "y.css",
      has: "max(16px,",
      match: "part",
      why: "",
    };
    expect(exceptionAllows(part, "max(16px, var(--fs-body))")).toBe(true);
  });
});
