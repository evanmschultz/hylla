import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * The General font size is the root font size, so a text size follows it only
 * when written in rem. One px size is one surface that stays small while the
 * rest of the app grows. Ranging over the whole tree catches the next one.
 */

const SRC = fileURLToPath(new URL("../", import.meta.url));

/** A Tailwind class, or a literal px on a line that sets a font size. */
const PX_TEXT = /text-\[\d*\.?\d+px\]/;
const PX_FONT_SIZE = /(font-size|fontSize)\b[^\n]*?\b\d*\.?\d+px\b/;
const NUMERIC_FONT_SIZE = /fontSize:\s*\d/;

/**
 * Sizes that must not follow the setting, each with its reason at the site.
 * Matched per line, so a second px size in the same file still fails.
 */
const ALLOWED: ReadonlyArray<readonly [string, RegExp]> = [
  // iOS zooms on a field under 16 computed px; a rem floor would fall under it.
  ["mobile/phoneInputs.css", /font-size: max\(16px, /],
  // A mark placed inside the rail's px-drawn lanes.
  ["modules/git-history/GraphRail.tsx", /style=\{\{ fontSize: 8 \}\}/],
];

function offenders(): string[] {
  const found: string[] = [];
  const walk = (dir: string): void => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const at = `${dir}${e.name}`;
      if (e.isDirectory()) {
        walk(`${at}/`);
        continue;
      }
      if (!/\.(tsx?|css)$/.test(e.name) || /\.test\./.test(e.name)) continue;
      const rel = at.slice(SRC.length);
      readFileSync(at, "utf8")
        .split("\n")
        .forEach((line, i) => {
          const hit =
            PX_TEXT.test(line) ||
            PX_FONT_SIZE.test(line) ||
            NUMERIC_FONT_SIZE.test(line);
          if (!hit) return;
          if (ALLOWED.some(([f, re]) => f === rel && re.test(line))) return;
          found.push(`${rel}:${i + 1}: ${line.trim()}`);
        });
    }
  };
  walk(SRC);
  return found;
}

describe("every text size is rem, so the General font size reaches it", () => {
  it("no px font size remains outside the justified ones", () => {
    expect(offenders()).toEqual([]);
  });

  it("each justified px size is still there, so the list cannot rot", () => {
    for (const [file, re] of ALLOWED) {
      expect(readFileSync(`${SRC}${file}`, "utf8"), file).toMatch(re);
    }
  });

  // Positive control: the patterns see each form the tree used to hold.
  it.each([
    'className="text-[11px] text-muted-foreground"',
    "  font-size: 12px;",
    '    fontSize: "10.5px",',
    '      fontSize: "var(--editor-font-size, 13px)",',
    "style={{ fontSize: 9 }}",
  ])("would flag %s", (line) => {
    expect(
      PX_TEXT.test(line) ||
        PX_FONT_SIZE.test(line) ||
        NUMERIC_FONT_SIZE.test(line),
    ).toBe(true);
  });
});
