// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const pool = vi.hoisted(() => {
  const term = {
    cols: 80,
    rows: 24,
    options: { fontSize: 14 } as { fontSize: number },
    buffer: { active: { cursorX: 0, cursorY: 0 } },
    onCursorMove: () => ({ dispose: () => {} }),
    onResize: () => ({ dispose: () => {} }),
    _core: {
      _renderService: {
        dimensions: { css: { cell: { width: 8.4, height: 17.5 } } },
      },
    },
  };
  return { term };
});

vi.mock("./rendererPool", () => ({
  getLiveSlotForLeaf: () => ({ term: pool.term }),
}));

// jsdom ships none; the hook only needs it to exist.
class NoopResizeObserver {
  observe(): void {}
  disconnect(): void {}
  unobserve(): void {}
}
vi.stubGlobal("ResizeObserver", NoopResizeObserver);

afterEach(() => {
  pool.term.options.fontSize = 14;
});

const two = (gap: number) => [
  { clientX: 0, clientY: 0 },
  { clientX: gap, clientY: 0 },
];

/** jsdom lays nothing out, so the view reports its box itself. */
function view(width: number, height: number): HTMLDivElement {
  const el = document.createElement("div");
  Object.defineProperty(el, "clientWidth", { value: width });
  Object.defineProperty(el, "clientHeight", { value: height });
  document.body.append(el);
  return el;
}

async function mount() {
  const { useMirrorFit } = await import("./mirrorFit");
  const el = view(390, 700);
  const ref = { current: el };
  renderHook(() => useMirrorFit(1, true, ref));
  await act(async () => {
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  });
  return el;
}

describe("useMirrorFit pinch", () => {
  it("magnifies while the fingers are down and fits again on release", async () => {
    const el = await mount();
    const fitted = pool.term.options.fontSize;
    expect(fitted).toBeGreaterThan(0);

    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(200) });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBeGreaterThan(fitted);

    fireEvent.touchEnd(el, { touches: [] });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBe(fitted);
  });

  // The mirror re-measures its font from the scale, so pinching IN shows more
  // rows. That is why its floor is below 1 while the magnifier's is not.
  it("pinches out to show more of the desktop's grid", async () => {
    const el = await mount();
    const fitted = pool.term.options.fontSize;

    fireEvent.touchStart(el, { touches: two(200) });
    fireEvent.touchMove(el, { touches: two(100) });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBeLessThan(fitted);
  });
});
