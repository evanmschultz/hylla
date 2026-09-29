// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { LEGACY_LOCAL_KEYS, LOCAL_KEYS } from "@/lib/storageNames";
import { FIRST_RUN_MODE } from "@/modules/theme/fastPath";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { applyMobileTheme, resolveMobileMode } from "./mobileTheme";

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

describe("resolveMobileMode", () => {
  it("takes the phone's own pick over the device appearance", () => {
    expect(resolveMobileMode("light", true)).toBe("light");
    expect(resolveMobileMode("dark", false)).toBe("dark");
  });

  it("follows the device only when nothing was picked", () => {
    expect(resolveMobileMode("system", true)).toBe("dark");
    expect(resolveMobileMode("system", false)).toBe("light");
  });
});

describe("applyMobileTheme", () => {
  beforeEach(() => {
    fakeStorage();
    document.documentElement.className = "";
    document.documentElement.removeAttribute("style");
    systemPrefers(false);
  });

  // A second first-run answer in the phone's own paint is the whole defect:
  // the pair screen would wear it and the terminal would wear ThemeProvider's.
  it("takes its first-run answer from the shared one, never its own", () => {
    applyMobileTheme(document.documentElement);
    const light = resolveMobileMode(FIRST_RUN_MODE, false);
    expect(document.documentElement.classList.contains(light)).toBe(true);

    systemPrefers(true);
    document.documentElement.className = "";
    applyMobileTheme(document.documentElement);
    const dark = resolveMobileMode(FIRST_RUN_MODE, true);
    expect(document.documentElement.classList.contains(dark)).toBe(true);
    expect(light).not.toBe(dark);
  });

  // `main.tsx` calls this at module scope, so a throw here is a phone that
  // renders nothing at all rather than one that forgets its theme.
  it("still paints when the webview denies storage", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new Error("storage denied");
      },
      setItem: () => {},
      removeItem: () => {},
      clear: () => {},
    });
    systemPrefers(true);

    expect(() => applyMobileTheme(document.documentElement)).not.toThrow();
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(document.documentElement.style.colorScheme).toBe("dark");
  });

  it("paints the mode this phone settled on", () => {
    window.localStorage.setItem(MODE_KEY, "light");
    applyMobileTheme(document.documentElement);
    expect(document.documentElement.classList.contains("light")).toBe(true);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("paints, and moves, a mode and theme an older build stored", () => {
    window.localStorage.setItem(LEGACY_LOCAL_KEYS[MODE_KEY], "light");
    window.localStorage.setItem(LEGACY_LOCAL_KEYS[THEME_ID_KEY], "kanagawa");
    applyMobileTheme(document.documentElement);
    expect(document.documentElement.classList.contains("light")).toBe(true);
    expect(
      document.documentElement.style.getPropertyValue("--background"),
    ).not.toBe("");
    expect(window.localStorage.getItem(MODE_KEY)).toBe("light");
    expect(window.localStorage.getItem(THEME_ID_KEY)).toBe("kanagawa");
  });

  it("paints Catppuccin Mocha when nothing was ever picked", () => {
    systemPrefers(true);
    applyMobileTheme(document.documentElement);
    const style = document.documentElement.style;
    expect(style.getPropertyValue("--background")).toBe("#1e1e2e");
    expect(style.getPropertyValue("--foreground")).toBe("#cdd6f4");
  });

  it("keeps a picked Terax", () => {
    systemPrefers(true);
    window.localStorage.setItem(THEME_ID_KEY, "terax-default");
    applyMobileTheme(document.documentElement);
    expect(
      document.documentElement.style.getPropertyValue("--background"),
    ).toBe("");
  });

  it("paints the adopted theme, not the default, before React runs", () => {
    window.localStorage.setItem(THEME_ID_KEY, "kanagawa");
    applyMobileTheme(document.documentElement);
    const adopted =
      document.documentElement.style.getPropertyValue("--background");

    document.documentElement.className = "";
    document.documentElement.removeAttribute("style");
    window.localStorage.setItem(THEME_ID_KEY, "terax-default");
    applyMobileTheme(document.documentElement);

    expect(adopted).not.toBe("");
    expect(
      document.documentElement.style.getPropertyValue("--background"),
    ).not.toBe(adopted);
  });
});

/**
 * `mobile.html` paints the literal first frame, before a byte of the bundle
 * runs. Nothing imports it, so only reading and RUNNING it can catch a boot
 * paint that disagrees with `applyMobileTheme` — which is the whole defect:
 * one mode on the frame the person sees and another on every screen after.
 */
describe("the mobile.html boot paint", () => {
  const html = readFileSync(
    path.resolve(__dirname, "../../mobile.html"),
    "utf8",
  );
  const boot = html.match(/<script>([\s\S]*?)<\/script>/)?.[1];

  beforeEach(() => {
    fakeStorage();
    document.documentElement.className = "";
    document.documentElement.removeAttribute("style");
  });

  function bootPaint(): string {
    // The real thing, executed — not a description of it.
    new Function(boot as string)();
    const el = document.documentElement;
    return el.classList.contains("dark")
      ? "dark"
      : el.classList.contains("light")
        ? "light"
        : "";
  }

  it("is there at all, so a silent removal cannot pass", () => {
    expect(boot).toBeTruthy();
    expect(boot).toContain(`"${MODE_KEY}"`);
  });

  // iOS paints scrollbars, form controls and the rubber-band gutter from this
  // meta; pinned to one mode it disagrees with a page painted in the other.
  it("declares both modes to the webview", () => {
    expect(html).toContain('name="color-scheme" content="light dark"');
  });

  for (const stored of [null, "light", "dark"] as const) {
    for (const systemDark of [false, true]) {
      it(`agrees with applyMobileTheme: stored=${stored} systemDark=${systemDark}`, () => {
        if (stored) window.localStorage.setItem(MODE_KEY, stored);
        systemPrefers(systemDark);

        const painted = bootPaint();
        expect(painted).toBe(
          resolveMobileMode(stored ?? FIRST_RUN_MODE, systemDark),
        );
        expect(document.documentElement.style.backgroundColor).toBe(
          painted === "dark" ? "rgb(10, 10, 10)" : "rgb(255, 255, 255)",
        );
        // `paintStoredTheme` sets this for React's frame; the boot script owns
        // every frame before it, and the meta declares both modes, so leaving
        // it here hands the device appearance the native chrome.
        expect(document.documentElement.style.colorScheme).toBe(painted);
      });
    }
  }

  // The undecidable case must still PAINT: a webview with storage denied that
  // paints nothing shows the browser default white, which is the flash.
  for (const denied of ["localStorage", "matchMedia"] as const) {
    it(`paints a mode when ${denied} refuses`, () => {
      systemPrefers(false);
      if (denied === "localStorage") {
        vi.stubGlobal("localStorage", {
          getItem: () => {
            throw new Error("storage denied");
          },
          setItem: () => {},
          removeItem: () => {},
          clear: () => {},
        });
      } else {
        vi.stubGlobal("matchMedia", () => {
          throw new Error("matchMedia denied");
        });
      }

      const painted = bootPaint();
      expect(painted).not.toBe("");
      expect(document.documentElement.style.colorScheme).toBe(painted);
      expect(document.documentElement.style.backgroundColor).not.toBe("");
    });
  }
});
