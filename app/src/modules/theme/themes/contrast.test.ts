import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import type { ThemeColors } from "../types";
import { listBuiltinThemes } from "./index";

// WCAG 2.2 SC 1.4.3 AA for body-size text. Muted text carries hints, shortcuts
// and secondary labels, which are small, so the large-text 3:1 floor never applies.
const AA_BODY = 4.5;

// Every surface muted text is drawn on somewhere in the app: page, muted chips
// and Kbd, sidebars, hovered rows, cards and popovers (the command palette).
const SURFACES = [
  "background",
  "muted",
  "sidebar",
  "accent",
  "sidebarAccent",
  "card",
  "popover",
] as const satisfies readonly (keyof ThemeColors)[];

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const m = /^#([0-9a-f]{6})$/i.exec(hex);
  // A non-hex value would be skipped silently by any fallback, so refuse it.
  if (!m) throw new Error(`contrast check reads #rrggbb only, got ${hex}`);
  const n = Number.parseInt(m[1], 16);
  return (
    0.2126 * channel((n >> 16) & 0xff) +
    0.7152 * channel((n >> 8) & 0xff) +
    0.0722 * channel(n & 0xff)
  );
}

/** OKLCH to #rrggbb through OKLab, clipped to sRGB as a browser draws it. */
function oklchHex(css: string): string {
  const m = /^oklch\(([\d.]+) ([\d.]+) ([\d.]+)\)$/.exec(css.trim());
  if (!m) throw new Error(`contrast check reads oklch(L C H) only, got ${css}`);
  const [L, C, H] = m.slice(1).map(Number);
  const a = C * Math.cos((H * Math.PI) / 180);
  const b = C * Math.sin((H * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const mm = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const linear = [
    4.0767416621 * l - 3.3077115913 * mm + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * mm - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * mm + 1.707614701 * s,
  ];
  return `#${linear
    .map((x) => {
      const c = Math.min(1, Math.max(0, x));
      const e = c <= 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055;
      return Math.round(e * 255)
        .toString(16)
        .padStart(2, "0");
    })
    .join("")}`;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("shipped theme contrast", () => {
  it("measures a known pair", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
    // The stylesheet's own two reds, cross-checked by a separate conversion.
    expect(oklchHex("oklch(0.577 0.245 27.325)")).toBe("#e7000b");
    expect(oklchHex("oklch(0.704 0.191 22.216)")).toBe("#ff6467");
  });

  // A theme with no colours (Terax) draws the stylesheet defaults, which the
  // registry cases below never see.
  const GLOBALS = readFileSync(
    path.resolve(
      path.dirname(fileURLToPath(import.meta.url)),
      "../../../styles/globals.css",
    ),
    "utf8",
  );
  it.each([
    ":root",
    ".dark",
  ])("stylesheet default %s: destructive label clears AA on destructive", (selector) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const r = contrast(
      oklchHex(token("destructive-foreground")),
      oklchHex(token("destructive")),
    );
    expect(r >= AA_BODY, `${selector} ${r.toFixed(2)}:1`).toBe(true);
  });

  const cases = listBuiltinThemes().flatMap((theme) =>
    (["light", "dark"] as const).flatMap((mode) => {
      const colors = theme.variants[mode]?.colors;
      return colors ? [{ id: `${theme.id} ${mode}`, colors }] : [];
    }),
  );

  it("covers every shipped theme that declares colours", () => {
    expect(cases.length).toBeGreaterThanOrEqual(20);
  });

  // Body text and muted text are both drawn on every surface above; the
  // sidebar's own text only on the sidebar's surfaces.
  const PAIRS = [
    ["foreground", SURFACES],
    ["mutedForeground", SURFACES],
    ["sidebarForeground", ["sidebar", "sidebarAccent"]],
  ] as const satisfies readonly (readonly [
    keyof ThemeColors,
    readonly (keyof ThemeColors)[],
  ])[];

  it.each(cases)("$id: text clears AA on every surface", ({ colors }) => {
    const failures = PAIRS.flatMap(([key, surfaces]) => {
      const fg = colors[key];
      // Absent, the app default would be drawn on this theme's surfaces,
      // which nobody measured — so a theme with colours declares its own.
      if (!fg) return [`${key} not declared`];
      return surfaces.flatMap((s) => {
        const bg = colors[s];
        if (!bg) return [];
        const r = contrast(fg, bg);
        return r < AA_BODY
          ? [`${key} ${fg} on ${s} ${bg} ${r.toFixed(2)}:1`]
          : [];
      });
    });
    expect(failures).toEqual([]);
  });

  // The label on a destructive button. Undeclared, it falls through to
  // inherited text, which nobody measured against red.
  it.each(cases)("$id: destructive label clears AA on destructive", ({
    colors,
  }) => {
    const { destructive, destructiveForeground } = colors;
    expect([destructive, destructiveForeground]).not.toContain(undefined);
    const r = contrast(destructiveForeground ?? "", destructive ?? "");
    expect(
      r >= AA_BODY,
      `${destructiveForeground} on ${destructive} ${r.toFixed(2)}:1`,
    ).toBe(true);
  });
});
