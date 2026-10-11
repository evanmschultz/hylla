/**
 * Fills drawn from the theme's accent, each darkened or lightened just enough
 * for what it must clear, and the accent exactly where it already does:
 *
 * - a count bubble's fill, under its number: the accent's own label on it
 *   clears WCAG AA, 4.5:1 (DL-604 item 2). Still drawn by the bell's count
 *   and the counts on the phone's terminal rows.
 * - the phone bar's new dot: 3:1 against the bar (WCAG 1.4.11, DL-612).
 *
 * Mixed toward black or white in sRGB, so the hue stays the accent's and the
 * least change wins.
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

/** WCAG 2.2 SC 1.4.11: a graphic that carries meaning, against its surround. */
export const NON_TEXT = 3;

/**
 * `fill` exactly where it already stands `ratio` from `against`; else `fill`
 * mixed toward black or white, whichever end `against` stands further from,
 * by the least amount that reaches `ratio`.
 */
function nudged(fill: Rgb, against: Rgb, ratio: number): string {
  if (contrastOf(against, fill) >= ratio) return hex(fill);
  const toward =
    contrastOf(against, BLACK) >= contrastOf(against, WHITE) ? BLACK : WHITE;
  // Contrast only grows as the fill moves toward that end.
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (contrastOf(against, mix(fill, toward, mid)) >= ratio) hi = mid;
    else lo = mid;
  }
  // Rounding to whole channels can land a hair short; one more step clears.
  let t = hi;
  let out = mix(fill, toward, t);
  while (contrastOf(against, out) < ratio && t < 1) {
    t = Math.min(1, t + 1 / 255);
    out = mix(fill, toward, t);
  }
  return hex(out);
}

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
  return nudged(bg, fg, AA_BODY);
}

/**
 * The phone bar's new dot (DL-612): the theme's accent, nudged just enough to
 * stand out from the bar at 3:1 where it does not already. It carries no
 * text, so the label's 4.5:1 does not apply to it.
 *
 * @param accent the theme's accent (`primary`)
 * @param bar the bar the dot sits on (`card`)
 * @returns `#rrggbb`, or `null` when either colour cannot be read
 */
export function newDotFill(accent: string, bar: string): string | null {
  const fill = parseRgb(accent);
  const under = parseRgb(bar);
  if (fill === null || under === null) return null;
  return nudged(fill, under, NON_TEXT);
}
