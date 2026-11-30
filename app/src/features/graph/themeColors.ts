/**
 * The colours the graph pane draws with, read from the theme in use.
 *
 * Kinds take the theme's own terminal palette, so the graph looks like the rest
 * of the window in every theme. Selection takes the theme's accent and links
 * its muted text colour. A theme that leaves a variable empty falls back to the
 * colour-blind-safe Tol palette, named below as the fallback.
 */

import { newDotFill, parseRgb } from "@/modules/theme/readableAccent";

/** Renderer channels, each 0–1. */
export type Rgba = [number, number, number, number];

export type ColorMode = "light" | "dark";

/** The palette slots a kind can take, in the order ranked kinds are given them. */
export const HUES = [
  "blue",
  "magenta",
  "yellow",
  "green",
  "cyan",
  "red",
] as const;
export type Hue = (typeof HUES)[number];

/**
 * Fallback only, for a theme with no terminal palette: Paul Tol's `bright`
 * scheme minus its grey (https://sronpersonalpages.nl/~pault/), in its own
 * separability order. Slot `i` of {@link HUES} falls back to entry `i`.
 */
export const KIND_COLORS: readonly string[] = [
  "#4477AA",
  "#EE6677",
  "#228833",
  "#CCBB44",
  "#66CCEE",
  "#AA3377",
];
/** Fallback only: Tol's grey, for "not one of the named kinds" when the theme
 * has no muted text colour. */
export const OTHER_KIND_COLOR = "#BBBBBB";
/** Fallback only: the selection accent when the theme has no `--primary`. */
const FALLBACK_PRIMARY = "#59B8FF";
/** Fallback only: the link colour when the theme has no `--muted-foreground`. */
const FALLBACK_MUTED = "#7A808F";

export interface GraphColors {
  readonly mode: ColorMode;
  /** The canvas colour the hues were checked against; null when unread. */
  readonly background: Rgba | null;
  /** Selection: the selected point, its links and its focus ring. */
  readonly primary: Rgba;
  /** Links at rest. */
  readonly muted: Rgba;
  /** CSS colour per hue, for the legend swatches. */
  readonly hue: Readonly<Record<Hue, string>>;
  /** The same colours as renderer channels, for the points. */
  readonly hueRgba: Readonly<Record<Hue, Rgba>>;
  /** Every kind past the named ones, as CSS and as channels. */
  readonly other: string;
  readonly otherRgba: Rgba;
}

/** Reads one custom property; empty when the theme does not set it. */
export type ReadVar = (name: string) => string;
/** Turns any CSS colour into channels; null when it cannot. */
export type ResolveColor = (css: string) => Rgba | null;

/**
 * The CSS colour each hue takes: the bright terminal variant on a dark canvas
 * and the plain one on a light canvas, the other variant when that one is
 * empty, and the Tol fallback when both are.
 */
export function pickHueCss(
  read: ReadVar,
  mode: ColorMode,
): Record<Hue, string> {
  const out = {} as Record<Hue, string>;
  HUES.forEach((h, i) => {
    const bright = read(`--terminal-ansi-bright-${h}`);
    const plain = read(`--terminal-ansi-${h}`);
    const own = mode === "dark" ? bright || plain : plain || bright;
    out[h] = own || KIND_COLORS[i];
  });
  return out;
}

function fromParsed(css: string): Rgba | null {
  const rgb = parseRgb(css);
  return rgb === null ? null : [rgb[0] / 255, rgb[1] / 255, rgb[2] / 255, 1];
}

function toHex(c: Rgba): string {
  return `#${[c[0], c[1], c[2]]
    .map((v) =>
      Math.round(v * 255)
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
}

function opaque(c: Rgba): Rgba {
  return [c[0], c[1], c[2], 1];
}

/**
 * One drawn colour: `css` as channels, moved toward black or white just
 * enough to stand 3:1 from the canvas (WCAG 1.4.11), and as written where it
 * already does or where the canvas is unread.
 */
function readable(
  css: string,
  fallback: string,
  background: Rgba | null,
  resolve: ResolveColor,
): { css: string; rgba: Rgba } {
  const own = css === "" ? null : (resolve(css) ?? fromParsed(css));
  const base = own === null ? fallback : css;
  const rgba = opaque(
    own ?? resolve(fallback) ?? fromParsed(fallback) ?? [0.5, 0.5, 0.5, 1],
  );
  if (background === null) return { css: base, rgba };
  const fill = newDotFill(toHex(rgba), toHex(background));
  if (fill === null) return { css: base, rgba };
  return { css: fill, rgba: fromParsed(fill) ?? rgba };
}

/**
 * Every graph colour from the theme's variables, read by `read`, for `mode`.
 * `resolve` parses the colour spellings a theme may use (oklch among them);
 * without it only hex and rgb() are read.
 */
export function graphColors({
  read,
  mode,
  resolve = fromParsed,
}: {
  read: ReadVar;
  mode: ColorMode;
  resolve?: ResolveColor;
}): GraphColors {
  const bgCss = read("--background");
  const background =
    bgCss === "" ? null : (resolve(bgCss) ?? fromParsed(bgCss));
  const canvas = background === null ? null : opaque(background);
  const picked = pickHueCss(read, mode);
  const hue = {} as Record<Hue, string>;
  const hueRgba = {} as Record<Hue, Rgba>;
  HUES.forEach((h, i) => {
    const drawn = readable(picked[h], KIND_COLORS[i], canvas, resolve);
    hue[h] = drawn.css;
    hueRgba[h] = drawn.rgba;
  });
  const mutedCss = read("--muted-foreground");
  const other = readable(mutedCss, OTHER_KIND_COLOR, canvas, resolve);
  const plain = (css: string, fallback: string): Rgba =>
    opaque(
      (css === "" ? null : (resolve(css) ?? fromParsed(css))) ??
        fromParsed(fallback) ?? [0.5, 0.5, 0.5, 1],
    );
  return {
    mode,
    background: canvas,
    primary: plain(read("--primary"), FALLBACK_PRIMARY),
    muted: plain(mutedCss, FALLBACK_MUTED),
    hue,
    hueRgba,
    other: other.css,
    otherRgba: other.rgba,
  };
}

/** Fallback only: what the graph draws with when no theme variable is set. */
export const FALLBACK_GRAPH_COLORS: GraphColors = graphColors({
  read: () => "",
  mode: "dark",
});

/**
 * The mode the theme set on the root: its `color-scheme` style, which every
 * theme switch writes, then its light/dark class, then the system setting.
 */
export function rootColorMode(root: HTMLElement): ColorMode {
  const scheme = root.style.colorScheme;
  if (scheme === "light" || scheme === "dark") return scheme;
  if (root.classList.contains("dark")) return "dark";
  if (root.classList.contains("light")) return "light";
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

/** The graph colours of the theme on the document root right now. */
export function readRootGraphColors(resolve?: ResolveColor): GraphColors {
  const root = document.documentElement;
  const style = window.getComputedStyle(root);
  return graphColors({
    read: (name) => style.getPropertyValue(name).trim(),
    mode: rootColorMode(root),
    resolve,
  });
}

/** True when two reads would draw the same picture. */
export function sameGraphColors(a: GraphColors, b: GraphColors): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}
