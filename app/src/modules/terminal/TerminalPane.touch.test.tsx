// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteTarget } from "./lib/remote-bridge";

const ROW = 20;

const world = vi.hoisted(() => ({
  phone: false,
  scrolled: [] as number[],
  fits: [] as { active: boolean; view: HTMLElement | null; kind?: string }[],
}));

vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    resolvedMode: "light",
    effectiveThemeId: "t",
    customThemes: [],
  }),
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => world.phone,
}));
vi.mock("./block/BlockOverlay", () => ({ BlockOverlay: () => null }));
vi.mock("./block/BlockWatermark", () => ({ BlockWatermark: () => null }));
vi.mock("./TerminalOwnerCursor", () => ({
  LeafOwnerCursor: () => null,
  TerminalOwnerCursor: () => null,
}));
vi.mock("./lib/mirrorFit", () => ({
  ROW_CUT_VAR: "--mirror-row-cut",
  HELD_GRID_HEIGHT: "max(100%, var(--phone-rest-height, 0px))",
  useMirrorFit: (
    _leaf: number,
    active: boolean,
    ref: { current: HTMLElement | null },
    kind?: string,
  ) => {
    world.fits.push({ active, view: ref.current, kind });
  },
  drawnRowHeight: () => 20,
}));
vi.mock("./lib/rendererPool", () => ({
  getLiveSlotForLeaf: () => ({
    term: {
      rows: 25,
      buffer: { active: { type: "normal" } },
      scrollLines: (n: number) => world.scrolled.push(n),
      options: {},
      onScroll: () => ({ dispose: () => {} }),
      onResize: () => ({ dispose: () => {} }),
    },
  }),
}));
vi.mock("./lib/useTerminalSession", () => ({
  leafReplayCut: () => false,
  subscribeReplayCut: () => () => {},
  focusLeafInput: () => {},
  submitToLeaf: () => {},
  useTerminalSession: () => ({
    applyTheme: () => {},
    write: () => {},
    focus: () => {},
    getBuffer: () => null,
    getSelection: () => null,
    blockMode: "raw",
  }),
}));

const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

/** One finger down, dragged five rows down the screen, and lifted. */
function dragDown(el: Element) {
  fireEvent.touchStart(el, finger(100));
  fireEvent.touchMove(el, finger(150));
  fireEvent.touchMove(el, finger(100 + 5 * ROW));
  fireEvent.touchEnd(el, { touches: [] });
}

async function pane(remote?: RemoteTarget) {
  const { TerminalPane } = await import("./TerminalPane");
  const { container } = render(
    <TerminalPane leafId={1} visible remote={remote} />,
  );
  return container;
}

/** The element a plain pane draws its grid in: the wrapper's first child. */
function grid(root: HTMLElement): Element {
  const el = root.firstElementChild?.firstElementChild;
  if (!el) throw new Error("the pane drew no grid element");
  return el;
}

afterEach(() => {
  cleanup();
  world.phone = false;
  world.scrolled.length = 0;
  world.fits.length = 0;
});

/**
 * DL-458 on the phone's own terminal. Its grid was drawn straight into the
 * pane, which nothing scrolled: with the keyboard up the grid ran on under the
 * keys, and the prompt with it. Measured on a simulator: the pane 346 px tall,
 * the grid 500, its last rows cut off at the key bar.
 */
describe("TerminalPane on the phone, keyboard up", () => {
  it("the phone's own terminal draws its grid in a view that slides", async () => {
    world.phone = true;
    const root = await pane();
    const view = root.querySelector<HTMLElement>("[data-phone-scroll]");
    expect(view).not.toBeNull();
    const box = view?.firstElementChild as HTMLElement | null;
    // The grid's box keeps the height the view has with nothing over it, so
    // the keyboard resizes no program; the view slides over it instead.
    expect(box?.style.height).toBe("max(100%, var(--phone-rest-height, 0px))");
    // Rendered once with the view mounted, the slide is bound to it.
    const last = world.fits[world.fits.length - 1];
    expect(last).toMatchObject({ active: true, kind: "own" });
  });

  it("a mirrored terminal's grid box is held the same way", async () => {
    world.phone = true;
    const root = await pane({
      sessionId: 7,
      connection: { state: "attached", on: () => () => {} },
    } as unknown as RemoteTarget);
    const view = root.querySelector<HTMLElement>("[data-phone-scroll]");
    expect(view?.hasAttribute("data-mirror-scroll")).toBe(true);
    const box = view?.firstElementChild as HTMLElement | null;
    expect(box?.style.height).toBe("max(100%, var(--phone-rest-height, 0px))");
    expect(world.fits[world.fits.length - 1]).toMatchObject({
      active: true,
      kind: "mirror",
    });
  });

  // A desktop window keeps its fit to its box: its keyboard covers nothing.
  it("the desktop's own terminal has no sliding view", async () => {
    const root = await pane();
    expect(root.querySelector("[data-phone-scroll]")).toBeNull();
    expect(world.fits.every((f) => !f.active)).toBe(true);
  });
});

/**
 * xterm binds no touch event, so the drag reaches the terminal's history only
 * because this pane binds it. The gesture's own tests pass with the binding
 * gone; these are the ones that do not.
 */
describe("TerminalPane touch scrolling", () => {
  it("a drag on a mirrored pane scrolls the terminal's history", async () => {
    // A connection that cannot outlive its link: it has no stream to report.
    const root = await pane({
      sessionId: 7,
      connection: { state: "attached", on: () => () => {} },
    } as unknown as RemoteTarget);
    const scroller = root.querySelector("[data-mirror-scroll]");
    expect(scroller).not.toBeNull();
    // A pane already at its top, as a browser holds it: it cannot go further,
    // so the drag is the history's.
    Object.defineProperty(scroller, "scrollTop", { get: () => 0, set() {} });

    dragDown(scroller as Element);

    expect(world.scrolled.reduce((a, b) => a + b, 0)).toBe(-5);
  }, 60_000);

  /**
   * The pane's scroll height reaches far past the grid's last row, and a
   * drag up from the prompt was spent on that empty space: the screen went
   * blank and the history never came forward. The pane hands the drag the
   * grid's own extent, so the drag stops at the last row.
   */
  it("a drag up on a mirrored pane stops at the grid's last row and moves the history", async () => {
    const root = await pane({
      sessionId: 7,
      connection: { state: "attached", on: () => () => {} },
    } as unknown as RemoteTarget);
    const scroller = root.querySelector("[data-mirror-scroll]") as HTMLElement;
    // 25 rows of 20 px in a 300 px view: the last row is 200 px down, and the
    // pane itself scrolls on to 880.
    let top = 200;
    Object.defineProperty(scroller, "clientHeight", { get: () => 300 });
    Object.defineProperty(scroller, "scrollTop", {
      get: () => top,
      set: (v: number) => {
        top = Math.max(0, Math.min(880, v));
      },
    });

    // One finger down, dragged five rows UP the screen, and lifted.
    fireEvent.touchStart(scroller, finger(300));
    fireEvent.touchMove(scroller, finger(250));
    fireEvent.touchMove(scroller, finger(300 - 5 * ROW));
    fireEvent.touchEnd(scroller, { touches: [] });

    expect(top).toBe(200);
    expect(world.scrolled.reduce((a, b) => a + b, 0)).toBe(5);
  });

  it("a drag on the phone's own terminal scrolls its history", async () => {
    world.phone = true;
    const root = await pane();
    const surface = grid(root);
    // The view at its top, as a browser holds it: the drag is the history's.
    Object.defineProperty(surface, "scrollTop", { get: () => 0, set() {} });

    dragDown(surface);

    expect(world.scrolled.reduce((a, b) => a + b, 0)).toBe(-5);
  });

  // A desktop window has a wheel; a touch there is left to the browser.
  it("the desktop's own terminal binds no drag", async () => {
    const root = await pane();

    dragDown(grid(root));

    expect(world.scrolled).toEqual([]);
  });
});
