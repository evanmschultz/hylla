// @vitest-environment jsdom
import { contrastOf, parseRgb } from "@/modules/theme/readableAccent";
import { listBuiltinThemes } from "@/modules/theme/themes";
import type { ThemeColors } from "@/modules/theme/types";
import { describe, expect, it } from "vitest";
import {
  type ColorContext,
  contextResolver,
  FALLBACK_GRAPH_COLORS,
  graphColors,
  HUE_FALLBACK,
  HUES,
  OTHER_KIND_COLOR,
  pickHueCss,
  type Rgba,
  rootColorMode,
  themeSignature,
} from "./themeColors";

const reader =
  (vars: Record<string, string>) =>
  (name: string): string =>
    vars[name] ?? "";

describe("pickHueCss", () => {
  const both = reader({
    "--terminal-ansi-blue": "#0000aa",
    "--terminal-ansi-bright-blue": "#5555ff",
  });

  it("takes the bright variant on a dark canvas", () => {
    expect(pickHueCss(both, "dark").blue).toBe("#5555ff");
  });

  it("takes the plain variant on a light canvas", () => {
    expect(pickHueCss(both, "light").blue).toBe("#0000aa");
  });

  it("takes the other variant when the preferred one is empty", () => {
    const plainOnly = reader({ "--terminal-ansi-red": "#aa0000" });
    expect(pickHueCss(plainOnly, "dark").red).toBe("#aa0000");
  });

  it("falls back to the Tol colour of the same name, slot by slot", () => {
    const none = pickHueCss(reader({}), "light");
    expect(none).toEqual({
      blue: "#4477AA",
      magenta: "#AA3377",
      yellow: "#CCBB44",
      green: "#228833",
      cyan: "#66CCEE",
      red: "#EE6677",
    });
  });
});

describe("graphColors", () => {
  it("keeps a light yellow 3:1 from a light canvas", () => {
    const colors = graphColors({
      read: reader({
        "--background": "#ffffff",
        "--terminal-ansi-yellow": "#ffff55",
      }),
      mode: "light",
    });
    const drawn = parseRgb(colors.hue.yellow);
    expect(drawn).not.toBeNull();
    if (drawn === null) return;
    expect(contrastOf(drawn, [255, 255, 255])).toBeGreaterThanOrEqual(3);
    // The renderer draws the same colour the legend shows.
    expect(colors.hueRgba.yellow).toEqual([
      drawn[0] / 255,
      drawn[1] / 255,
      drawn[2] / 255,
      1,
    ]);
  });

  it("keeps a hue that already clears 3:1 exactly as the theme wrote it", () => {
    const colors = graphColors({
      read: reader({
        "--background": "#000000",
        "--terminal-ansi-bright-blue": "#5555ff",
      }),
      mode: "dark",
    });
    expect(colors.hue.blue).toBe("#5555ff");
  });

  it("reads selection from --primary and links from --muted-foreground", () => {
    const colors = graphColors({
      read: reader({
        "--primary": "#ff0000",
        "--muted-foreground": "#00ff00",
      }),
      mode: "dark",
    });
    expect(colors.primary).toEqual([1, 0, 0, 1]);
    expect(colors.muted).toEqual([0, 1, 0, 1]);
    expect(colors.otherRgba).toEqual([0, 1, 0, 1]);
  });

  it("keeps selection, links and the focus ring 3:1 from the canvas", () => {
    const colors = graphColors({
      read: reader({
        "--background": "#000000",
        "--foreground": "#202020",
        "--primary": "#1a1a40",
        "--muted-foreground": "#222222",
      }),
      mode: "dark",
    });
    for (const c of [colors.primary, colors.muted, colors.ring]) {
      const rgb: [number, number, number] = [
        Math.round(c[0] * 255),
        Math.round(c[1] * 255),
        Math.round(c[2] * 255),
      ];
      expect(contrastOf(rgb, [0, 0, 0])).toBeGreaterThanOrEqual(3);
    }
  });

  it("draws the focus ring in the theme's foreground, apart from the selected dot", () => {
    const colors = graphColors({
      read: reader({
        "--background": "#ffffff",
        "--foreground": "#111111",
        "--primary": "#0055cc",
      }),
      mode: "light",
    });
    expect(colors.ring).toEqual([17 / 255, 17 / 255, 17 / 255, 1]);
    expect(colors.ring).not.toEqual(colors.primary);
  });

  it("uses a resolver for spellings it cannot parse itself", () => {
    const colors = graphColors({
      read: reader({ "--primary": "oklch(0.5 0.1 200)" }),
      mode: "light",
      resolve: (css) => (css.startsWith("oklch") ? [0.2, 0.4, 0.6, 1] : null),
    });
    expect(colors.primary).toEqual([0.2, 0.4, 0.6, 1]);
  });

  it("falls back to Tol and its grey only where the theme is empty", () => {
    expect(FALLBACK_GRAPH_COLORS.hue).toEqual(HUE_FALLBACK);
    expect(FALLBACK_GRAPH_COLORS.other).toBe(OTHER_KIND_COLOR);
  });

  it("draws the named fallback for a value the resolver cannot read", () => {
    const colors = graphColors({
      read: reader({
        "--primary": "not-a-colour",
        "--terminal-ansi-yellow": "oklch(nonsense)",
      }),
      mode: "light",
      resolve: contextResolver(stubContext()),
    });
    expect(colors.primary).toEqual([0x59 / 255, 0xb8 / 255, 1, 1]);
    expect(colors.hue.yellow).toBe(HUE_FALLBACK.yellow);
  });
});

/**
 * A 2D context as a browser keeps one: it takes a colour it can read and
 * ignores any other, keeping the colour it had. This one reads #rrggbb only.
 */
function stubContext(): ColorContext {
  let style = "#000000";
  let painted = "#000000";
  return {
    get fillStyle() {
      return style;
    },
    set fillStyle(value) {
      if (typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value))
        style = value.toLowerCase();
    },
    clearRect: () => undefined,
    fillRect: () => {
      painted = style;
    },
    getImageData: () => {
      const n = Number.parseInt(painted.slice(1), 16);
      return {
        data: new Uint8ClampedArray([
          (n >> 16) & 255,
          (n >> 8) & 255,
          n & 255,
          255,
        ]),
      } as ImageData;
    },
  } as ColorContext;
}

describe("contextResolver", () => {
  it("reads a colour the context reads", () => {
    expect(contextResolver(stubContext())("#ff8000")).toEqual([
      1,
      0x80 / 255,
      0,
      1,
    ]);
  });

  it("reads black and white, the two colours it checks against", () => {
    const resolve = contextResolver(stubContext());
    expect(resolve("#000000")).toEqual([0, 0, 0, 1]);
    expect(resolve("#ffffff")).toEqual([1, 1, 1, 1]);
  });

  it("refuses a value the context ignores, and an empty one", () => {
    const resolve = contextResolver(stubContext());
    expect(resolve("oklch(nonsense)")).toBeNull();
    expect(resolve("")).toBeNull();
  });
});

describe("themeSignature", () => {
  const base = {
    "--background": "#000000",
    "--primary": "#ff0000",
    "--app-zoom": "1",
  };

  it("stays the same when only a value the graph does not read changes", () => {
    expect(themeSignature(reader(base), "dark")).toBe(
      themeSignature(reader({ ...base, "--app-zoom": "1.1" }), "dark"),
    );
  });

  it("changes with any colour the graph reads, and with the mode", () => {
    const before = themeSignature(reader(base), "dark");
    expect(
      themeSignature(reader({ ...base, "--primary": "#00ff00" }), "dark"),
    ).not.toBe(before);
    expect(
      themeSignature(
        reader({ ...base, "--terminal-ansi-bright-cyan": "#00ffff" }),
        "dark",
      ),
    ).not.toBe(before);
    expect(themeSignature(reader(base), "light")).not.toBe(before);
  });
});

/** `ThemeColors` key to its custom property, as the theme writes it. */
function cssVar(key: string): string {
  return `--${key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}`;
}

const ANSI_NAMES = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
] as const;

/** sRGB channels to OKLab (Ottosson), for a distance the eye agrees with. */
function oklab([r, g, b]: Rgba): [number, number, number] {
  const lin = (c: number) =>
    c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  const [lr, lg, lb] = [lin(r), lin(g), lin(b)];
  const l = Math.cbrt(
    0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb,
  );
  const m = Math.cbrt(
    0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb,
  );
  const s = Math.cbrt(
    0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb,
  );
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/**
 * The closest two kind hues may be drawn, as an OKLab distance: about eight
 * times the smallest step the eye notices (0.01), so two kinds side by side
 * on the canvas read as two colours, not one colour twice.
 */
const MIN_HUE_DISTANCE = 0.08;

/**
 * The most the debt list below may ever hold: the variants it holds now. The
 * list may only shrink, so a test fails when it names a variant outside this
 * set. A new entry here, or in the list, needs the developer's yes: the
 * palette of every theme is his ruling.
 */
const HUE_DISTANCE_DEBT_CEILING: ReadonlySet<string> = new Set([
  "catppuccin dark",
  "claude dark",
  "kanagawa light",
  "kanagawa dark",
  "kanagawa-dragon dark",
  "rose-pine light",
  "everforest dark",
  "nord light",
  "nord dark",
  "gruvbox dark",
  "solarized dark",
  "tide light",
  "tide dark",
  "sage light",
  "sage dark",
  "caffeine dark",
]);

/**
 * MEASURED DEBT, pinned rather than hidden: in these variants two or more of
 * the six drawn hues sit closer than {@link MIN_HUE_DISTANCE}, mostly where a
 * theme's own terminal palette puts blue, cyan and green side by side. Fixing
 * one means a palette choice for that theme. The list may only SHRINK: a
 * variant that now passes fails here until it is removed, a variant not
 * listed must pass outright, and a variant outside
 * {@link HUE_DISTANCE_DEBT_CEILING} may never be added.
 */
const HUE_DISTANCE_DEBT = new Set([
  "catppuccin dark",
  "claude dark",
  "kanagawa light",
  "kanagawa dark",
  "kanagawa-dragon dark",
  "rose-pine light",
  "everforest dark",
  "nord light",
  "nord dark",
  "gruvbox dark",
  "solarized dark",
  "tide light",
  "tide dark",
  "sage light",
  "sage dark",
  "caffeine dark",
]);

describe("shipped themes keep their six drawn hues apart", () => {
  const cases = listBuiltinThemes().flatMap((theme) =>
    (["light", "dark"] as const).flatMap((mode) => {
      const variant = theme.variants[mode];
      if (variant?.colors === undefined) return [];
      const vars: Record<string, string> = {};
      for (const [key, value] of Object.entries(variant.colors as ThemeColors))
        if (typeof value === "string") vars[cssVar(key)] = value;
      const ansi = variant.terminal?.ansi ?? [];
      ansi.forEach((value, i) => {
        const name = ANSI_NAMES[i % 8];
        vars[`--terminal-ansi-${i < 8 ? "" : "bright-"}${name}`] = value;
      });
      return [{ id: `${theme.id} ${mode}`, mode, vars }];
    }),
  );

  it("the debt list only shrinks: at most 16 entries, each one already in it", () => {
    expect(HUE_DISTANCE_DEBT_CEILING.size).toBe(16);
    expect(HUE_DISTANCE_DEBT.size).toBeLessThanOrEqual(16);
    expect(
      [...HUE_DISTANCE_DEBT].filter((id) => !HUE_DISTANCE_DEBT_CEILING.has(id)),
    ).toEqual([]);
  });

  it("names only variants that exist in the debt list", () => {
    const ids = new Set(cases.map((c) => c.id));
    expect([...HUE_DISTANCE_DEBT].filter((id) => !ids.has(id))).toEqual([]);
  });

  it.each(cases)("$id", ({ id, mode, vars }) => {
    const colors = graphColors({ read: reader(vars), mode });
    const near: string[] = [];
    for (let i = 0; i < HUES.length; i += 1) {
      for (let j = i + 1; j < HUES.length; j += 1) {
        const a = oklab(colors.hueRgba[HUES[i]]);
        const b = oklab(colors.hueRgba[HUES[j]]);
        const d = Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
        if (d < MIN_HUE_DISTANCE)
          near.push(
            `${HUES[i]} ${colors.hue[HUES[i]]} ~ ${HUES[j]} ${colors.hue[HUES[j]]}: ${d.toFixed(3)}`,
          );
      }
    }
    if (HUE_DISTANCE_DEBT.has(id)) {
      expect(
        near.length,
        `${id} now keeps its hues apart: remove it from HUE_DISTANCE_DEBT`,
      ).toBeGreaterThan(0);
    } else {
      expect(near).toEqual([]);
    }
  });
});

describe("rootColorMode", () => {
  it("reads the color-scheme style a theme switch writes", () => {
    const root = document.createElement("div");
    root.classList.add("dark");
    root.style.colorScheme = "light";
    expect(rootColorMode(root)).toBe("light");
    root.style.colorScheme = "dark";
    expect(rootColorMode(root)).toBe("dark");
  });
});
