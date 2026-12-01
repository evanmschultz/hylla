/**
 * The colours the flow surface computes from the theme: the wait edge's, each
 * box tone's, the keys' ring and the marks of the selected and the pinned
 * box, each pushed just enough to stand 3:1 from everything it is drawn on
 * (WCAG 1.4.11): the canvas, a block's fill over it, and for a mark that
 * touches a box, the box's card. Every other colour is a theme variable used
 * as it is, in flow.css. The values are
 * written as custom properties on the surface, so CSS reads them with a theme
 * variable behind each as its fallback. A colour this cannot read is drawn as
 * the theme wrote it, and said in the console.
 */
import { resolveCanvasBackground } from "@/modules/theme/canvasBackground";
import {
  contrastOf,
  NON_TEXT,
  parseRgb,
  type Rgb,
} from "@/modules/theme/readableAccent";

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

/**
 * A block's fill: the theme's muted colour at this opacity over the canvas
 * (flow.css draws it so). Lines and rings inside a block are drawn on it.
 */
export const BLOCK_FILL_OPACITY = 0.35;

/** The plain edge's opacity over what it is drawn on (flow.css). */
export const LINE_OPACITY = 0.75;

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
  "--muted",
  "--muted-foreground",
  "--primary",
  "--ring",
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

/** fill at opacity alpha over under, as the browser blends it: in sRGB. */
export function over(fill: Rgb, under: Rgb, alpha: number): Rgb {
  return [
    fill[0] * alpha + under[0] * (1 - alpha),
    fill[1] * alpha + under[1] * (1 - alpha),
    fill[2] * alpha + under[2] * (1 - alpha),
  ];
}

const toHex = (c: Rgb) =>
  `#${c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;

/** c mixed toward end by t, in whole sRGB channels. */
const mixed = (c: Rgb, end: Rgb, t: number): Rgb => [
  Math.round(c[0] + (end[0] - c[0]) * t),
  Math.round(c[1] + (end[1] - c[1]) * t),
  Math.round(c[2] + (end[2] - c[2]) * t),
];

const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];

/** The steps a fill is mixed toward black or white in: one channel unit each. */
const MIX_STEPS = 255;

/**
 * fill, mixed toward black or white by the least amount that stands it 3:1
 * from every colour in against; as written when any cannot be read, which is
 * said. Colours on both sides of mid-tone can leave only a middle band, or
 * none: then the fill that stands furthest from the nearest of them is drawn,
 * and that is said too.
 */
function readable(
  fill: string,
  against: readonly (Rgb | null)[],
  resolve: ResolveColor,
  what: string,
): string {
  const f = resolve(fill) ?? fromRgb(fill);
  if (f === null || against.some((a) => a === null)) {
    console.warn(
      `flow: ${what} draws the theme's hue unadjusted, since its contrast cannot be measured: ${fill}`,
    );
    return fill;
  }
  const unders = against as Rgb[];
  const least = (c: Rgb) =>
    unders.reduce((m, a) => Math.min(m, contrastOf(c, a)), Infinity);
  // Contrast against one colour need not grow steadily along a mix when
  // others lie on its far side, so every step is tried, nearest first.
  let best = f;
  let bestLeast = least(f);
  if (bestLeast >= NON_TEXT) return toHex(f);
  for (let s = 1; s <= MIX_STEPS; s += 1) {
    for (const end of [BLACK, WHITE]) {
      const c = mixed(f, end, s / MIX_STEPS);
      const l = least(c);
      if (l >= NON_TEXT) return toHex(c);
      if (l > bestLeast) {
        best = c;
        bestLeast = l;
      }
    }
  }
  console.warn(
    `flow: ${what} stands only ${bestLeast.toFixed(2)}:1 from what it is drawn on; no colour stands 3:1 from all of it, so the one that stands furthest is drawn: ${toHex(best)}`,
  );
  return toHex(best);
}

/**
 * The custom properties the surface sets: --flow-wait against the canvas and
 * a block's fill; --flow-tone-<hue> against a box's card; and against the
 * canvas, a block's fill and a card, the box marks: --flow-focus in the
 * theme's focus-ring colour, the dashed ring of the box that has the keys;
 * --flow-ring in the text colour, round the selected and the pinned box;
 * and --flow-pin in the primary colour, the pin drawn in the pinned box's
 * corner and its ring on the canvas. A colour the theme leaves empty is left
 * out, so the stylesheet's fallback draws it.
 */
export function flowThemeVars(
  read: ReadVar,
  mode: ColorMode,
  resolve: ResolveColor = fromRgb,
): Record<string, string> {
  const out: Record<string, string> = {};
  const rgb = (css: string) => resolve(css) ?? fromRgb(css);
  const canvasCss = read("--background");
  const canvas = rgb(canvasCss);
  const card = rgb(read("--card") || canvasCss);
  const mutedCss = read("--muted");
  const muted = mutedCss === "" ? canvas : rgb(mutedCss);
  const block =
    canvas === null || muted === null
      ? null
      : over(muted, canvas, BLOCK_FILL_OPACITY);
  const wait = hueCss(read, mode, WAIT_HUE);
  if (wait !== "") {
    out["--flow-wait"] = readable(
      wait,
      [canvas, block],
      resolve,
      "a wait edge",
    );
  }
  const marks: [name: string, css: string, what: string][] = [
    ["--flow-focus", read("--ring"), "the ring of the box with the keys"],
    ["--flow-ring", read("--foreground"), "the selected ring"],
    ["--flow-pin", read("--primary"), "the pin"],
  ];
  for (const [name, css, what] of marks) {
    if (css !== "") {
      out[name] = readable(css, [canvas, block, card], resolve, what);
    }
  }
  for (const hue of FLOW_TONES) {
    const css = hueCss(read, mode, hue);
    if (css !== "") {
      out[`--flow-tone-${hue}`] = readable(
        css,
        [card],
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
