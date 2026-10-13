// @vitest-environment jsdom
import { LEGACY_LOCAL_KEYS, LOCAL_KEYS } from "@/lib/storageNames";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  paintStoredTheme,
  readFastMode,
  readFastThemeId,
  readFastThemeRecord,
  writeFastThemeRecord,
} from "./fastPath";
import { getDefaultTheme } from "./themes";

const MODE_KEY = LOCAL_KEYS.themeMode;
const THEME_ID_KEY = LOCAL_KEYS.themeId;

function fakeStorage() {
  const map = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
    clear: () => map.clear(),
  });
}

function systemPrefers(dark: boolean) {
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: dark,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
}

function root(): HTMLElement {
  return document.documentElement;
}

describe("paintStoredTheme", () => {
  beforeEach(() => {
    fakeStorage();
    root().className = "";
    root().removeAttribute("style");
    systemPrefers(false);
  });

  it("wears the theme the authority chose, not the shipped default", () => {
    window.localStorage.setItem(THEME_ID_KEY, "kanagawa");
    paintStoredTheme(root());
    const chosen = root().style.getPropertyValue("--background");

    root().className = "";
    root().removeAttribute("style");
    window.localStorage.setItem(THEME_ID_KEY, "terax-default");
    paintStoredTheme(root());

    expect(chosen).not.toBe("");
    expect(root().style.getPropertyValue("--background")).not.toBe(chosen);
  });

  it("sets color-scheme, which is the only thing native controls follow", () => {
    window.localStorage.setItem(MODE_KEY, "dark");
    paintStoredTheme(root());
    expect(root().style.colorScheme).toBe("dark");

    window.localStorage.setItem(MODE_KEY, "light");
    paintStoredTheme(root());
    expect(root().style.colorScheme).toBe("light");
  });

  it("carries exactly one mode class across a repaint", () => {
    window.localStorage.setItem(MODE_KEY, "dark");
    paintStoredTheme(root());
    window.localStorage.setItem(MODE_KEY, "light");
    paintStoredTheme(root());
    expect(root().classList.contains("light")).toBe(true);
    expect(root().classList.contains("dark")).toBe(false);
  });

  it("falls back to the default for a theme only the authority can resolve", () => {
    window.localStorage.setItem(MODE_KEY, "dark");
    window.localStorage.setItem(THEME_ID_KEY, "kanagawa");
    paintStoredTheme(root());
    const kanagawa = root().style.getPropertyValue("--background");
    expect(kanagawa).not.toBe("");

    window.localStorage.setItem(THEME_ID_KEY, "a-custom-theme-id");
    expect(() => paintStoredTheme(root())).not.toThrow();
    // Falling back paints the DEFAULT's own variables — the previous theme's
    // must be gone, not left behind.
    const fallback = root().style.getPropertyValue("--background");
    expect(fallback).not.toBe(kanagawa);
    expect(fallback).toBe(getDefaultTheme().variants.dark?.colors?.background);
    expect(root().classList.contains("dark")).toBe(true);
  });

  it("wears the custom theme the authority kept, and only that one, checked", () => {
    window.localStorage.setItem(MODE_KEY, "dark");
    window.localStorage.setItem(THEME_ID_KEY, "desk-theme");
    const desk = {
      id: "desk-theme",
      name: "Desk",
      variants: { dark: { colors: { background: "#101010" } } },
    };
    writeFastThemeRecord(desk);
    paintStoredTheme(root());
    expect(root().style.getPropertyValue("--background")).toBe("#101010");

    const fallback = getDefaultTheme().variants.dark?.colors?.background;
    // Kept for another id: not this one.
    window.localStorage.setItem(THEME_ID_KEY, "other-theme");
    paintStoredTheme(root());
    expect(root().style.getPropertyValue("--background")).toBe(fallback);
    // A value storage mangled: refused, never painted.
    window.localStorage.setItem(THEME_ID_KEY, "desk-theme");
    window.localStorage.setItem(
      LOCAL_KEYS.themeRecord,
      JSON.stringify({ ...desk, variants: "nope" }),
    );
    paintStoredTheme(root());
    expect(root().style.getPropertyValue("--background")).toBe(fallback);
    window.localStorage.setItem(LOCAL_KEYS.themeRecord, "{torn");
    expect(readFastThemeRecord("desk-theme")).toBeNull();
    // Forgotten when the authority selects a built-in.
    writeFastThemeRecord(desk);
    writeFastThemeRecord(null);
    expect(window.localStorage.getItem(LOCAL_KEYS.themeRecord)).toBeNull();
  });

  it("reads the same keys the authority writes", () => {
    window.localStorage.setItem(MODE_KEY, "light");
    window.localStorage.setItem(THEME_ID_KEY, "nord");
    expect(readFastMode("dark")).toBe("light");
    expect(readFastThemeId("terax-default")).toBe("nord");
  });

  it("carries the mode and theme an older build stored", () => {
    window.localStorage.setItem(LEGACY_LOCAL_KEYS[MODE_KEY], "light");
    window.localStorage.setItem(LEGACY_LOCAL_KEYS[THEME_ID_KEY], "nord");
    expect(readFastMode("dark")).toBe("light");
    expect(readFastThemeId("kanagawa")).toBe("nord");
    expect(window.localStorage.getItem(MODE_KEY)).toBe("light");
    expect(window.localStorage.getItem(THEME_ID_KEY)).toBe("nord");
  });

  it("refuses a stored mode it does not recognise", () => {
    window.localStorage.setItem(MODE_KEY, "midnight");
    expect(readFastMode("dark")).toBe("dark");
  });
});
