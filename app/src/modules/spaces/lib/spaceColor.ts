import type { SpaceMeta } from "./store";

// Decorative per-space accent hues, distinct from the theme primary. Tuned to
// read on both light and dark surfaces. Indexed by SpaceMeta.color (opt-in).
export const SPACE_COLORS = [
  "oklch(0.62 0.17 254)", // blue
  "oklch(0.60 0.18 296)", // violet
  "oklch(0.65 0.16 162)", // emerald
  "oklch(0.74 0.16 78)", // amber
  "oklch(0.64 0.20 18)", // rose
  "oklch(0.68 0.13 212)", // cyan
  "oklch(0.68 0.18 44)", // orange
  "oklch(0.66 0.19 350)", // pink
] as const;

export function accentFor(space: Pick<SpaceMeta, "color">): string {
  const c = space.color;
  if (c != null && c >= 0 && c < SPACE_COLORS.length) return SPACE_COLORS[c];
  return "var(--primary)";
}

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

// Letters, digits and emoji have a glyph in the system fonts. Punctuation,
// symbols, private-use and unassigned code points may not, and a missing
// glyph draws as an empty box.
const DRAWABLE =
  /^[\p{L}\p{N}\p{Extended_Pictographic}\p{Regional_Indicator}]/u;
const NO_GLYPH = /[\p{Cn}\p{Co}\p{Cs}]/u;

/**
 * The first whole character a person sees in the name (an emoji, a flag, a
 * CJK ideograph), or null when it may have no glyph and an icon must stand in.
 */
export function spaceInitial(name: string): string | null {
  const first = graphemes.segment(name.trim())[Symbol.iterator]().next()
    .value?.segment;
  if (!first || !DRAWABLE.test(first) || NO_GLYPH.test(first)) return null;
  const upper = first.toLocaleUpperCase();
  // "ß" upper-cases to "SS": two letters where the name has one.
  return Array.from(graphemes.segment(upper)).length === 1 ? upper : first;
}
