// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A theme swap that lets buttons animate their colours shows, part-way, the
// old theme's light label on the new theme's light fill. The swap must land
// with transitions off: both the mode class and the palette.
vi.mock("@/modules/settings/store", () => ({
  DEFAULT_THEME_ID: "catppuccin",
  loadPreferences: vi.fn(() => new Promise(() => {})),
  onPreferencesChange: vi.fn(() => new Promise(() => {})),
  setTheme: vi.fn(async () => {}),
  setThemeId: vi.fn(),
}));
vi.mock("./customThemes", async (importOriginal) => {
  const original = await importOriginal<typeof import("./customThemes")>();
  return {
    ...original,
    loadThemeAuthoritySnapshot: vi.fn(() => new Promise(() => {})),
    onCustomThemesChange: vi.fn(() => new Promise(() => {})),
    selectAuthoritativeTheme: vi.fn(),
  };
});
vi.mock("./SurfaceLayer", () => ({ SurfaceLayer: () => null }));
const painted = vi.hoisted(() => ({
  calls: [] as { mode: string; sheet: boolean }[],
}));
vi.mock("./applyTheme", () => ({
  applyTheme: (_theme: unknown, mode: string) => {
    painted.calls.push({
      mode,
      sheet: !!document.head.querySelector("[data-theme-swap]"),
    });
  },
  clearTheme: vi.fn(),
}));

import { ThemeProvider, useTheme } from "./ThemeProvider";

function Switch() {
  const { setMode, resolvedMode } = useTheme();
  return (
    <button type="button" onClick={() => setMode("light")}>
      {resolvedMode}
    </button>
  );
}

beforeEach(() => {
  painted.calls = [];
  const map = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
    clear: () => map.clear(),
  });
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
  document.documentElement.className = "";
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("a theme swap", () => {
  it("lands with every transition off, then turns them back on", async () => {
    const classFlips: boolean[] = [];
    const seen = new MutationObserver(() => {
      classFlips.push(!!document.head.querySelector("[data-theme-swap]"));
    });
    seen.observe(document.documentElement, { attributeFilter: ["class"] });
    render(
      <ThemeProvider>
        <Switch />
      </ThemeProvider>,
    );
    painted.calls = [];
    classFlips.length = 0;

    await act(async () => {
      screen.getByRole("button", { name: "dark" }).click();
    });
    await act(async () => {
      await Promise.resolve();
    });
    seen.disconnect();

    expect(document.documentElement.classList.contains("light")).toBe(true);
    expect(painted.calls).toEqual([{ mode: "light", sheet: true }]);
    expect(classFlips.length).toBeGreaterThan(0);
    expect(classFlips.every(Boolean)).toBe(true);

    await act(async () => {
      await new Promise((r) => setTimeout(r, 5));
    });
    expect(document.head.querySelector("[data-theme-swap]")).toBeNull();
  });
});
