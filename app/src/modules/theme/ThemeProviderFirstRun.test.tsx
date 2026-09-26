// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The authority never answers here, so the seed the provider starts from is
// the only thing on screen — which is exactly the frame a first launch shows.
vi.mock("@/modules/settings/store", () => ({
  DEFAULT_THEME_ID: "catppuccin",
  loadPreferences: vi.fn(() => new Promise(() => {})),
  onPreferencesChange: vi.fn(() => new Promise(() => {})),
  setTheme: vi.fn(),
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
vi.mock("./applyTheme", () => ({ applyTheme: vi.fn(), clearTheme: vi.fn() }));

import { applyMobileTheme } from "@/mobile/mobileTheme";
import { applyTheme, clearTheme } from "./applyTheme";
import { FIRST_RUN_MODE, resolveFastMode } from "./fastPath";
import { ThemeProvider, useTheme } from "./ThemeProvider";

function Probe() {
  const { mode, resolvedMode } = useTheme();
  return <span data-testid="probe">{`${mode}|${resolvedMode}`}</span>;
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

beforeEach(() => {
  // Nothing has ever been stored: that is what makes this a FIRST run.
  const map = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
    clear: () => map.clear(),
  });
  document.documentElement.className = "";
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/**
 * The phone's pair and lock screens paint from `applyMobileTheme`, the terminal
 * after them from this provider. A provider that answers first run with its own
 * literal shows one mode on the first screen and the other on every screen
 * after it, inside one launch, with no theme change in between.
 */
describe("ThemeProvider first run", () => {
  for (const systemDark of [false, true]) {
    it(`seeds the shared first-run answer, systemDark=${systemDark}`, () => {
      systemPrefers(systemDark);
      render(
        <ThemeProvider>
          <Probe />
        </ThemeProvider>,
      );

      const expected = resolveFastMode(FIRST_RUN_MODE, systemDark);
      // Both halves are load-bearing: the seed IS the shared constant, and it
      // is followed. A literal default passes one arm and fails the other.
      expect(screen.getByTestId("probe").textContent).toBe(
        `${FIRST_RUN_MODE}|${expected}`,
      );
      expect(document.documentElement.classList.contains(expected)).toBe(true);
    });
  }

  // The stylesheet tokens are Terax's; a default that clears to them shows
  // Terax under the Catppuccin name.
  it("paints the default's own palette, never the stylesheet's", () => {
    systemPrefers(true);
    vi.mocked(applyTheme).mockClear();
    vi.mocked(clearTheme).mockClear();
    render(
      <ThemeProvider>
        <Probe />
      </ThemeProvider>,
    );

    expect(clearTheme).not.toHaveBeenCalled();
    const [theme, mode] = vi.mocked(applyTheme).mock.lastCall ?? [];
    expect(theme?.id).toBe("catppuccin");
    expect(mode).toBe("dark");
    expect(theme?.variants.dark?.colors?.background).toBe("#1e1e2e");
  });
});

const BOOT_SCRIPT = readFileSync(
  path.resolve(__dirname, "../../../mobile.html"),
  "utf8",
).match(/<script>([\s\S]*?)<\/script>/)?.[1] as string;

function paintedMode(): string {
  const el = document.documentElement;
  return el.classList.contains("dark")
    ? "dark"
    : el.classList.contains("light")
      ? "light"
      : "";
}

function resetPaint() {
  document.documentElement.className = "";
  document.documentElement.removeAttribute("style");
}

const DEVICE: [string, () => void][] = [
  ["the device asks for light", () => systemPrefers(false)],
  ["the device asks for dark", () => systemPrefers(true)],
  [
    "the webview refuses the media query",
    () =>
      vi.stubGlobal("matchMedia", () => {
        throw new Error("matchMedia denied");
      }),
  ],
];

/**
 * Three seats answer "is this a first run", each in its own language: the
 * `mobile.html` boot script before a byte of the bundle, `applyMobileTheme` for
 * the pair and lock screens, `ThemeProvider` for every screen after them. They
 * agree or the phone changes mode mid-launch — so the observable is the three
 * painted modes being ONE mode, never three separate literals that drift apart.
 *
 * A seat that THROWS fails this too, and must: `main.tsx` calls
 * `applyMobileTheme` at module scope, so a refused query there is a phone that
 * shows the right first frame and nothing after it.
 */
describe("the three first-run seats", () => {
  for (const [label, stubDevice] of DEVICE) {
    it(`paint one mode when ${label}`, () => {
      stubDevice();

      resetPaint();
      new Function(BOOT_SCRIPT)();
      const boot = paintedMode();

      resetPaint();
      applyMobileTheme(document.documentElement);
      const beforeReact = paintedMode();

      resetPaint();
      render(
        <ThemeProvider>
          <Probe />
        </ThemeProvider>,
      );
      const provider = screen.getByTestId("probe").textContent?.split("|")[1];

      expect(boot).not.toBe("");
      expect(beforeReact).toBe(boot);
      expect(provider).toBe(boot);
      expect(paintedMode()).toBe(boot);
    });
  }
});
