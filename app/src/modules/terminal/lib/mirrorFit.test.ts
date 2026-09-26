// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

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

const said = vi.hoisted(() => ({ screens: [] as [number, number, number][] }));

vi.mock("./useTerminalSession", () => ({
  reportRemoteScreen: (leafId: number, cols: number, rows: number) => {
    said.screens.push([leafId, cols, rows]);
  },
}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: {
    getState: () => ({ terminalFontSize: 13, phoneTerminalFontSize: 13 }),
  },
}));

// jsdom ships none; the hook only needs it to exist.
class NoopResizeObserver {
  observe(): void {}
  disconnect(): void {}
  unobserve(): void {}
}
vi.stubGlobal("ResizeObserver", NoopResizeObserver);

// The first import transforms the settings graph; paid once here rather than
// inside whichever test happens to run first.
beforeAll(async () => {
  await import("./mirrorFit");
}, 60_000);

afterEach(() => {
  pool.term.options.fontSize = 14;
  said.screens.length = 0;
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

describe("useMirrorFit screen", () => {
  /**
   * The desktop resizes to this the moment the phone takes control, so it is
   * the phone's own screen at the reader's font — never the desktop's grid the
   * view happens to be drawing, which here is 80x24. Asserted against the
   * session call itself: a hook that measures a screen and tells nobody leaves
   * the phone taking control at the other device's size.
   */
  it("tells the session the grid this screen holds at the reader's font", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const ref = { current: view(400, 700) };
    renderHook(() => useMirrorFit(7, true, ref));
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });

    expect(said.screens[said.screens.length - 1]).toEqual([7, 51, 43]);
  });
});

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
