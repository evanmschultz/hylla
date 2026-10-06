import { glob, readFile } from "node:fs/promises";
import path from "node:path";
import { type ComponentType, createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeAll, describe, expect, it } from "vitest";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Toggle } from "@/components/ui/toggle";
import { APP, loadAppDesign, STYLES } from "./tailwindDesign";

// No box is rounded into a pill (DL-545): `rounded-full` is for circles, every
// other corner is a step of the one corner size, `--radius` (DL-425), and a
// step is never used on a box shorter than the step is for, so its corner
// stays within about a quarter of the box's shorter side. The compiler is the
// oracle for what a class draws and how big a box it sizes.

type Design = Awaited<ReturnType<typeof loadAppDesign>>;

const STEPS = ["xs", "sm", "md", "lg", "xl", "2xl", "3xl", "4xl"] as const;

let design: Design;
let cssFor: (token: string) => string | null;
/** The declared `--radius`, in rem. */
let radius: number;
/** Each step's floor, in rem: the shortest box side it may round. */
const floorOf = new Map<string, number>();

beforeAll(async () => {
  design = await loadAppDesign();
  const cache = new Map<string, string | null>();
  cssFor = (token) => {
    if (!cache.has(token))
      cache.set(token, design.candidatesToCss([token])[0] ?? null);
    return cache.get(token) ?? null;
  };
  const globals = await readFile(path.join(STYLES, "globals.css"), "utf8");
  const declared = /^\s*--radius:\s*([^;]+);/m.exec(globals)?.[1] ?? "";
  radius = Number(/^(\d*\.?\d+)rem$/.exec(declared.trim())?.[1] ?? Number.NaN);
  for (const step of STEPS) {
    const value = design.resolveThemeValue(`--radius-${step}`) ?? "";
    const capped =
      /^min\(var\(--radius\),\s*calc\((\d*\.?\d+)rem\s*\/\s*4\)\)$/.exec(value);
    if (capped) floorOf.set(step, Number(capped[1]));
    else if (value === "var(--radius)") floorOf.set(step, 4 * radius);
  }
}, 60_000);

// ---------------------------------------------------------------- lengths

/** A value with each theme variable put in, or its fallback where unset. */
function resolved(expr: string): Num | null {
  let s = expr.trim();
  for (let i = 0; i < 20 && s.includes("var("); i++) {
    s = s.replace(
      /var\((--[\w-]+)(?:,\s*([^()]*(?:\([^()]*\))?[^()]*))?\)/,
      (_, name: string, fallback?: string) =>
        design.resolveThemeValue(name) ?? fallback ?? "?",
    );
  }
  if (/[?%]|v[hw]|dvh|cq|em\b(?<!rem)|auto|fit|content|fr\b/.test(s))
    return null;
  return evaluate(s.replace(/calc\(/g, "("));
}

/** A CSS length in rem, or null when it depends on layout (%, vh, auto...). */
function rem(expr: string): number | null {
  const v = resolved(expr);
  return v && v.unit === "rem" ? v.n : null;
}

/** A unitless value, such as a line height. */
function plain(expr: string): number | null {
  const v = resolved(expr);
  return v && v.unit === "none" ? v.n : null;
}

type Num = { n: number; unit: "rem" | "none" };

/** Arithmetic over rem, px (at the 16px root) and plain numbers. */
function evaluate(src: string): Num | null {
  const tokens = src.match(/\d*\.?\d+(?:rem|px)?|[-+*/(),]|min|max/g);
  if (!tokens || tokens.join("") !== src.replace(/\s+/g, "")) return null;
  let i = 0;
  const atom = (): Num | null => {
    const t = tokens[i++];
    if (t === "(") {
      const v = sum();
      i++;
      return v;
    }
    if (t === "-") {
      const v = atom();
      return v && { ...v, n: -v.n };
    }
    if (t === "min" || t === "max") {
      i++;
      const args: Num[] = [];
      for (;;) {
        const v = sum();
        if (!v) return null;
        args.push(v);
        if (tokens[i++] !== ",") break;
      }
      const pick = t === "min" ? Math.min : Math.max;
      return { n: pick(...args.map((a) => a.n)), unit: args[0].unit };
    }
    const m = /^(\d*\.?\d+)(rem|px)?$/.exec(t ?? "");
    if (!m) return null;
    const n = Number(m[1]);
    if (m[2] === "px") return { n: n / 16, unit: "rem" };
    return { n, unit: m[2] ? "rem" : "none" };
  };
  const product = (): Num | null => {
    let v = atom();
    while (v && (tokens[i] === "*" || tokens[i] === "/")) {
      const op = tokens[i++];
      const r = atom();
      if (!r) return null;
      v = {
        n: op === "*" ? v.n * r.n : v.n / r.n,
        unit: v.unit === "rem" || r.unit === "rem" ? "rem" : "none",
      };
    }
    return v;
  };
  const sum = (): Num | null => {
    let v = product();
    while (v && (tokens[i] === "+" || tokens[i] === "-")) {
      const op = tokens[i++];
      const r = product();
      if (!r) return null;
      v = { n: op === "+" ? v.n + r.n : v.n - r.n, unit: v.unit };
    }
    return v;
  };
  const v = sum();
  return i === tokens.length ? v : null;
}

// ---------------------------------------------------------------- classes

/** A token's variants, if any, and its own utility. */
function split(token: string): { variants: string; utility: string } {
  let depth = 0;
  let cut = 0;
  for (let i = 0; i < token.length; i++) {
    const c = token[i];
    if (c === "[" || c === "(") depth++;
    else if (c === "]" || c === ")") depth--;
    else if (c === ":" && depth === 0) cut = i + 1;
  }
  return {
    variants: token.slice(0, cut),
    utility: token.slice(cut).replace(/^!|!$/g, ""),
  };
}

function declarations(token: string): Map<string, string> {
  const out = new Map<string, string>();
  const css = cssFor(token) ?? "";
  for (const m of css.matchAll(/(?:^|[{;\s])([a-z-]+):\s*([^;{}]+);/g))
    out.set(m[1], m[2].trim());
  return out;
}

type Box = { side: number | null; circle: boolean };

/**
 * The box a class string sizes, from its own (unvaried) utilities: its
 * shorter side where any side is known, else its height from padding and
 * one line of text. Null where nothing in the string decides it.
 */
function boxOf(tokens: string[]): Box {
  let height: number | null = null;
  let width: number | null = null;
  let minHeight: number | null = null;
  let padTop: number | null = null;
  let padBottom: number | null = null;
  let borderTop = 0;
  let borderBottom = 0;
  let fontSize: number | null = null;
  let textLine: string | null = null;
  let leading: string | null = null;
  let square = false;
  for (const token of tokens) {
    const { variants, utility } = split(token);
    if (variants) continue;
    if (utility === "aspect-square") square = true;
    const d = declarations(utility);
    const w = d.get("width");
    if (w && w === d.get("height")) square = !/%|auto|fit|content/.test(w);
    if (d.has("height")) height = rem(d.get("height") ?? "") ?? height;
    if (d.has("width")) width = rem(d.get("width") ?? "") ?? width;
    if (d.has("min-height")) minHeight = rem(d.get("min-height") ?? "");
    for (const [prop, val] of d) {
      const v = rem(val);
      if (v === null) continue;
      if (prop === "padding" || prop === "padding-block")
        padTop = padBottom = v;
      if (prop === "padding-top") padTop = v;
      if (prop === "padding-bottom") padBottom = v;
      if (prop === "border-width" || prop === "border-block-width")
        borderTop = borderBottom = v;
      if (prop === "border-top-width") borderTop = v;
      if (prop === "border-bottom-width") borderBottom = v;
    }
    if (d.has("font-size")) {
      fontSize = rem(d.get("font-size") ?? "") ?? fontSize;
      textLine = d.get("line-height") ?? null;
    }
    if (/^leading-/.test(utility)) leading = d.get("line-height") ?? null;
  }
  // A box that stacks or scrolls children is as tall as they are; only a
  // single line's box is sized by its padding and text.
  const stacks = tokens.some((t) =>
    /^(flex-col|grid|overflow-|space-y-|max-h-|p-)/.test(split(t).utility),
  );
  if (
    height === null &&
    padTop !== null &&
    padBottom !== null &&
    (fontSize !== null || !stacks)
  ) {
    const line = leading ?? textLine;
    // Text with no size of its own inherits one; the smallest the app's
    // controls inherit is `text-xs`, so the box is at least that tall. Text
    // with no line height of its own takes the page's 1.5.
    const size = fontSize ?? 0.75;
    const lh =
      line === null
        ? fontSize === null
          ? 1
          : 1.5 * size
        : (rem(line) ?? (plain(line) ?? 1.5) * size);
    height = padTop + padBottom + borderTop + borderBottom + lh;
  }
  if (minHeight !== null) height = Math.max(height ?? 0, minHeight);
  const sides = [height, width].filter((v): v is number => v !== null);
  return { side: sides.length ? Math.min(...sides) : null, circle: square };
}

/** A radius value: a pill's, one taken from `--radius`, or a fixed size. */
function kindOf(value: string): "full" | "variable" | "fixed" {
  const v = value.replace(/!important/, "").trim();
  if (/infinity|9{3,}|50%/.test(v)) return "full";
  if (/^var\(--radius(-[\w]+)?\)$/.test(v) || /^(0|0px|inherit|none)$/.test(v))
    return "variable";
  return "fixed";
}

/** Why a class string breaks the rule, or null when it does not. */
function judge(classString: string): string | null {
  const tokens = classString.trim().split(/\s+/).filter(Boolean);
  const box = boxOf(tokens);
  // As `cn` merges: a later corner on the same side and variants wins.
  const corners = new Map<string, string>();
  for (const token of tokens) {
    const { variants, utility } = split(token);
    const side = /^rounded(-(?:[trblse]{1,2}))?(?:-|$)/.exec(utility);
    if (side) corners.set(`${variants}|${side[1] ?? ""}`, token);
  }
  for (const token of corners.values()) {
    const { utility } = split(token);
    const css = cssFor(token);
    if (!css) return `${token} is no corner class`;
    for (const m of css.matchAll(/border(?:-[a-z]+)*-radius:\s*([^;}]+)/g)) {
      const kind = kindOf(m[1]);
      if (kind === "full" && !box.circle) return `${token} is a pill`;
      if (kind === "fixed") return `${token} is a fixed corner`;
    }
    const step = /^rounded(?:-[trblse]{1,2})?-([\w]+)$/.exec(utility)?.[1];
    const floor = step ? floorOf.get(step) : undefined;
    if (floor !== undefined && box.side !== null && box.side < floor - 1e-6)
      return `${token} rounds a ${box.side}rem box; it is for ${floor}rem and up`;
  }
  return null;
}

// ---------------------------------------------------------------- sources

/** Source with whole-line `//` comments taken out: commented code draws nothing. */
function withoutLineComments(src: string): string {
  return src.replace(/^\s*\/\/.*$/gm, "");
}

/** Tokens that could syntactically be a class at all. */
const TOKENISH = /^[A-Za-z0-9[\]!@#$%&*_:./>~+()'"=,-]+$/;

function literalsIn(src: string): string[] {
  return [
    ...[...src.matchAll(/"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'/g)].map(
      (m) => m[1] ?? m[2] ?? "",
    ),
    ...[...src.matchAll(/`((?:[^`\\]|\\.)*)`/g)].map((m) =>
      m[1].replace(/\$\{[^}]*\}/g, " "),
    ),
  ].filter((literal) => {
    const tokens = literal.trim().split(/\s+/).filter(Boolean);
    return tokens.length > 0 && tokens.every((t) => TOKENISH.test(t));
  });
}

/** The text of each call to `name(`, up to its closing parenthesis. */
function callsTo(src: string, name: string): string[] {
  const out: string[] = [];
  const re = new RegExp(`\\b${name}\\(`, "g");
  for (const m of src.matchAll(re)) {
    let depth = 0;
    let quote: string | null = null;
    const start = (m.index ?? 0) + m[0].length - 1;
    for (let i = start; i < src.length; i++) {
      const c = src[i];
      if (quote) {
        if (c === "\\") i++;
        else if (c === quote) quote = null;
        continue;
      }
      if (c === '"' || c === "'" || c === "`") quote = c;
      else if (c === "(") depth++;
      else if (c === ")" && --depth === 0) {
        out.push(src.slice(start + 1, i));
        break;
      }
    }
  }
  return out;
}

/**
 * Every class string a file can put on one element: each literal; all the
 * literals of one `cn(...)` together; a `cva` base with each of its variants.
 */
function classStringsIn(src: string): string[] {
  const out = literalsIn(src);
  for (const call of callsTo(src, "cn")) {
    const lits = literalsIn(call);
    if (lits.length > 1) out.push(lits.join(" "));
  }
  for (const call of callsTo(src, "cva")) {
    const [base, ...variants] = literalsIn(call);
    for (const v of variants) out.push(`${base} ${v}`);
  }
  return out;
}

/** The text of each opening tag `<Name ...>`, up to its own closing `>`. */
function tagsOf(src: string, name: string): string[] {
  const out: string[] = [];
  for (const m of src.matchAll(new RegExp(`<${name}(?=[\\s/>])`, "g"))) {
    let depth = 0;
    let quote: string | null = null;
    for (let i = (m.index ?? 0) + m[0].length; i < src.length; i++) {
      const c = src[i];
      if (quote) {
        if (c === "\\") i++;
        else if (c === quote) quote = null;
        continue;
      }
      if ((c === '"' || c === "'") && depth > 0) quote = c;
      else if (c === '"' && depth === 0) quote = c;
      else if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) {
        out.push(src.slice(m.index ?? 0, i + 1));
        break;
      }
    }
  }
  return out;
}

/** An attribute's literal strings: its own, or every one in its `{...}`. */
function attrLiterals(tag: string, attr: string): string[] | null {
  const at = new RegExp(`\\s${attr}=`).exec(tag);
  if (!at) return null;
  const start = at.index + at[0].length;
  if (tag[start] === '"')
    return [tag.slice(start + 1, tag.indexOf('"', start + 1))];
  let depth = 0;
  for (let i = start; i < tag.length; i++) {
    if (tag[i] === "{") depth++;
    else if (tag[i] === "}" && --depth === 0)
      return [
        ...tag.slice(start, i).matchAll(/"([^"\n]*)"|'([^'\n]*)'|`([^`]*)`/g),
      ].map((m) => (m[1] ?? m[2] ?? m[3] ?? "").replace(/\$\{[^}]*\}/g, " "));
  }
  return null;
}

/** Shared controls whose corner is set for their own height, by name. */
const SHARED: ReadonlyArray<
  readonly [string, ComponentType<Record<string, unknown>>]
> = [
  ["Button", Button as ComponentType<Record<string, unknown>>],
  ["Input", Input as ComponentType<Record<string, unknown>>],
  ["Toggle", Toggle as ComponentType<Record<string, unknown>>],
  ["Badge", Badge as ComponentType<Record<string, unknown>>],
];

/**
 * The classes each use of a shared control draws: the control rendered with
 * the use's literal `size` (each one it may take) and `className`, so a use
 * that makes the control shorter is judged with the corner it keeps.
 */
function sharedUsesIn(src: string): string[] {
  const out: string[] = [];
  for (const [name, Comp] of SHARED) {
    for (const tag of tagsOf(src, name)) {
      const className = (attrLiterals(tag, "className") ?? []).join(" ");
      const sizes = attrLiterals(tag, "size")?.filter((s) =>
        /^[\w-]+$/.test(s),
      ) ?? [undefined];
      for (const size of sizes.length ? sizes : [undefined]) {
        const html = renderToStaticMarkup(
          createElement(Comp, { size, className }),
        );
        out.push(/class="([^"]*)"/.exec(html)?.[1] ?? "");
      }
    }
  }
  return out;
}

// The frame Hylla draws for its own window where the OS gives none: it matches
// the platform's window corner, which no app setting moves.
const WINDOW_FRAME = /html\[data-chrome="borderless"\]/;

describe("corners", () => {
  it("declares the corner size in rem", () => {
    expect(radius).toBeGreaterThan(0);
  });

  // A step is the one corner size, capped at a quarter of the shortest box it
  // is for; floors rise with the step, and the uncapped steps' floor is four
  // corners, so a larger `--radius` raises it and names every box too short.
  it("every step is the one corner size, capped for its smallest box", () => {
    let last = 0;
    for (const step of STEPS) {
      expect(cssFor(`rounded-${step}`), step).toMatch(
        new RegExp(`border-radius:\\s*var\\(--radius-${step}\\);`),
      );
      const floor = floorOf.get(step);
      expect(floor, `--radius-${step}`).toBeDefined();
      expect(floor ?? 0, step).toBeGreaterThanOrEqual(last);
      last = floor ?? 0;
    }
  });

  // The positive control: the oracle fires on what it exists to refuse.
  it.each([
    ["rounded-full px-2 text-xs", /pill/],
    ["rounded-[9999px] px-2", /pill/],
    ["h-4 w-6 rounded-full", /pill/],
    ["size-full rounded-full", /pill/],
    // A size under a variant sizes something else, not this box.
    ["inline-flex h-5 rounded-full px-2 [&>svg]:size-3!", /pill/],
    ["rounded-[5px] border", /fixed/],
    ["rounded-[0.75rem]", /fixed/],
    ["rounded", /fixed/],
    // The steps against the boxes they round.
    ["flex h-6 w-1 rounded-lg bg-border", /0\.25rem box/],
    ["h-1 w-10 rounded-sm", /0\.25rem box/],
    ["inline-flex h-[18px] rounded-md px-1", /1\.125rem box/],
    ["rounded-lg px-1.5 py-0.5 text-[0.6875rem]", /1\.28125rem box/],
    ["rounded-xl px-3 py-1.5 text-xs", /1\.75rem box/],
    ["h-9 rounded-2xl px-3", /2\.25rem box/],
    ["h-6 rounded-lg px-2", /1\.5rem box/],
  ])("refuses %s", (classes, why) => {
    expect(judge(classes)).toMatch(why);
  });

  it.each([
    "size-2 rounded-full bg-primary",
    "size-(--touch-target) rounded-full",
    "aspect-square size-4 rounded-full",
    "h-1 w-10 rounded-xs",
    "rounded-sm bg-muted px-1.5 py-0.5 text-[0.625rem] leading-none",
    "h-5 rounded-md px-2",
    "h-8 rounded-lg px-3",
    "h-9 rounded-xl px-3",
    "rounded-2xl p-6",
    "rounded-lg border px-3",
    "rounded-[inherit]",
  ])("allows %s", (classes) => {
    expect(judge(classes)).toBeNull();
  });

  it.each([
    "rounded-lg px-2 py-0.5",
    "inline-flex items-center rounded-xl border px-3 py-2",
  ])("refuses %s, sized by the text it inherits", (classes) => {
    expect(judge(classes)).toMatch(/box/);
  });

  it("leaves a box that stacks its children unsized", () => {
    expect(judge("flex flex-col rounded-3xl p-1.5")).toBeNull();
  });

  // One element's classes are often spread over several literals.
  it("joins the literals that land on one element", () => {
    const cvaSrc = `const v = cva("inline-flex rounded-xl", { variants: { size: { xs: "h-6 px-2", lg: "h-10" } } });`;
    const cnSrc = `cn("rounded-sm bg-muted", vertical ? "h-10 w-1" : "h-1 w-10")`;
    const judged = [...classStringsIn(cvaSrc), ...classStringsIn(cnSrc)]
      .map(judge)
      .filter(Boolean);
    expect(judged).toEqual([
      expect.stringMatching(/rounded-xl rounds a 1\.5rem box/),
      expect.stringMatching(/rounded-sm rounds a 0\.25rem box/),
    ]);
  });

  it("judges a shared control as each use draws it", () => {
    const src = `<Button className="h-6 px-2">x</Button>
      <Button size="sm">y</Button>
      <Input className="h-7" onChange={(e) => go(e.target.value > "")} />`;
    expect(sharedUsesIn(src).map(judge)).toEqual([
      expect.stringMatching(/rounded-xl rounds a 1\.5rem box/),
      null,
      null,
    ]);
  });

  it("no use of a shared control draws an oversized step", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.tsx", { cwd: APP })) {
      if (/\.test\.tsx$|^src\/components\/ui\//.test(rel)) continue;
      const src = withoutLineComments(
        await readFile(path.join(APP, rel), "utf8"),
      );
      for (const classes of sharedUsesIn(src)) {
        judged += 1;
        const why = judge(classes);
        // A use's own classes come last in the merged string.
        if (why) found.push(`${rel}: ${why} (…${classes.slice(-60)})`);
      }
    }
    expect(judged).toBeGreaterThan(100);
    expect([...new Set(found)]).toEqual([]);
  }, 120_000);

  it("no class string in src/ draws a pill, a fixed corner or an oversized step", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$/.test(rel)) continue;
      const src = withoutLineComments(
        await readFile(path.join(APP, rel), "utf8"),
      );
      for (const literal of classStringsIn(src)) {
        if (!literal.includes("rounded")) continue;
        judged += 1;
        const why = judge(literal);
        if (why) found.push(`${rel}: ${why} (${literal.trim().slice(0, 70)})`);
      }
    }
    expect(judged).toBeGreaterThan(300);
    expect([...new Set(found)]).toEqual([]);
  }, 120_000);

  it("no stylesheet or editor theme draws a pill or a fixed corner", async () => {
    const found: string[] = [];
    let judged = 0;
    for await (const rel of glob("src/**/*.css", { cwd: APP })) {
      const css = await readFile(path.join(APP, rel), "utf8");
      for (const rule of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (WINDOW_FRAME.test(rule[1])) continue;
        for (const m of rule[2].matchAll(
          /(?:^|[;\s])border(?:-[a-z]+)*-radius:\s*([^;}]+)/g,
        )) {
          judged += 1;
          if (kindOf(m[1]) !== "variable")
            found.push(`${rel}: ${rule[1].trim()} has ${m[1]}`);
        }
      }
    }
    for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
      if (/\.test\.tsx?$/.test(rel)) continue;
      const src = withoutLineComments(
        await readFile(path.join(APP, rel), "utf8"),
      );
      for (const m of src.matchAll(
        /\bborder(?:\w*)Radius:\s*["'`]([^"'`]+)/g,
      )) {
        judged += 1;
        if (kindOf(m[1]) !== "variable") found.push(`${rel}: ${m[1]}`);
      }
    }
    expect(judged).toBeGreaterThan(20);
    expect(found).toEqual([]);
  }, 60_000);
});
