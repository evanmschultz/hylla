// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { applyTheme, clearTheme } from "./applyTheme";
import { boardColours, boardColourToken } from "./boardColours";
import type { Theme } from "./types";
import { validateTheme } from "./validateTheme";

afterEach(clearTheme);

const theme = (boardColours: Record<string, string>): Theme => ({
  id: "board-test",
  name: "Board test",
  variants: { dark: { boardColours } },
});

describe("declared board colours", () => {
  it("derives old themes from their own ANSI colours and lets explicit names override", () => {
    const ansi = Array.from(
      { length: 16 },
      (_, i) => `#${i.toString(16).repeat(6)}`,
    ) as unknown as NonNullable<
      NonNullable<Theme["variants"]["dark"]>["terminal"]
    >["ansi"];
    expect(
      boardColours({
        terminal: { ansi },
        boardColours: { blue: "#abcdef", custom: "#123456" },
      }),
    ).toEqual({
      red: "#111111",
      orange: "#bbbbbb",
      yellow: "#333333",
      green: "#222222",
      teal: "#666666",
      blue: "#abcdef",
      purple: "#555555",
      pink: "#dddddd",
      grey: "#888888",
      custom: "#123456",
    });
    expect(boardColours({})).toEqual({});
  });
  it("keeps distinct arbitrary names in distinct CSS tokens", () => {
    const names = [
      "blue",
      "my-hue",
      "my_hue",
      "blue; color:red",
      "日本",
      "_65_",
    ];
    const tokens = names.map(boardColourToken);
    expect(new Set(tokens).size).toBe(names.length);
    expect(
      tokens.every((token) => /^--board-colour-[a-z0-9_-]+$/.test(token)),
    ).toBe(true);
  });
  it("accepts a legacy variant without adding a palette field", () => {
    const result = validateTheme({
      id: "legacy",
      name: "Legacy",
      variants: { dark: {} },
    });
    expect(result.ok).toBe(true);
    if (!result.ok) throw new Error(result.error);
    const dark = result.theme.variants.dark;
    expect(dark).toBeDefined();
    expect(Object.keys(dark ?? {})).not.toContain("boardColours");
  });
  it("preserves user palette names through validation", () => {
    const result = validateTheme(
      theme({ blue: "#124578", "my-hue": "#abcdef" }),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) throw new Error(result.error);
    expect(result.theme.variants.dark?.boardColours).toEqual({
      blue: "#124578",
      "my-hue": "#abcdef",
    });
  });

  it("rejects malformed palette entries rather than dropping them", () => {
    for (const boardColours of [
      [],
      { blue: 12 },
      { blue: "" },
      { blue: "  " },
      { "": "red" },
      { "  ": "red" },
    ]) {
      const result = validateTheme({
        ...theme({}),
        variants: { dark: { boardColours } },
      });
      expect(result.ok).toBe(false);
      if (result.ok) throw new Error("malformed palette accepted");
      expect(result.error).toContain("boardColours must");
    }
  });

  it("applies the selected variant and removes every old palette token", () => {
    applyTheme(theme({ blue: "#124578", custom: "#abcdef" }), "dark");
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-blue"),
    ).toBe("#124578");
    applyTheme(theme({ grey: "#667788" }), "dark");
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-blue"),
    ).toBe("");
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-custom"),
    ).toBe("");
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-grey"),
    ).toBe("#667788");
    clearTheme();
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-grey"),
    ).toBe("");
  });

  it("clears the board palette when a theme has no variant to apply", () => {
    applyTheme(theme({ blue: "#124578" }), "dark");
    applyTheme({ ...theme({}), variants: {} }, "dark");
    expect(
      document.documentElement.style.getPropertyValue("--board-colour-blue"),
    ).toBe("");
    expect(document.documentElement.style.colorScheme).toBe("dark");
  });
});
