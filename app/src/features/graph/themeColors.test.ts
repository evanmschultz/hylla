// @vitest-environment jsdom
import { contrastOf, parseRgb } from "@/modules/theme/readableAccent";
import { describe, expect, it } from "vitest";
import {
  FALLBACK_GRAPH_COLORS,
  graphColors,
  HUES,
  KIND_COLORS,
  OTHER_KIND_COLOR,
  pickHueCss,
  rootColorMode,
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

  it("falls back to Tol, slot by slot, when the theme sets neither", () => {
    const none = pickHueCss(reader({}), "light");
    expect(HUES.map((h) => none[h])).toEqual([...KIND_COLORS]);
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

  it("uses a resolver for spellings it cannot parse itself", () => {
    const colors = graphColors({
      read: reader({ "--primary": "oklch(0.5 0.1 200)" }),
      mode: "light",
      resolve: (css) => (css.startsWith("oklch") ? [0.2, 0.4, 0.6, 1] : null),
    });
    expect(colors.primary).toEqual([0.2, 0.4, 0.6, 1]);
  });

  it("falls back to Tol and its grey only where the theme is empty", () => {
    expect(HUES.map((h) => FALLBACK_GRAPH_COLORS.hue[h])).toEqual([
      ...KIND_COLORS,
    ]);
    expect(FALLBACK_GRAPH_COLORS.other).toBe(OTHER_KIND_COLOR);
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
