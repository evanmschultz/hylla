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
