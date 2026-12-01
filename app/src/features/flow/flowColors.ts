/**
 * The colours the flow surface computes from the theme: the wait edge's, each
 * box tone's and the rings round the selected and the pinned box, each pushed
 * just enough to stand 3:1 from what it is drawn on (WCAG 1.4.11). Every other
 * colour is a theme variable used as it is, in flow.css. The values are
 * written as custom properties on the surface, so CSS reads them with a theme
 * variable behind each as its fallback. A colour this cannot read is drawn as
 * the theme wrote it, and said in the console.
 */
import { resolveCanvasBackground } from "@/modules/theme/canvasBackground";
import { NON_TEXT, nudged, parseRgb } from "@/modules/theme/readableAccent";

/** The tones a box's kind can take: the theme's terminal hues. */
export const FLOW_TONES = [
  "blue",
  "magenta",
  "yellow",
  "green",
  "cyan",
  "red",
] as const;
export type FlowTone = (typeof FLOW_TONES)[number];

/** The hue wait edges take. */
const WAIT_HUE: FlowTone = "yellow";

type ColorMode = "light" | "dark";
/** Reads one custom property; empty when the theme does not set it. */
type ReadVar = (name: string) => string;
/** Turns any CSS colour into 0-255 channels; null when it cannot. */
type ResolveColor = (css: string) => readonly [number, number, number] | null;

/**
 * Every theme variable the surface's colours come from: the computed ones,
 * and the ones the canvas reads as they are.
 */
const SOURCE_VARS: readonly string[] = [
  "--background",
  "--card",
  "--foreground",
  "--muted-foreground",
  "--primary",
  ...FLOW_TONES.flatMap((h) => [
    `--terminal-ansi-${h}`,
    `--terminal-ansi-bright-${h}`,
  ]),
];

/** The bright hue on a dark canvas and the plain one on a light canvas, else the other. */
function hueCss(read: ReadVar, mode: ColorMode, hue: FlowTone): string {
  const bright = read(`--terminal-ansi-bright-${hue}`);
  const plain = read(`--terminal-ansi-${hue}`);
  return mode === "dark" ? bright || plain : plain || bright;
}

const fromRgb = (css: string) => parseRgb(css);

/**
 * fill, nudged toward black or white just enough to stand 3:1 from against;
 * as written when either cannot be read, which is said.
 */
function readable(
  fill: string,
  against: string,
  resolve: ResolveColor,
  what: string,
): string {
  const f = resolve(fill) ?? fromRgb(fill);
  const a = resolve(against) ?? fromRgb(against);
  if (f === null || a === null) {
    console.warn(
      `flow: ${what} draws the theme's hue unadjusted, since its contrast cannot be measured: ${fill} on ${against}`,
    );
    return fill;
  }
  return nudged(f, a, NON_TEXT);
}

/**
 * The custom properties the surface sets: --flow-wait against the canvas,
 * --flow-tone-<hue> against a box's card, and against the canvas the rings:
 * --flow-ring in the text colour, round the selected box and inside the
 * pinned box's outer ring, and --flow-pin in the primary colour, that outer
 * ring. A colour the theme leaves empty is left out, so the stylesheet's
 * fallback draws it.
 */
export function flowThemeVars(
  read: ReadVar,
  mode: ColorMode,
  resolve: ResolveColor = fromRgb,
): Record<string, string> {
  const out: Record<string, string> = {};
  const canvas = read("--background");
  const card = read("--card") || canvas;
  const wait = hueCss(read, mode, WAIT_HUE);
  if (wait !== "") {
    out["--flow-wait"] = readable(wait, canvas, resolve, "a wait edge");
  }
  const ring = read("--foreground");
  if (ring !== "") {
    out["--flow-ring"] = readable(ring, canvas, resolve, "the selected ring");
  }
  const pin = read("--primary");
  if (pin !== "") {
    out["--flow-pin"] = readable(pin, canvas, resolve, "the pinned ring");
  }
  for (const hue of FLOW_TONES) {
    const css = hueCss(read, mode, hue);
    if (css !== "") {
      out[`--flow-tone-${hue}`] = readable(
        css,
        card,
        resolve,
        `the ${hue} box tone`,
      );
    }
  }
  return out;
}

/**
 * Everything the surface's colours and the canvas's sizes come from, as one
 * string: the raw theme values, the mode and the root's font size (one rem).
 */
export function flowThemeSignature(
  read: ReadVar,
  mode: ColorMode,
  rootFontSize = "",
): string {
  return [mode, rootFontSize, ...SOURCE_VARS.map(read)].join("\n");
}

/**
 * The mode the theme set on the root: its color-scheme style, then its
 * light or dark class, then the system setting.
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
 * A resolver through the browser's own colour parser, so every spelling a
 * theme may use reads, oklch among them; a value the browser does not take
 * as a colour resolves to null. Null where the document gives no 2D context.
 */
export function canvasResolver(): ResolveColor | null {
  if (resolveCanvasBackground("black") === null) return null;
  return (css) => {
    const value = css.trim();
    if (value === "" || !CSS.supports("color", value)) return null;
    const rgba = resolveCanvasBackground(value);
    return rgba === null ? null : [rgba[0] * 255, rgba[1] * 255, rgba[2] * 255];
  };
}
