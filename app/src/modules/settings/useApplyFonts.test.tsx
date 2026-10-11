// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { APP_TEXT_DESIGN_PX } from "./fontSettings";
import { PHONE_TEXT_SIZE_MAX_DEFAULT } from "./phoneTextSizeMax";
import { usePreferencesStore } from "./preferences";
import { DEFAULT_PREFERENCES } from "./store";
import { useApplyFonts } from "./useApplyFonts";

/**
 * jsdom resolves no system font, so the iOS body size the probe would be
 * drawn at is the one thing stood in for: what WebKit reports for an element
 * set to `font: -apple-system-body`, and the resize WebKit gives that element
 * when the reader changes Text Size.
 */
let systemBodyPx = "17px";
const observed = new Set<() => void>();

beforeEach(() => {
  systemBodyPx = "17px";
  observed.clear();
  const real = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
    const style = real(el, pseudo);
    if (!(el as HTMLElement).hasAttribute("data-system-text-probe")) {
      return style;
    }
    return { ...style, fontSize: systemBodyPx } as CSSStyleDeclaration;
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private readonly cb: () => void;
      constructor(cb: () => void) {
        this.cb = cb;
      }
      observe() {
        observed.add(this.cb);
      }
      unobserve() {}
      disconnect() {
        observed.delete(this.cb);
      }
    },
  );
  // The size the app's text is written at, so the root is the browser's own.
  usePreferencesStore.setState({
    fontSize: APP_TEXT_DESIGN_PX,
    phoneTextSizeMax: PHONE_TEXT_SIZE_MAX_DEFAULT,
  });
  document.documentElement.style.fontSize = "";
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const rootSize = () =>
  Number.parseFloat(document.documentElement.style.fontSize);

describe("on the phone, the app's text follows the iOS text size", () => {
  beforeEach(() => vi.stubEnv("MODE", "mobile"));

  it("at the default iOS size, text draws at its design size", () => {
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo(100);
  });

  it("a larger iOS size grows every rem by the same ratio", () => {
    // Extra Large: body text at 19 pt.
    systemBodyPx = "19px";
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((19 / 17) * 100);
  });

  it("at extra-extra-extra-large, text follows all the way", () => {
    systemBodyPx = "23px";
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((23 / 17) * 100);
  });

  it("above extra-extra-extra-large, text stays at it", () => {
    // The largest accessibility size: body text at 53 pt.
    systemBodyPx = "53px";
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((23 / 17) * 100);
  });

  it("the declared largest size is the cap, not a fixed one", () => {
    systemBodyPx = "53px";
    usePreferencesStore.setState({
      phoneTextSizeMax: "accessibility-extra-extra-extra-large",
    });
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((53 / 17) * 100);
  });

  it("changing the declared size moves text with no relaunch", () => {
    systemBodyPx = "53px";
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((23 / 17) * 100);
    act(() => {
      usePreferencesStore.setState({
        phoneTextSizeMax: "accessibility-medium",
      });
    });
    expect(rootSize()).toBeCloseTo((28 / 17) * 100);
  });

  it("the app's own General size still applies on top", () => {
    systemBodyPx = "21px";
    usePreferencesStore.setState({ fontSize: 21 });
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((21 / 17) * (21 / 12) * 100);
  });

  it("the General size applies on top of the capped size too", () => {
    systemBodyPx = "53px";
    usePreferencesStore.setState({ fontSize: 21 });
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo((23 / 17) * (21 / 12) * 100);
  });

  it("a change made while the app is open is followed, with no relaunch", () => {
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo(100);
    systemBodyPx = "23px";
    act(() => {
      for (const cb of observed) cb();
    });
    expect(rootSize()).toBeCloseTo((23 / 17) * 100);
  });

  it("leaves no probe behind when it goes", () => {
    const { unmount } = renderHook(() => useApplyFonts());
    unmount();
    expect(document.querySelector("[data-system-text-probe]")).toBeNull();
    expect(observed.size).toBe(0);
  });
});

describe("on the desktop, nothing changes", () => {
  it("adds no probe and keeps the General size alone", () => {
    systemBodyPx = "53px";
    renderHook(() => useApplyFonts());
    expect(document.querySelector("[data-system-text-probe]")).toBeNull();
    expect(rootSize()).toBeCloseTo(100);
  });

  it("the phone's largest text size never moves desktop text", () => {
    usePreferencesStore.setState({ phoneTextSizeMax: "extra-small" });
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBeCloseTo(100);
  });

  it("at the shipped General size the root is the browser's own and the app's text draws 12 px", () => {
    usePreferencesStore.setState({ fontSize: DEFAULT_PREFERENCES.fontSize });
    renderHook(() => useApplyFonts());
    expect(rootSize()).toBe(100);
    // `text-xs` is 0.75rem: at the default it draws 12 px, as the terminal does.
    expect(((rootSize() / 100) * 16 * 0.75).toFixed(4)).toBe("12.0000");
  });

  it("at 14 the app's text draws 14 px, as the terminal does", () => {
    usePreferencesStore.setState({ fontSize: 14 });
    renderHook(() => useApplyFonts());
    expect(((rootSize() / 100) * 16 * 0.75).toFixed(4)).toBe("14.0000");
  });
});
