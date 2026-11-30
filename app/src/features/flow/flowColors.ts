/**
 * The colours the flow surface computes from the theme: the wait edge's and
 * each box tone's, each the theme's terminal hue pushed just enough to stand
 * 3:1 from what it is drawn on (WCAG 1.4.11). Every other colour is a theme
 * variable used as it is, in flow.css. The values are written as custom
 * properties on the surface, so CSS reads them with a theme variable behind
 * each as its fallback.
 */
import { newDotFill, parseRgb } from "@/modules/theme/readableAccent";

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

/** Every theme variable the computed colours come from. */
const SOURCE_VARS: readonly string[] = [
  "--background",
  "--card",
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

function hex(rgb: readonly [number, number, number]): string {
  return `#${rgb.map((c) => Math.round(c).toString(16).padStart(2, "0")).join("")}`;
}

/**
 * fill, nudged toward black or white just enough to stand 3:1 from against;
 * as written when either cannot be read.
 */
function readable(
  fill: string,
  against: string,
  resolve: ResolveColor,
): string {
  const f = resolve(fill) ?? fromRgb(fill);
  const a = resolve(against) ?? fromRgb(against);
  if (f === null || a === null) return fill;
  return newDotFill(hex(f), hex(a)) ?? fill;
}

/**
 * The custom properties the surface sets: --flow-wait against the canvas,
 * --flow-tone-<hue> against a box's card. A hue the theme leaves empty is
 * left out, so the stylesheet's fallback draws it.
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
  if (wait !== "") out["--flow-wait"] = readable(wait, canvas, resolve);
  for (const hue of FLOW_TONES) {
    const css = hueCss(read, mode, hue);
    if (css !== "") out[`--flow-tone-${hue}`] = readable(css, card, resolve);
  }
  return out;
}

/** The raw theme values the computed colours come from, as one string. */
export function flowThemeSignature(read: ReadVar, mode: ColorMode): string {
  return [mode, ...SOURCE_VARS.map(read)].join("\n");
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

let sharedResolver: ResolveColor | null | undefined;

/**
 * A resolver over one 2D canvas context, made on first use: the browser's own
 * parser reads every spelling a theme may use, oklch among them. A value the
 * context cannot read leaves its colour unchanged, so each value is set over
 * two colours; one that leaves them apart resolves to null. Null where the
 * document gives no 2D context.
 */
export function canvasResolver(): ResolveColor | null {
  if (sharedResolver !== undefined) return sharedResolver;
  const context = document
    .createElement("canvas")
    .getContext("2d", { willReadFrequently: true });
  if (!context) {
    sharedResolver = null;
    return null;
  }
  sharedResolver = (css) => {
    const value = css.trim();
    if (value === "") return null;
    context.fillStyle = "black";
    context.fillStyle = value;
    const overBlack = context.fillStyle;
    context.fillStyle = "white";
    context.fillStyle = value;
    if (context.fillStyle !== overBlack) return null;
    context.clearRect(0, 0, 1, 1);
    context.fillRect(0, 0, 1, 1);
    const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
    return [r, g, b];
  };
  return sharedResolver;
}
