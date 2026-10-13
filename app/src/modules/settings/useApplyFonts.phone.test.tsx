// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

/**
 * WebKit draws the system-body probe at the reader's iOS Text Size; jsdom
 * draws nothing. The engine is the boundary: the probe's computed size is
 * read from here, everything above it runs as shipped.
 */
const engine = vi.hoisted(() => ({ systemBodyPx: 17 }));

beforeAll(() => {
  const computed = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
    const style = computed(el, pseudo);
    if (!(el as Element).hasAttribute?.("data-system-text-probe")) return style;
    return new Proxy(style, {
      get: (target, key) =>
        key === "fontSize"
          ? `${engine.systemBodyPx}px`
          : Reflect.get(target, key),
    });
  });
  // jsdom has no ResizeObserver; nothing resizes in these tests.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  engine.systemBodyPx = 17;
});

const root = (name: string) =>
  document.documentElement.style.getPropertyValue(name);
const roles = () =>
  ["small", "body", "section", "panel", "page"].map((r) => root(`--fs-${r}`));

/** The real modules, loaded fresh for `build`: the build is read at load. */
async function load(build: "mobile" | "desktop" = "mobile") {
  vi.resetModules();
  vi.stubEnv("MODE", build === "mobile" ? "mobile" : "production");
  const { usePreferencesStore } = await import("./preferences");
  const { useApplyFonts } = await import("./useApplyFonts");
  return { usePreferencesStore, useApplyFonts };
}

// Card 17ff396b, "phone keep": the phone's text drew at 14 of a 12 base before
// one scale came in (measured on main's phone build), and keeps that look.
describe("the phone's text keeps the size it had", () => {
  it("draws its roles from a base 7/6 of the General size, the room around them unchanged", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    usePreferencesStore.setState({ fontSize: 12, surfaceFontSizes: {} });
    renderHook(() => useApplyFonts());
    expect(roles()).toEqual(["13px", "14px", "16px", "18px", "21px"]);
    // Spacing is rem against the root, which the phone left at 100%.
    expect(document.documentElement.style.fontSize).toBe("100%");
    const sheet =
      document.getElementById("hylla-surface-fonts")?.textContent ?? "";
    expect(sheet).toContain(
      '[data-font-surface="board"]{--fs-small:13px;--fs-body:14px;',
    );
  });

  it("the developer's 11 draws body text at 13 on the phone, as main drew 12.8", async () => {
    const { usePreferencesStore, useApplyFonts } = await load();
    usePreferencesStore.setState({ fontSize: 11, surfaceFontSizes: {} });
    renderHook(() => useApplyFonts());
    expect(root("--fs-body")).toBe("13px");
    act(() => usePreferencesStore.setState({ fontSize: 16 }));
    expect(root("--fs-body")).toBe("19px");
  });

  it("iOS Text Size still scales the phone's text on top", async () => {
    // A reader's Text Size one quarter up: WebKit draws the body at 21.25.
    engine.systemBodyPx = 21.25;
    const { usePreferencesStore, useApplyFonts } = await load();
    usePreferencesStore.setState({ fontSize: 12, surfaceFontSizes: {} });
    renderHook(() => useApplyFonts());
    // 12 × 1.25 × 7/6.
    expect(root("--fs-body")).toBe("18px");
    expect(document.documentElement.style.fontSize).toBe("125%");
  });

  it("the desktop draws body text at the General size exactly", async () => {
    const { usePreferencesStore, useApplyFonts } = await load("desktop");
    usePreferencesStore.setState({ fontSize: 12, surfaceFontSizes: {} });
    renderHook(() => useApplyFonts());
    expect(root("--fs-body")).toBe("12px");
  });
});
