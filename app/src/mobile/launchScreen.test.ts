import { readFileSync } from "node:fs";
import path from "node:path";
import { getDefaultTheme } from "@/modules/theme/themes";
import { describe, expect, it } from "vitest";

/**
 * The phone's native launch screen, shown before the webview has drawn a
 * frame. It is the tracked source of truth: `tauri ios init` writes it once
 * and `tauri ios build` never rewrites it (the signed build restores only the
 * files it stamps). A white screen there reads as a hung app, so it shows the
 * app's own background in both modes, and its name.
 */
const apple = path.resolve(__dirname, "../../../mobile/src-tauri/gen/apple");
const storyboard = readFileSync(
  path.join(apple, "LaunchScreen.storyboard"),
  "utf8",
);

type Component = { red: string; green: string; blue: string; alpha: string };
type ColorSet = {
  colors: {
    appearances?: { appearance: string; value: string }[];
    color: { "color-space": string; components: Component };
  }[];
};

function colorSet(name: string): ColorSet {
  return JSON.parse(
    readFileSync(
      path.join(apple, "Assets.xcassets", `${name}.colorset`, "Contents.json"),
      "utf8",
    ),
  ) as ColorSet;
}

/** A colour set's light and dark colours, as `#rrggbb`. */
function modes(set: ColorSet): { light?: string; dark?: string } {
  const hex = (c: Component) =>
    `#${[c.red, c.green, c.blue]
      .map((v) => Number(v).toString(16).padStart(2, "0"))
      .join("")}`;
  const out: { light?: string; dark?: string } = {};
  for (const entry of set.colors) {
    const dark = entry.appearances?.some(
      (a) => a.appearance === "luminosity" && a.value === "dark",
    );
    out[dark ? "dark" : "light"] = hex(entry.color.components);
  }
  return out;
}

/** The default theme's colours in `mode`; a theme missing one fails here. */
function colorsOf(mode: "light" | "dark") {
  const colors = getDefaultTheme().variants[mode]?.colors;
  if (colors === undefined) throw new Error(`the default theme has no ${mode}`);
  return colors;
}

describe("the phone's launch screen", () => {
  const theme = {
    light: { colors: colorsOf("light") },
    dark: { colors: colorsOf("dark") },
  };

  it("paints the app's own background, light and dark, never the system's white", () => {
    expect(storyboard).not.toContain("systemBackgroundColor");
    expect(storyboard).toMatch(
      /<color key="backgroundColor" name="LaunchBackground"\/>/,
    );
    expect(modes(colorSet("LaunchBackground"))).toEqual({
      light: theme.light.colors.background,
      dark: theme.dark.colors.background,
    });
  });

  it("names the app, in the app's own text colour", () => {
    const label = storyboard.match(
      /<label [^>]*text="([^"]*)"[\s\S]*?<\/label>/,
    );
    expect(label?.[1]).toBe("Hylla");
    expect(label?.[0]).toMatch(/<color key="textColor" name="LaunchText"\/>/);
    expect(modes(colorSet("LaunchText"))).toEqual({
      light: theme.light.colors.foreground,
      dark: theme.dark.colors.foreground,
    });
  });

  it("declares every named colour it uses, so the storyboard compiles", () => {
    const used = [...storyboard.matchAll(/name="(Launch\w+)"/g)].map(
      (m) => m[1],
    );
    const declared = [...storyboard.matchAll(/<namedColor name="(\w+)">/g)].map(
      (m) => m[1],
    );
    expect(new Set(used)).toEqual(new Set(declared));
  });
});
