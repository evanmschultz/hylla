import { glob, readFile } from "node:fs/promises";
import path from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
import { APP, loadAppDesign, STYLES } from "./tailwindDesign";

// No pills (DL-545, DL-551). A fully rounded corner is only for a circle or a
// shape named in ROUND_BY_NATURE; every other corner is a step of the one
// corner size, `--radius`, so one setting moves them all. The compiler is the
// oracle for what a class draws.

type Design = Awaited<ReturnType<typeof loadAppDesign>>;

const STEPS = ["xs", "sm", "md", "lg", "xl", "2xl", "3xl", "4xl"] as const;

/**
 * What may be fully round although it is no circle: a class string in `file`
 * containing `has` (or equal to it, with `exact`).
 */
const ROUND_BY_NATURE: ReadonlyArray<{
  file: string;
  has: string;
  exact?: boolean;
  why: string;
}> = [
  {
    file: "src/components/ui/switch.tsx",
    has: "peer group/switch relative inline-flex shrink-0 items-center rounded-full",
    why: "a switch's track",
  },
  {
    file: "src/components/ui/switch.tsx",
    has: "pointer-events-none block rounded-full shadow-sm",
    why: "a switch's knob",
  },
  {
    file: "src/components/ui/slider.tsx",
    has: "relative grow overflow-hidden rounded-full",
    why: "a slider's track, a switch's kin",
  },
  {
    file: "src/components/ui/slider.tsx",
    has: "block h-4 w-6 shrink-0 rounded-full",
    why: "a slider's knob, a switch's kin",
  },
  {
    file: "src/components/ui/input.tsx",
    has: "rounded-full",
    exact: true,
    why: "a search field (`type=search`)",
  },
  {
    file: "src/modules/header/SearchInline.tsx",
    has: "h-7 w-full rounded-full",
    why: "the header's search field",
  },
  {
    file: "src/modules/explorer/ExplorerSearch.tsx",
    has: "rounded-full pl-6.5",
    why: "the file search field",
  },
  {
    file: "src/settings/sections/ShortcutsSection.tsx",
    has: "h-9 rounded-full pl-9",
    why: "the shortcut search field",
  },
];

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

/**
 * A circle by its own (unvaried) classes: one `size-*`, `aspect-square`, or a
 * height matched by the same width or least width (a count badge).
 */
function isCircle(tokens: string[]): boolean {
  const own = tokens
    .map(split)
    .filter((t) => t.variants === "")
    .map((t) => t.utility);
  if (own.some((u) => /^size-/.test(u) || u === "aspect-square")) return true;
  const heights = own.flatMap((u) => /^h-(.+)$/.exec(u)?.[1] ?? []);
  return heights.some(
    (h) => own.includes(`w-${h}`) || own.includes(`min-w-${h}`),
  );
}

/** A radius value: a pill's, one taken from `--radius`, or a fixed size. */
function kindOf(value: string): "full" | "variable" | "fixed" {
  const v = value.replace(/!important/, "").trim();
  if (/infinity|9{3,}|50%/.test(v)) return "full";
  if (/^var\(--radius(-[\w]+)?\)$/.test(v) || /^(0|0px|inherit|none)$/.test(v))
    return "variable";
  return "fixed";
}

function roundByNature(file: string, classString: string): boolean {
  const s = classString.trim();
  return ROUND_BY_NATURE.some(
    (a) => a.file === file && (a.exact ? s === a.has : s.includes(a.has)),
  );
}

/** Why a class string in `file` breaks the rule, or null when it does not. */
function judge(classString: string, file = ""): string | null {
  const tokens = classString.trim().split(/\s+/).filter(Boolean);
  // As `cn` merges: a later corner on the same side and variants wins.
  const corners = new Map<string, string>();
  for (const token of tokens) {
    const { variants, utility } = split(token);
    const side = /^rounded(-(?:[trblse]{1,2}))?(?:-|$)/.exec(utility);
    if (side) corners.set(`${variants}|${side[1] ?? ""}`, token);
  }
  for (const token of corners.values()) {
    const css = cssFor(token);
    if (!css) return `${token} is no corner class`;
    for (const m of css.matchAll(/border(?:-[a-z]+)*-radius:\s*([^;}]+)/g)) {
      const kind = kindOf(m[1]);
      if (
        kind === "full" &&
        !isCircle(tokens) &&
        !roundByNature(file, classString)
      )
        return `${token} is a pill`;
      if (kind === "fixed") return `${token} is a fixed corner`;
    }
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

// The frame Hylla draws for its own window where the OS gives none: it matches
// the platform's window corner, which no app setting moves.
const WINDOW_FRAME = /html\[data-chrome="borderless"\]/;

describe("corners", () => {
  it("declares the one corner size in rem", async () => {
    const globals = await readFile(path.join(STYLES, "globals.css"), "utf8");
    const declared = /^\s*--radius:\s*([^;]+);/m.exec(globals)?.[1] ?? "";
    expect(declared.trim()).toMatch(/^\d*\.?\d+rem$/);
  });

  // One setting: each step is a fixed share of `--radius`, never capped or
  // chosen by the size of the box it rounds.
  it("every step is a share of --radius and nothing else", () => {
    for (const step of STEPS) {
      expect(cssFor(`rounded-${step}`), step).toMatch(
        new RegExp(`border-radius:\\s*var\\(--radius-${step}\\);`),
      );
      const value = design.resolveThemeValue(`--radius-${step}`) ?? "";
      expect(value, step).toMatch(
        /^(var\(--radius\)|calc\(var\(--radius\) \* \d*\.?\d+\))$/,
      );
    }
  });

  // The positive control: the oracle fires on what it exists to refuse.
  it.each([
    ["rounded-full px-2 text-xs", /pill/],
    ["rounded-[9999px] px-2", /pill/],
    ["h-4 w-6 rounded-full", /pill/],
    ["h-9 rounded-full px-3", /pill/],
    // A size under a variant sizes something else, not this box.
    ["inline-flex h-5 rounded-full px-2 [&>svg]:size-3!", /pill/],
    ["rounded-[5px] border", /fixed/],
    ["rounded-[0.75rem]", /fixed/],
    ["rounded", /fixed/],
  ])("refuses %s", (classes, why) => {
    expect(judge(classes, "src/somewhere.tsx")).toMatch(why);
  });

  it.each([
    "size-2 rounded-full bg-primary",
    "size-(--touch-target) rounded-full",
    "aspect-square rounded-full",
    "h-4 min-w-4 rounded-full px-1",
    "h-5 w-5 rounded-full",
    "rounded-md px-2 py-0.5",
    "h-9 rounded-md px-3",
    "rounded-2xl p-6",
    "rounded-[inherit]",
  ])("allows %s", (classes) => {
    expect(judge(classes, "src/somewhere.tsx")).toBeNull();
  });

  // The list names a place, not a look: the same classes anywhere else fail.
  it("allows a shape round by nature only where the list names it", () => {
    const track =
      "peer group/switch relative inline-flex shrink-0 items-center rounded-full border-2";
    expect(judge(track, "src/components/ui/switch.tsx")).toBeNull();
    expect(judge(track, "src/components/ui/button.tsx")).toMatch(/pill/);
    expect(judge("rounded-full", "src/components/ui/input.tsx")).toBeNull();
    expect(
      judge("rounded-full h-9 px-3", "src/components/ui/input.tsx"),
    ).toMatch(/pill/);
  });

  // A shape round by nature stays round (DL-551 item 3): squaring a switch
  // takes its entry's classes away.
  it("every shape on the list is still drawn round", async () => {
    const missing: string[] = [];
    for (const a of ROUND_BY_NATURE) {
      expect(a.has, a.why).toContain("rounded-full");
      const src = await readFile(path.join(APP, a.file), "utf8");
      const found = classStringsIn(src).some((s) =>
        a.exact ? s.trim() === a.has : s.includes(a.has),
      );
      if (!found) missing.push(`${a.file}: ${a.has}`);
    }
    expect(missing).toEqual([]);
  });

  // One element's classes are often spread over several literals.
  it("joins the literals that land on one element", () => {
    const src = `const v = cva("inline-flex rounded-md", { variants: { size: { xs: "h-6 rounded-full px-2", icon: "size-6 rounded-full" } } });`;
    const judged = new Map(
      classStringsIn(src).map((s) => [s, judge(s, "src/somewhere.tsx")]),
    );
    expect(judged.get("inline-flex rounded-md h-6 rounded-full px-2")).toMatch(
      /pill/,
    );
    expect(judged.get("inline-flex rounded-md size-6 rounded-full")).toBeNull();
  });

  it("no class string in src/ draws a pill or a fixed corner", async () => {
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
        const why = judge(literal, rel);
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
