// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { applyMobileTheme } from "@/mobile/mobileTheme";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FIRST_RUN_MODE, resolveFastMode } from "./fastPath";
import { ThemeProvider, useTheme } from "./ThemeProvider";
import { never, themeDesk } from "./themeDesk.test-support";

/**
 * The real provider, settings store and theme client. The desktop never
 * answers the stored settings or the theme authority here, so the seed the
 * provider starts from is the only thing on screen, which is exactly the
 * frame a first launch shows.
 */
function firstLaunch(): void {
  themeDesk({
    hylla_app_store_entries: never,
    theme_authority_snapshot: never,
  });
}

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
  document.documentElement.removeAttribute("style");
  firstLaunch();
});

afterEach(async () => {
  cleanup();
  // The provider lets go of its listeners as it unmounts, through the desktop.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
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
  // Terax under the Catppuccin name. Read off the document, as it is seen.
  it("paints the default's own palette, never the stylesheet's", () => {
    systemPrefers(true);
    render(
      <ThemeProvider>
        <Probe />
      </ThemeProvider>,
    );

    const painted = document.documentElement.style;
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(painted.getPropertyValue("--background")).toBe("#1e1e2e");
    expect(painted.getPropertyValue("--foreground")).toBe("#cdd6f4");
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
