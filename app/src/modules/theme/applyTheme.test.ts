// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { applyTheme, clearTheme } from "./applyTheme";
import { listBuiltinThemes } from "./themes";
import type { Theme } from "./types";

// A theme sets colours, never the corner size: the app has one (DL-545), and a
// theme's own would round short boxes into pills.

const root = () => document.documentElement.style;

afterEach(() => {
  clearTheme();
  root().removeProperty("--radius");
});

describe("a theme never sets the corner size", () => {
  it("applies a theme's colours and leaves --radius alone", () => {
    const theme: Theme = {
      id: "saved-with-radius",
      name: "Saved with radius",
      variants: {
        dark: { colors: { background: "#101010", radius: "2rem" } },
      },
    };
    applyTheme(theme, "dark");
    expect(root().getPropertyValue("--background")).toBe("#101010");
    expect(root().getPropertyValue("--radius")).toBe("");
  });

  it("no built-in theme carries a radius", () => {
    const carrying = listBuiltinThemes().flatMap((t) =>
      (["light", "dark"] as const)
        .filter((m) => t.variants[m]?.colors?.radius !== undefined)
        .map((m) => `${t.id}.${m}`),
    );
    expect(carrying).toEqual([]);
  });
});

describe("a count bubble's fill follows the theme (DL-604 item 2)", () => {
  const theme = (primary: string, primaryForeground: string): Theme => ({
    id: "accented",
    name: "Accented",
    variants: { light: { colors: { primary, primaryForeground } } },
  });

  it("is the accent itself where its label already reads at AA", () => {
    applyTheme(theme("#1d4ed8", "#ffffff"), "light");
    expect(root().getPropertyValue("--count-accent")).toBe("#1d4ed8");
  });

  it("is the accent darkened just enough where its label does not", () => {
    // Everforest light's own pair: a light label on a mid green.
    applyTheme(theme("#8da101", "#fdf6e3"), "light");
    const fill = root().getPropertyValue("--count-accent");
    expect(fill).toMatch(/^#[0-9a-f]{6}$/);
    expect(fill).not.toBe("#8da101");
  });

  it("is left to the stylesheet, and said, for an accent spelled some other way", () => {
    const warned: unknown[] = [];
    const warn = console.warn;
    console.warn = (...args: unknown[]) => warned.push(args.join(" "));
    try {
      applyTheme(theme("oklch(0.5 0.1 120)", "#ffffff"), "light");
    } finally {
      console.warn = warn;
    }
    expect(root().getPropertyValue("--count-accent")).toBe("");
    expect(String(warned[0])).toContain("oklch(0.5 0.1 120)");
  });

  it("goes with the theme", () => {
    applyTheme(theme("#8da101", "#fdf6e3"), "light");
    clearTheme();
    expect(root().getPropertyValue("--count-accent")).toBe("");
  });
});

describe("the phone bar's new dot follows the theme's accent (DL-612)", () => {
  const theme = (primary: string, card: string): Theme => ({
    id: "dotted",
    name: "Dotted",
    variants: { light: { colors: { primary, card } } },
  });

  it("is the accent itself where it already stands out from the bar at 3:1", () => {
    applyTheme(theme("#1d4ed8", "#ffffff"), "light");
    expect(root().getPropertyValue("--new-dot")).toBe("#1d4ed8");
  });

  it("is the accent nudged just enough where it does not", () => {
    applyTheme(theme("#d0d0ff", "#ffffff"), "light");
    const fill = root().getPropertyValue("--new-dot");
    expect(fill).toMatch(/^#[0-9a-f]{6}$/);
    expect(fill).not.toBe("#d0d0ff");
  });

  it("goes with the theme", () => {
    applyTheme(theme("#d0d0ff", "#ffffff"), "light");
    clearTheme();
    expect(root().getPropertyValue("--new-dot")).toBe("");
  });
});
