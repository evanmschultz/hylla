import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * Sizes are relative so they follow the reader's text size and zoom (DL-550).
 * A hard pixel is one surface that stays put while the rest grows, so each
 * kind is counted and the count may only fall: `HARD_PX` holds today's
 * numbers, a new one fails here, and removing one fails until the number is
 * lowered to match, so the gain is kept.
 *
 * `HYLLA_PX_INVENTORY=1` prints every hit; `HYLLA_PX_REF=<rev>` counts that
 * git revision instead, for a before-and-after.
 */

type Kind = "font-size" | "spacing" | "size" | "radius" | "border" | "other";

/** The ceiling per kind. Lower a number when a change removes hard pixels. */
const HARD_PX: Record<Kind, number> = {
  "font-size": 0,
  spacing: 36,
  size: 32,
  radius: 0,
  border: 7,
  other: 12,
};

/**
 * Pixels that are the point, each with its reason. A hit is allowed when its
 * text in that file matches, so a second px size there still counts.
 */
const ALLOWED: ReadonlyArray<
  readonly [file: string, text: RegExp, why: string]
> = [
  [
    "mobile/phoneInputs.css",
    /font-size: max\(16px, /,
    "iOS zooms the page on a field under 16 computed px",
  ],
  [
    "styles/globals.css",
    /border-radius: 12px/,
    "the frame Hylla draws for its window matches the OS window corner",
  ],
  [
    "modules/git-history/GraphRail.tsx",
    /fontSize: 8/,
    "a mark placed inside the rail's px-drawn lanes",
  ],
  [
    "modules/terminal/lib/rendererPool.ts",
    /-99999px|1024px|768px/,
    "an offscreen host for the renderer's canvas, never seen",
  ],
  [
    "modules/terminal/lib/charMeasure.ts",
    /-99999px/,
    "an offscreen probe that measures one character, never seen",
  ],
];

/** A value is a physical pixel by design when it is divided by the zoom. */
const PHYSICAL = /px\s*\/\s*var\(--app-zoom\)/;

/** One device pixel or less: a hairline, its offset, a visually hidden box. */
const HAIRLINE = /^-?(?:0?\.5|1)px$/;

/** A px number that is not zero. */
const PX = /(?<![\w.])(?!0+(?:\.0+)?px)\d*\.?\d+px\b/;
const PX_ALL = new RegExp(PX.source, "g");

type Hit = { file: string; kind: Kind; text: string };

/** Which kind a CSS property (kebab or camel case, or custom) sizes. */
function kindOfProperty(property: string): Kind {
  if (property.startsWith("--")) {
    if (/font-size|text|leading/.test(property)) return "font-size";
    if (/radius/.test(property)) return "radius";
    if (/spacing|gap|pad|margin|inset|safe/.test(property)) return "spacing";
    if (/container|width|height|size|target|room/.test(property)) return "size";
    return "other";
  }
  const p = property
    .replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)
    .replace(/^-+webkit-/, "");
  if (/^(font-size|font|line-height|letter-spacing)$/.test(p))
    return "font-size";
  if (/radius/.test(p)) return "radius";
  if (/^(border|outline|column-rule)(-|$)|stroke-width/.test(p))
    return "border";
  if (
    /^(margin|padding|gap|row-gap|column-gap|inset|top|right|bottom|left|scroll-margin|scroll-padding|text-indent|translate)(-|$)/.test(
      p,
    )
  )
    return "spacing";
  if (/^(width|height|min-|max-|flex-basis|block-size|inline-size)/.test(p))
    return "size";
  return "other";
}

/** Which kind a Tailwind utility (variants already removed) sizes. */
function kindOfUtility(utility: string): Kind {
  const u = utility.replace(/^[!-]+/, "");
  if (u.startsWith("["))
    return kindOfProperty(/^\[([a-z-]+):/.exec(u)?.[1] ?? "");
  if (/^(text|leading|tracking)-/.test(u)) return "font-size";
  if (/^rounded/.test(u)) return "radius";
  if (/^(border|outline|ring|divide|stroke)(-|$)/.test(u)) return "border";
  if (
    /^(p[xytrblse]?|m[xytrblse]?|gap(-[xy])?|space-[xy]|inset(-[xy])?|top|right|bottom|left|start|end|scroll-[mp][xytrblse]?|indent|translate(-[xy])?)-/.test(
      u,
    )
  )
    return "spacing";
  if (/^(w|h|size|min-w|min-h|max-w|max-h|basis)-/.test(u)) return "size";
  return "other";
}

/** A class token's own utility: the part after its last top-level variant. */
function utilityOf(token: string): string {
  let depth = 0;
  let cut = 0;
  for (let i = 0; i < token.length; i++) {
    const c = token[i];
    if (c === "[" || c === "(") depth++;
    else if (c === "]" || c === ")") depth--;
    else if (c === ":" && depth === 0) cut = i + 1;
  }
  return token.slice(cut).replace(/!$/, "");
}

/** Every hard pixel one source file holds. */
function hardPxIn(file: string, text: string): Hit[] {
  const hits: Hit[] = [];
  const add = (kind: Kind, value: string, whole: string) => {
    if (PHYSICAL.test(value)) return;
    const pxs = value.match(PX_ALL) ?? [];
    const hairline = pxs.every((v) => HAIRLINE.test(v));
    if (hairline && kind !== "font-size" && kind !== "radius") return;
    if (ALLOWED.some(([f, re]) => f === file && re.test(whole))) return;
    hits.push({ file, kind, text: whole.trim() });
  };

  let rest = text.replace(/\/\*[\s\S]*?\*\//g, " ");
  if (file.endsWith(".css")) {
    // A query's conditions first, then blanked: `(max-height: 500px)`.
    rest = rest.replace(/@(?:media|container)[^{]*/g, (prelude) => {
      for (const m of prelude.matchAll(/\(([-a-z]+)\s*:\s*([^)]+)\)/g))
        if (PX.test(m[2])) add(kindOfProperty(m[1]), m[2], m[0]);
      return " ";
    });
    for (const m of rest.matchAll(/(--[\w-]+|[-a-zA-Z]+)\s*:\s*([^;{}]+)/g)) {
      if (PX.test(m[2])) add(kindOfProperty(m[1]), m[2], m[0]);
    }
    return hits;
  }

  rest = rest.replace(/(^|[\s;{}()])\/\/.*$/gm, "$1");
  // Tailwind classes first, blanked out so the declaration pass below does
  // not count the same pixel twice.
  rest = rest.replace(/[^\s"'`{}]+/g, (token) => {
    const utility = utilityOf(token);
    const arbitrary = /-\[([^\]]*)\]$|^\[([^\]]*)\]$/.exec(utility);
    const value = arbitrary?.[1] ?? arbitrary?.[2];
    if (!value || !PX.test(value)) return token;
    add(kindOfUtility(utility), value, token);
    return " ".repeat(token.length);
  });
  // Style objects and CSS written inside strings: `key: "4px"`, `key: 4px;`.
  for (const m of rest.matchAll(
    /["']?([-a-zA-Z]+)["']?\s*:\s*["'`]?([^"'`;\n{}]*)/g,
  )) {
    if (PX.test(m[2])) add(kindOfProperty(m[1]), m[2], m[0]);
  }
  // React writes a bare number on a length property as pixels.
  for (const block of rest.matchAll(/style=\{\{([^{}]*)\}\}/g)) {
    for (const m of block[1].matchAll(
      /\b(width|height|minWidth|maxWidth|minHeight|maxHeight|top|left|right|bottom|inset|margin\w*|padding\w*|gap|fontSize|lineHeight|letterSpacing|borderRadius|borderWidth)\s*:\s*(-?\d*\.?\d+)\s*[,}]?/g,
    )) {
      if (Number(m[2]) !== 0) add(kindOfProperty(m[1]), `${m[2]}px`, m[0]);
    }
  }
  return hits;
}

const SRC = fileURLToPath(new URL("../", import.meta.url));
const SOURCE = /\.(tsx?|css)$/;
const TEST = /\.test\./;

/** Every hard pixel in `src/`, on disk or at a git revision. */
function scan(ref?: string): Hit[] {
  const hits: Hit[] = [];
  if (ref) {
    const git = (...args: string[]) =>
      execFileSync("git", args, {
        cwd: SRC,
        encoding: "utf8",
        maxBuffer: 1 << 28,
      });
    const files = git("ls-tree", "-r", "--name-only", ref, ".").split("\n");
    for (const rel of files) {
      if (!SOURCE.test(rel) || TEST.test(rel)) continue;
      hits.push(...hardPxIn(rel, git("show", `${ref}:./${rel}`)));
    }
    return hits;
  }
  const walk = (dir: string): void => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const at = `${dir}${e.name}`;
      if (e.isDirectory()) walk(`${at}/`);
      else if (SOURCE.test(e.name) && !TEST.test(e.name))
        hits.push(...hardPxIn(at.slice(SRC.length), readFileSync(at, "utf8")));
    }
  };
  walk(SRC);
  return hits;
}

function countByKind(hits: Hit[]): Record<Kind, number> {
  const out = { ...HARD_PX };
  for (const k of Object.keys(out) as Kind[]) out[k] = 0;
  for (const h of hits) out[h.kind] += 1;
  return out;
}

describe("hard pixels only go down (DL-550)", () => {
  it("each kind holds exactly its ceiling of hard pixels", () => {
    const hits = scan(process.env.HYLLA_PX_REF);
    if (process.env.HYLLA_PX_INVENTORY || process.env.HYLLA_PX_REF) {
      console.log(JSON.stringify(countByKind(hits)));
      for (const h of hits) console.log(`${h.kind}\t${h.file}\t${h.text}`);
    }
    expect(countByKind(hits)).toEqual(HARD_PX);
  });

  it("each allowed pixel is still there, so the list cannot rot", () => {
    for (const [file, re] of ALLOWED) {
      expect(readFileSync(`${SRC}${file}`, "utf8"), file).toMatch(re);
    }
  });

  // The positive control: each form a hard pixel takes is seen, by kind.
  it.each([
    ["a.tsx", 'className="h-[18px] rounded-md"', "size"],
    ["a.tsx", 'className="hover:text-[11px]"', "font-size"],
    ["a.tsx", 'className="translate-x-[calc(100%-8px)]"', "spacing"],
    ["a.tsx", 'className="rounded-[5px]"', "radius"],
    ["a.tsx", 'className="ring-[3px]"', "border"],
    ["a.tsx", '  padding: "6px 8px",', "spacing"],
    ["a.tsx", '  borderTopRightRadius: "5px",', "radius"],
    ["a.tsx", "<div style={{ width: 12 }} />", "size"],
    ["a.css", ".x { gap: 7px; }", "spacing"],
    ["a.css", ":root { --spacing: 4px; }", "spacing"],
    ["a.css", ":root { --container-xs: 320px; }", "size"],
    ["a.css", "@media (max-height: 500px) { .x { color: red } }", "size"],
  ] as const)("in %s, sees %s as %s", (file, text, kind) => {
    expect(hardPxIn(file, text).map((h) => h.kind)).toEqual([kind]);
  });

  it.each([
    ["a.css", ".x { border: 1px solid red; height: 1px; margin: -1px; }"],
    ["a.css", ".x { padding-left: calc(80px / var(--app-zoom)); }"],
    ["a.tsx", 'className="h-[calc(100%-1px)] top-[var(--vv-top,0px)]"'],
    ["a.tsx", "el.style.width = measured + 'px';"],
    ["a.tsx", "// the 44px target"],
  ] as const)("in %s, counts nothing in %s", (file, text) => {
    expect(hardPxIn(file, text)).toEqual([]);
  });
});
