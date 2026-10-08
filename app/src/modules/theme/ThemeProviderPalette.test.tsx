// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider } from "./ThemeProvider";
import { storedPrefs, themeDesk } from "./themeDesk.test-support";
import { catppuccin } from "./themes/catppuccin";

/**
 * The real provider, settings store and theme client, on a desktop whose
 * settings hold `themeId` in dark mode and which serves no theme authority.
 */
function storedTheme(themeId: string): void {
  themeDesk({
    hylla_app_store_entries: storedPrefs({ theme: "dark", themeId }),
    // Loading the settings carries old font rows forward, a write.
    hylla_app_store_set: () => null,
    theme_authority_snapshot: () => null,
  });
}

const root = () => document.documentElement.style;

beforeEach(() => {
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
  const map = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
    clear: () => map.clear(),
  });
  document.documentElement.removeAttribute("style");
});

afterEach(async () => {
  cleanup();
  // The provider lets go of its listeners as it unmounts, through the desktop.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllGlobals();
});

/**
 * What the provider paints, read off the document — never off a mocked
 * `applyTheme`. The stylesheet's own tokens are Terax's, so a selection that
 * paints nothing inline renders Terax whatever the picker says.
 */
describe("the painted palette matches the selected theme", () => {
  it("Catppuccin paints Mocha onto the chrome and the terminal", async () => {
    storedTheme("catppuccin");
    render(<ThemeProvider>{null}</ThemeProvider>);

    const mocha = catppuccin.variants.dark?.colors;
    const ansi = catppuccin.variants.dark?.terminal?.ansi;
    await waitFor(() =>
      expect(root().getPropertyValue("--background")).toBe("#1e1e2e"),
    );
    expect(mocha?.background).toBe("#1e1e2e");
    expect(root().getPropertyValue("--foreground")).toBe("#cdd6f4");
    expect(root().getPropertyValue("--sidebar")).toBe("#181825");
    expect(root().getPropertyValue("--terminal-ansi-red")).toBe(ansi?.[1]);
    expect(root().getPropertyValue("--terminal-cursor")).toBe("#f5e0dc");
  });

  it("Terax paints nothing inline, so the stylesheet's Terax tokens show", async () => {
    storedTheme("terax-default");
    document.documentElement.style.setProperty("--background", "#1e1e2e");
    render(<ThemeProvider>{null}</ThemeProvider>);

    await waitFor(() =>
      expect(root().getPropertyValue("--background")).toBe(""),
    );
    expect(root().getPropertyValue("--terminal-ansi-red")).toBe("");
  });
});
