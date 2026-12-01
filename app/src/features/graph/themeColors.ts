/**
 * The colours the graph pane draws with, read from the theme in use.
 *
 * Kinds take the theme's own terminal palette, so the graph looks like the rest
 * of the window in every theme. Selection takes the theme's accent, links its
 * muted text colour and the focus ring its foreground, each pushed to stand
 * 3:1 from the canvas. A theme that leaves a variable empty falls back to the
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
 * scheme minus its grey (https://sronpersonalpages.nl/~pault/), each hue by
 * its own name; Tol's purple stands for magenta.
 */
export const HUE_FALLBACK: Readonly<Record<Hue, string>> = {
  blue: "#4477AA",
  magenta: "#AA3377",
  yellow: "#CCBB44",
  green: "#228833",
  cyan: "#66CCEE",
  red: "#EE6677",
};
/** Fallback only: Tol's grey, for "not one of the named kinds" when the theme
 * has no muted text colour. */
export const OTHER_KIND_COLOR = "#BBBBBB";
/** Fallback only: the selection accent when the theme has no `--primary`. */
const FALLBACK_PRIMARY = "#59B8FF";
/** Fallback only: the link colour when the theme has no `--muted-foreground`. */
const FALLBACK_MUTED = "#7A808F";
/** Fallback only: the focus ring when the theme has no `--foreground`. */
const FALLBACK_FOREGROUND: Readonly<Record<ColorMode, string>> = {
  dark: "#E6E6E6",
  light: "#1A1A1A",
};

/** Every theme variable the graph colours are read from. */
export const GRAPH_COLOR_VARS: readonly string[] = [
  "--background",
  "--foreground",
  "--primary",
  "--muted-foreground",
  ...HUES.flatMap((h) => [
    `--terminal-ansi-${h}`,
    `--terminal-ansi-bright-${h}`,
  ]),
];

export interface GraphColors {
  readonly mode: ColorMode;
  /** The canvas colour the hues were checked against; null when unread. */
  readonly background: Rgba | null;
  /** Selection: the selected point and its lit links. */
  readonly primary: Rgba;
  /**
   * The focus ring round the selected point: the theme's foreground, never
   * the selection colour, since the selected dot is drawn in primary and a
   * ring of the same colour would vanish on it.
   */
  readonly ring: Rgba;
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
  for (const h of HUES) {
    const bright = read(`--terminal-ansi-bright-${h}`);
    const plain = read(`--terminal-ansi-${h}`);
    const own = mode === "dark" ? bright || plain : plain || bright;
    out[h] = own || HUE_FALLBACK[h];
  }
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
  for (const h of HUES) {
    const drawn = readable(picked[h], HUE_FALLBACK[h], canvas, resolve);
    hue[h] = drawn.css;
    hueRgba[h] = drawn.rgba;
  }
  const mutedCss = read("--muted-foreground");
  const other = readable(mutedCss, OTHER_KIND_COLOR, canvas, resolve);
  const drawn = (css: string, fallback: string): Rgba =>
    readable(css, fallback, canvas, resolve).rgba;
  return {
    mode,
    background: canvas,
    primary: drawn(read("--primary"), FALLBACK_PRIMARY),
    ring: drawn(read("--foreground"), FALLBACK_FOREGROUND[mode]),
    muted: drawn(mutedCss, FALLBACK_MUTED),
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

/**
 * The raw theme values the graph colours come from, as one string: two reads
 * with the same signature draw the same colours, so a style write on the root
 * that changes none of them (the app zoom, the phone's viewport sizes) needs
 * no colour resolved again.
 */
export function themeSignature(read: ReadVar, mode: ColorMode): string {
  return [mode, ...GRAPH_COLOR_VARS.map(read)].join("\n");
}

/** Reads the custom properties of the document root as they stand now. */
function rootReader(): ReadVar {
  const style = window.getComputedStyle(document.documentElement);
  return (name) => style.getPropertyValue(name).trim();
}

/** The {@link themeSignature} of the theme on the document root right now. */
export function rootThemeSignature(): string {
  return themeSignature(rootReader(), rootColorMode(document.documentElement));
}

/** The graph colours of the theme on the document root right now. */
export function readRootGraphColors(resolve?: ResolveColor): GraphColors {
  return graphColors({
    read: rootReader(),
    mode: rootColorMode(document.documentElement),
    resolve,
  });
}

/** The parts of a 2D canvas context the resolver uses. */
export type ColorContext = Pick<
  CanvasRenderingContext2D,
  "fillStyle" | "clearRect" | "fillRect" | "getImageData"
>;

/**
 * Turns any CSS colour into channels through a 2D canvas context: the
 * browser's own colour parser is the one thing guaranteed to agree with what
 * the rest of the window paints, oklch included.
 *
 * A context ignores a value it cannot read and keeps the colour it had, so
 * each value is set over two different colours: a value that leaves the two
 * apart was not read, and resolves to null so the named fallback is drawn.
 */
export function contextResolver(context: ColorContext): ResolveColor {
  return (css) => {
    const value = css.trim();
    if (value === "") return null;
    context.fillStyle = "#000000";
    context.fillStyle = value;
    const overBlack = context.fillStyle;
    context.fillStyle = "#ffffff";
    context.fillStyle = value;
    if (context.fillStyle !== overBlack) return null;
    context.clearRect(0, 0, 1, 1);
    context.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data;
    return [r / 255, g / 255, b / 255, a / 255];
  };
}

let sharedResolver: ResolveColor | null = null;

/**
 * The resolver over one 2D context, made on first use and kept: a theme read
 * resolves every graph colour, and a new canvas per colour is waste. Null
 * where the document gives no 2D context.
 */
export function canvasResolver(): ResolveColor | null {
  if (sharedResolver !== null) return sharedResolver;
  const context = document
    .createElement("canvas")
    .getContext("2d", { willReadFrequently: true });
  if (context === null) return null;
  sharedResolver = contextResolver(context);
  return sharedResolver;
}

/** True when two reads would draw the same picture. */
export function sameGraphColors(a: GraphColors, b: GraphColors): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}
