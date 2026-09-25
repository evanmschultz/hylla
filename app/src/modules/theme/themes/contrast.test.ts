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

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("shipped theme contrast", () => {
  it("measures a known pair", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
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
        return r < AA_BODY ? [`${key} ${fg} on ${s} ${bg} ${r.toFixed(2)}:1`] : [];
      });
    });
    expect(failures).toEqual([]);
  });
});
