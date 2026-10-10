/**
 * The fill a count bubble draws: the theme's accent, darkened or lightened
 * just enough that the accent's own label colour on it clears WCAG AA
 * (4.5:1). A theme whose accent already clears it keeps its accent exactly
 * (DL-604 item 2: a count follows the theme's accent).
 *
 * Mixed toward black or white in sRGB, whichever end the label stands
 * further from, so the hue stays the accent's and the least change wins.
 */

/** WCAG 2.2 SC 1.4.3 AA for body-size text: the bubble's number is small. */
export const AA_BODY = 4.5;

type Rgb = readonly [number, number, number];

/** `#rgb`, `#rrggbb` or `rgb(r, g, b)`; `null` for any other spelling. */
export function parseRgb(css: string): Rgb | null {
  const s = css.trim().toLowerCase();
  const short = /^#([0-9a-f])([0-9a-f])([0-9a-f])$/.exec(s);
  if (short)
    return [
      Number.parseInt(short[1] + short[1], 16),
      Number.parseInt(short[2] + short[2], 16),
      Number.parseInt(short[3] + short[3], 16),
    ];
  const long = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/.exec(s);
  if (long)
    return [
      Number.parseInt(long[1], 16),
      Number.parseInt(long[2], 16),
      Number.parseInt(long[3], 16),
    ];
  const fn =
    /^rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)\s*(?:[,/]\s*1(?:\.0*)?\s*)?\)$/.exec(
      s,
    );
  if (fn) {
    const rgb = [Number(fn[1]), Number(fn[2]), Number(fn[3])] as const;
    return rgb.every((c) => c <= 255) ? rgb : null;
  }
  return null;
}

function hex(rgb: Rgb): string {
  return `#${rgb.map((c) => Math.round(c).toString(16).padStart(2, "0")).join("")}`;
}

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance([r, g, b]: Rgb): number {
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

/** The WCAG contrast ratio of two opaque colours. */
export function contrastOf(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

function mix(from: Rgb, to: Rgb, t: number): Rgb {
  return [
    Math.round(from[0] + (to[0] - from[0]) * t),
    Math.round(from[1] + (to[1] - from[1]) * t),
    Math.round(from[2] + (to[2] - from[2]) * t),
  ];
}

const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];

/**
 * The accent a count bubble draws under its number.
 *
 * @param accent the theme's accent fill (`primary`)
 * @param label the theme's label colour on it (`primaryForeground`)
 * @returns `#rrggbb`, or `null` when either colour is spelled in a way this
 *   cannot read, which the caller says out loud
 */
export function readableAccent(accent: string, label: string): string | null {
  const bg = parseRgb(accent);
  const fg = parseRgb(label);
  if (bg === null || fg === null) return null;
  if (contrastOf(fg, bg) >= AA_BODY) return hex(bg);
  const toward = contrastOf(fg, BLACK) >= contrastOf(fg, WHITE) ? BLACK : WHITE;
  // The least mix that clears AA: contrast only grows as the fill moves
  // toward the end the label stands furthest from.
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (contrastOf(fg, mix(bg, toward, mid)) >= AA_BODY) hi = mid;
    else lo = mid;
  }
  // Rounding to whole channels can land a hair short; one more step clears.
  let t = hi;
  let out = mix(bg, toward, t);
  while (contrastOf(fg, out) < AA_BODY && t < 1) {
    t = Math.min(1, t + 1 / 255);
    out = mix(bg, toward, t);
  }
  return hex(out);
}
