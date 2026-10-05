// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SCREEN_EDGE_GAP, useFittedAlign } from "./screen-edge";

/** Frames the hook asked for, run only when the test says a frame passed. */
let frames: FrameRequestCallback[] = [];
/** The id of the frame asked for last. */
let asked = 0;

function nextFrame(): void {
  const due = frames;
  frames = [];
  act(() => {
    for (const run of due) run(performance.now());
  });
}

/** A button the menu's id names, standing where `across` says. */
function button(across: { left: number; right: number }) {
  const el = document.createElement("button");
  el.setAttribute("aria-controls", "menu");
  el.getBoundingClientRect = () =>
    ({
      left: across.left,
      right: across.right,
      x: across.left,
      width: across.right - across.left,
      top: 0,
      bottom: 44,
      y: 0,
      height: 44,
    }) as DOMRect;
  document.body.append(el);
  return el;
}

function menu(width: number): HTMLElement {
  const el = document.createElement("div");
  el.id = "menu";
  Object.defineProperty(el, "offsetWidth", { get: () => width });
  document.body.append(el);
  return el;
}

beforeEach(() => {
  frames = [];
  asked = 0;
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    frames.push(fn);
    asked += 1;
    return asked;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  vi.stubGlobal("visualViewport", {
    width: 375,
    offsetLeft: 0,
  } as VisualViewport);
});

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("a menu whose button moves while it is open", () => {
  it("opens again from the edge that fits where the button now stands", () => {
    // Card actions at the right of Back's row while typing, then on its own
    // row at the left once the keyboard goes.
    const across = { left: 300, right: 344 };
    button(across);
    const content = menu(224);
    const { result } = renderHook(() =>
      useFittedAlign(content, "end", "bottom", SCREEN_EDGE_GAP),
    );
    expect(result.current.align).toBe("end");

    across.left = 33;
    across.right = 161;
    nextFrame();
    expect(result.current.align).toBe("start");
  });

  it("chooses again when the screen narrows under it", () => {
    // From its left edge the menu ends at 324: inside 375, past 320's margin.
    button({ left: 100, right: 160 });
    const content = menu(224);
    const { result } = renderHook(() =>
      useFittedAlign(content, "start", "bottom", SCREEN_EDGE_GAP),
    );
    expect(result.current.align).toBe("start");

    vi.stubGlobal("visualViewport", {
      width: 320,
      offsetLeft: 0,
    } as VisualViewport);
    nextFrame();
    expect(result.current.align).toBe("center");
  });

  it("keeps its alignment while it closes", () => {
    // Radix takes the menu's id off its button as it closes; the menu is
    // still drawn, fading out, and must not jump to the edge asked for.
    const el = button({ left: 33, right: 161 });
    const content = menu(224);
    const { result } = renderHook(() =>
      useFittedAlign(content, "end", "bottom", SCREEN_EDGE_GAP),
    );
    expect(result.current.align).toBe("start");

    el.removeAttribute("aria-controls");
    nextFrame();
    expect(result.current.align).toBe("start");
  });

  it("stops watching once the menu closes", () => {
    button({ left: 300, right: 344 });
    const content = menu(224);
    const { unmount } = renderHook(() =>
      useFittedAlign(content, "end", "bottom", SCREEN_EDGE_GAP),
    );
    nextFrame();
    const cancel = vi.fn();
    vi.stubGlobal("cancelAnimationFrame", cancel);
    unmount();
    expect(cancel).toHaveBeenCalledWith(asked);
  });
});
