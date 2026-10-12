// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { type KeyNav, type Selection, stageKey, useStage } from "./useStage";

afterEach(cleanup);

/**
 * Three levels, laid out as Flow draws them: level 0 on the left. `base` and
 * `low` sit in level 0, `mid` in 1, `top` and `side` in 2; y grows downward.
 */
const spots = new Map([
  ["base", { x: 0, y: 0 }],
  ["low", { x: 0, y: 100 }],
  ["mid", { x: 300, y: 90 }],
  ["top", { x: 600, y: 0 }],
  ["side", { x: 600, y: 120 }],
]);
const nav: KeyNav = {
  levels: new Map([
    ["base", 0],
    ["low", 0],
    ["mid", 1],
    ["top", 2],
    ["side", 2],
  ]),
  where: (ids) => {
    const out = new Map<string, { x: number; y: number }>();
    for (const id of ids) {
      const p = spots.get(id);
      if (p) out.set(id, p);
    }
    return out;
  },
};
const none: Selection = { cursor: null, pinned: null, preview: null };
const at = (cursor: string): Selection => ({ ...none, cursor });

describe("stageKey", () => {
  it("starts the cursor at the top of the lowest level", () => {
    expect(stageKey("ArrowRight", none, nav)?.cursor).toBe("base");
  });

  it("goes right to what relies on this, left to what it relies on", () => {
    expect(stageKey("ArrowRight", at("low"), nav)?.cursor).toBe("mid");
    expect(stageKey("ArrowLeft", at("mid"), nav)?.cursor).toBe("low");
    // Right lands on the node nearest the cursor's own height.
    expect(stageKey("ArrowRight", at("mid"), nav)?.cursor).toBe("side");
  });

  it("stops at either end instead of wrapping", () => {
    expect(stageKey("ArrowLeft", at("base"), nav)?.cursor).toBe("base");
    expect(stageKey("ArrowRight", at("top"), nav)?.cursor).toBe("top");
  });

  it("goes down and up the level in screen order", () => {
    expect(stageKey("ArrowDown", at("base"), nav)?.cursor).toBe("low");
    expect(stageKey("ArrowUp", at("low"), nav)?.cursor).toBe("base");
    expect(stageKey("ArrowDown", at("low"), nav)?.cursor).toBe("low");
  });

  it("pins with Enter, then steps back with Esc: preview, then pin, then cursor", () => {
    const pinned = stageKey("Enter", at("mid"), nav);
    expect(pinned).toEqual({ cursor: "mid", pinned: "mid", preview: null });
    const previewing: Selection = {
      cursor: "mid",
      pinned: "mid",
      preview: { node: "mid", option: "a" },
    };
    const once = stageKey("Escape", previewing, nav);
    expect(once).toEqual({ cursor: "mid", pinned: "mid", preview: null });
    const twice = once && stageKey("Escape", once, nav);
    expect(twice).toEqual({ cursor: "mid", pinned: null, preview: null });
    const thrice = twice && stageKey("Escape", twice, nav);
    expect(thrice).toEqual(none);
  });

  it("leaves every other key to the page", () => {
    expect(stageKey("a", at("mid"), nav)).toBeNull();
    expect(stageKey("Tab", at("mid"), nav)).toBeNull();
  });

  // The code graph holds 22,000 nodes at one level; walking every level on
  // every key makes each press visibly slow.
  it("reads the levels once per picture, not once per key", () => {
    let walks = 0;
    class Counting extends Map<string, number> {
      override [Symbol.iterator]() {
        walks += 1;
        return super[Symbol.iterator]();
      }
    }
    const counted: KeyNav = {
      levels: new Counting(nav.levels),
      where: nav.where,
    };
    let sel = none;
    for (const k of ["ArrowRight", "ArrowDown", "ArrowRight", "ArrowLeft"])
      sel = stageKey(k, sel, counted) ?? sel;
    expect(sel.cursor).toBe("low");
    expect(walks).toBe(1);
  });
});

describe("useStage", () => {
  it("lights the whole chain until the reader asks for less", () => {
    const { result } = renderHook(() => useStage());
    expect(result.current.depth).toBe("all");
  });

  it("unpins on Esc from the graph and from the side panel alike", () => {
    const { result } = renderHook(() => useStage());
    act(() => result.current.pick("mid"));
    expect(result.current.pinned).toBe("mid");
    act(() => {
      expect(result.current.key("Escape", nav).handled).toBe(true);
    });
    expect(result.current.pinned).toBeNull();

    act(() => result.current.pick("top"));
    act(() => result.current.setPreview({ node: "top", option: "b" }));
    act(() => result.current.escape());
    expect(result.current.preview).toBeNull();
    expect(result.current.pinned).toBe("top");
    act(() => result.current.escape());
    expect(result.current.pinned).toBeNull();
  });

  it("reports where the cursor moved so the camera can follow, and drops the hover", () => {
    const { result } = renderHook(() => useStage());
    act(() => result.current.setHover("side"));
    let moved: string | null = null;
    act(() => {
      moved = result.current.key("ArrowRight", nav).moved;
    });
    expect(moved).toBe("base");
    expect(result.current.cursor).toBe("base");
    expect(result.current.hover).toBeNull();
  });

  // A pointer gesture away is "done": a cursor left behind would keep the
  // picture grey and its hover card on screen with no pointer near it.
  it("clears the cursor too when the panel closes or the background is clicked", () => {
    const { result } = renderHook(() => useStage());
    act(() => result.current.pick("mid"));
    act(() => result.current.unpin());
    expect(result.current.pinned).toBeNull();
    expect(result.current.cursor).toBeNull();

    act(() => result.current.pick("top"));
    act(() => result.current.pick(null));
    expect(result.current.pinned).toBeNull();
    expect(result.current.cursor).toBeNull();
  });

  it("takes two keys inside one frame from each other's result", () => {
    const { result } = renderHook(() => useStage());
    act(() => {
      result.current.key("ArrowRight", nav);
      result.current.key("ArrowRight", nav);
    });
    expect(result.current.cursor).toBe("mid");
  });
});
