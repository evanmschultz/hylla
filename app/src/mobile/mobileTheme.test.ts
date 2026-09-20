// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { applyMobileTheme, resolveMobileMode } from "./mobileTheme";

const MODE_KEY = "terax-ui-theme-shadow";
const THEME_ID_KEY = "terax-ui-theme-id-shadow";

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

  it("paints dark on a phone that has settled on nothing", () => {
    applyMobileTheme(document.documentElement);
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("paints the mode this phone settled on", () => {
    window.localStorage.setItem(MODE_KEY, "light");
    applyMobileTheme(document.documentElement);
    expect(document.documentElement.classList.contains("light")).toBe(true);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("paints the adopted theme, not the default, before React runs", () => {
    window.localStorage.setItem(THEME_ID_KEY, "kanagawa");
    applyMobileTheme(document.documentElement);
    const adopted = document.documentElement.style.getPropertyValue(
      "--background",
    );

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
