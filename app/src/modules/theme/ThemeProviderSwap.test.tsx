// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, useTheme } from "./ThemeProvider";
import { never, themeDesk } from "./themeDesk.test-support";
import { catppuccin } from "./themes/catppuccin";

// A theme swap that lets buttons animate their colours shows, part-way, the
// old theme's light label on the new theme's light fill. The swap must land
// with transitions off: both the mode class and the palette. The real
// provider, settings store and theme client run; the desktop never answers
// the stored settings or the authority, and takes the new mode.
let saved: unknown[] = [];

function Switch() {
  const { setMode, resolvedMode } = useTheme();
  return (
    <button type="button" onClick={() => setMode("light")}>
      {resolvedMode}
    </button>
  );
}

beforeEach(() => {
  saved = [];
  themeDesk({
    hylla_app_store_entries: never,
    theme_authority_snapshot: never,
    hylla_app_store_set: (args) => {
      saved.push(args);
      return null;
    },
  });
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
  document.documentElement.removeAttribute("style");
});
afterEach(async () => {
  cleanup();
  // The provider lets go of its listeners as it unmounts, through the desktop.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllGlobals();
});

describe("a theme swap", () => {
  it("lands with every transition off, then turns them back on", async () => {
    // Each change to the mode class or the painted palette, and whether
    // transitions were off when it landed.
    const flips: { what: string; sheet: boolean }[] = [];
    const sheetOn = () => !!document.head.querySelector("[data-theme-swap]");
    const seen = new MutationObserver((records) => {
      for (const r of records)
        flips.push({ what: r.attributeName ?? "", sheet: sheetOn() });
    });
    render(
      <ThemeProvider>
        <Switch />
      </ThemeProvider>,
    );
    seen.observe(document.documentElement, {
      attributeFilter: ["class", "style"],
    });

    await act(async () => {
      screen.getByRole("button", { name: "dark" }).click();
    });
    await act(async () => {
      await Promise.resolve();
    });
    seen.disconnect();

    expect(document.documentElement.classList.contains("light")).toBe(true);
    // The light palette is the one painted.
    expect(
      document.documentElement.style.getPropertyValue("--background"),
    ).toBe(catppuccin.variants.light?.colors?.background);
    expect(flips.some((f) => f.what === "class")).toBe(true);
    expect(flips.some((f) => f.what === "style")).toBe(true);
    expect(flips.every((f) => f.sheet)).toBe(true);
    // The new mode is saved through the desktop.
    expect(saved).toEqual([
      { store: "settings", key: "theme", value: "light" },
    ]);

    await act(async () => {
      await new Promise((r) => setTimeout(r, 5));
    });
    expect(document.head.querySelector("[data-theme-swap]")).toBeNull();
  });
});
