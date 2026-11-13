// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  drawnWithWebgl,
  installTerminalHost,
  layOutCells,
  parsed,
} from "../terminalBoundary.test-support";
import { trackTerminalPointer } from "../lib/pointerSelection";
import { wordCellsAt } from "../lib/textLayer";
import {
  activeTouchSelection,
  EDGE_STEP_MS,
  touchSelectionFor,
  trackTerminalPress,
} from "../lib/touchSelection";
import { TerminalTouchSelection } from "./TerminalTouchSelection";

// A real xterm on a surface carrying the phone's real press handler and its
// mouse handler, and the real overlay: an iPad with a mouse or a trackpad.
// jsdom lays nothing out: the grid is put at the page's top left, 8 x 15 px
// a cell, and xterm's own mouse reports are read from the same box.

const ROW = 15;
const COL = 8;
/** A program that asked for the mouse, as Claude Code asks, on the normal screen. */
const MOUSE_ON = "\x1b[?1002h\x1b[?1006h";

beforeAll(() => {
  installTerminalHost();
  layOutCells({ width: 7.5, height: 15 });
});

const unbind: (() => void)[] = [];
const opened: Terminal[] = [];
afterEach(() => {
  vi.useRealTimers();
  act(() => activeTouchSelection()?.clear());
  cleanup();
  for (const u of unbind.splice(0)) u();
  for (const t of opened.splice(0)) t.dispose();
  document.body.replaceChildren();
});

async function mount(text: string, opts: { rows?: number } = {}) {
  const surface = document.createElement("div");
  document.body.append(surface);
  const term = new Terminal({
    cols: 20,
    rows: opts.rows ?? 4,
    scrollback: 100,
    letterSpacing: 1,
    allowProposedApi: true,
  });
  opened.push(term);
  term.open(surface);
  drawnWithWebgl(term, 2);
  const grid = term.element?.querySelector<HTMLElement>(".xterm-screen");
  if (!grid) throw new Error("no screen");
  grid.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      width: term.cols * COL,
      height: term.rows * ROW,
      right: term.cols * COL,
      bottom: term.rows * ROW,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
  const sent: string[] = [];
  term.onData((d) => sent.push(d));
  // Every press xterm itself heard on its element.
  const reached: MouseEvent[] = [];
  term.element?.addEventListener("mousedown", (e) => reached.push(e));
  unbind.push(
    trackTerminalPress(surface, {
      term: () => term,
      onEmptyHold: () => {},
      wordAt: wordCellsAt,
    }),
    trackTerminalPointer(surface, { term: () => term }),
  );
  render(<TerminalTouchSelection />);
  term.write(text);
  await parsed(term);
  return { term, surface, grid, sent, reached };
}

/** A cell boundary on the page: its left edge, in the middle of its row. */
const edge = (col: number, row: number) => ({
  x: col * COL + 1,
  y: row * ROW + ROW / 2,
});

function mouse(
  type: "mousedown" | "mousemove" | "mouseup",
  el: Element,
  at: { x: number; y: number },
  init: MouseEventInit = {},
): MouseEvent {
  const e = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    clientX: at.x,
    clientY: at.y,
    button: 0,
    buttons: type === "mouseup" ? 0 : 1,
    ...init,
  });
  act(() => {
    el.dispatchEvent(e);
  });
  return e;
}

const frame = () =>
  act(() => new Promise<void>((done) => requestAnimationFrame(() => done())));

/** A drag with the primary button from `from` to `to`, a frame between moves. */
async function drag(
  el: Element,
  from: { x: number; y: number },
  to: { x: number; y: number },
  steps = 3,
) {
  mouse("mousedown", el, from);
  for (let i = 1; i <= steps; i++) {
    mouse("mousemove", el, {
      x: from.x + ((to.x - from.x) * i) / steps,
      y: from.y + ((to.y - from.y) * i) / steps,
    });
    await frame();
  }
  mouse("mouseup", el, to);
}

const shown = (el: HTMLElement) => el.style.visibility === "visible";

describe("a mouse or trackpad in a phone terminal whose program took the mouse", () => {
  it("a drag selects the text under the pointer and sends the program nothing", async () => {
    const { term, grid, sent, reached } = await mount(
      `${MOUSE_ON}first row\r\nsecond row\r\nthird row`,
    );
    await drag(grid, edge(0, 0), edge(5, 1));
    expect(term.getSelection()).toBe("first row\nsecon");
    expect(activeTouchSelection()?.term).toBe(term);
    // Not a byte of the press, the motion or the release.
    expect(sent).toEqual([]);
    expect(reached).toEqual([]);
  });

  it("moves are taken once a frame, at the last place the pointer was", async () => {
    const { term, grid } = await mount(`${MOUSE_ON}first row\r\nsecond row`);
    mouse("mousedown", grid, edge(0, 0));
    mouse("mousemove", grid, edge(2, 0));
    mouse("mousemove", grid, edge(4, 0));
    mouse("mousemove", grid, edge(3, 1));
    expect(term.hasSelection()).toBe(false);
    await frame();
    expect(term.getSelection()).toBe("first row\nsec");
    mouse("mouseup", grid, edge(3, 1));
  });

  it("a program that asked for every motion (?1003h) hears none of a drag", async () => {
    const { term, grid, sent } = await mount(
      "\x1b[?1003h\x1b[?1006hfirst row\r\nsecond row",
    );
    await drag(grid, edge(0, 0), edge(3, 1));
    expect(term.getSelection()).toBe("first row\nsec");
    expect(sent).toEqual([]);
  });

  it("a click sends exactly its press and release, in order", async () => {
    const { grid, sent, reached } = await mount(`${MOUSE_ON}first row`);
    const at = { x: 3 * COL + COL / 2, y: ROW + ROW / 2 };
    mouse("mousedown", grid, at);
    // Held back until the button lifts: it may yet be a drag.
    expect(sent).toEqual([]);
    mouse("mousemove", grid, { x: at.x + 1, y: at.y });
    mouse("mouseup", grid, { x: at.x + 1, y: at.y });
    expect(sent.join("")).toBe("\x1b[<0;4;2M\x1b[<0;4;2m");
    expect(reached).toHaveLength(1);
    expect(activeTouchSelection()).toBeNull();
  });

  it("a click with a selection held ends it and is spent", async () => {
    const { term, grid, sent } = await mount(
      `${MOUSE_ON}first row\r\nsecond row`,
    );
    await drag(grid, edge(0, 0), edge(5, 0));
    expect(term.getSelection()).toBe("first");
    const at = { x: 12 * COL, y: 2 * ROW + 4 };
    const down = mouse("mousedown", grid, at);
    const up = mouse("mouseup", grid, at);
    expect(down.defaultPrevented).toBe(true);
    expect(up.defaultPrevented).toBe(true);
    expect(activeTouchSelection()).toBeNull();
    expect(term.hasSelection()).toBe(false);
    expect(sent).toEqual([]);
    // The next click is the program's again.
    mouse("mousedown", grid, at);
    mouse("mouseup", grid, at);
    expect(sent.join("")).toMatch(/^\x1b\[<0;\d+;3M\x1b\[<0;\d+;3m$/);
  });

  it("a second drag replaces the first selection", async () => {
    const { term, grid } = await mount(`${MOUSE_ON}first row\r\nsecond row`);
    await drag(grid, edge(0, 0), edge(5, 0));
    await drag(grid, edge(7, 1), edge(10, 1));
    expect(term.getSelection()).toBe("row");
  });

  it("hides the handles and the bar while the pointer drags; they show when it lifts", async () => {
    const { grid } = await mount(`${MOUSE_ON}first row\r\nsecond row`);
    mouse("mousedown", grid, edge(0, 0));
    mouse("mousemove", grid, edge(5, 1));
    await frame();
    await frame();
    const bar = screen.getByTestId("terminal-selection-bar");
    const handles = screen.getAllByTestId("terminal-selection-handle");
    expect(shown(bar)).toBe(false);
    expect(handles.map(shown)).toEqual([false, false]);
    expect(touchSelectionFor(activeTerm()).handleDragging).toBe(true);
    mouse("mouseup", grid, edge(5, 1));
    await frame();
    expect(shown(bar)).toBe(true);
    expect(handles.map(shown)).toEqual([true, true]);
    expect(touchSelectionFor(activeTerm()).handleDragging).toBe(false);
  });

  it("at the bottom edge the history scrolls under the pointer, one row a step", async () => {
    const lines = Array.from({ length: 30 }, (_, i) => `line ${i}`);
    const { term, grid, sent } = await mount(
      `${lines.join("\r\n")}${MOUSE_ON}`,
    );
    term.scrollLines(-10);
    const top = term.buffer.active.viewportY;
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      mouse("mousedown", grid, edge(0, 0));
      mouse("mousemove", grid, { x: 4 * COL, y: 4 * ROW - 2 });
      await frame();
      act(() => {
        vi.advanceTimersByTime(EDGE_STEP_MS * 5);
      });
      await frame();
      expect(term.buffer.active.viewportY).toBe(top + 5);
      mouse("mouseup", grid, { x: 4 * COL, y: 4 * ROW - 2 });
      act(() => {
        vi.advanceTimersByTime(EDGE_STEP_MS * 5);
      });
      expect(term.buffer.active.viewportY).toBe(top + 5);
    } finally {
      vi.useRealTimers();
    }
    expect(touchSelectionFor(term).range()).toEqual({
      start: { line: top, col: 0 },
      end: { line: top + 5 + 3, col: 4 },
    });
    expect(sent).toEqual([]);
  });

  it("a button let go outside the page ends the drag at the next move", async () => {
    const { term, grid } = await mount(`${MOUSE_ON}first row\r\nsecond row`);
    mouse("mousedown", grid, edge(0, 0));
    mouse("mousemove", grid, edge(5, 0));
    await frame();
    // No release reached the page; the next move has no button down.
    mouse("mousemove", grid, edge(8, 1), { buttons: 0 });
    expect(term.getSelection()).toBe("first");
    expect(touchSelectionFor(term).handleDragging).toBe(false);
  });

  it("the wheel still goes to the program", async () => {
    const { grid, sent } = await mount(`${MOUSE_ON}first row`);
    act(() => {
      grid.dispatchEvent(
        new WheelEvent("wheel", {
          bubbles: true,
          cancelable: true,
          clientX: 10,
          clientY: 10,
          deltaY: 100,
          deltaMode: 0,
        }),
      );
    });
    expect(sent.join("")).toMatch(/^(\x1b\[<65;2;1M)+$/);
  });

  it("another button still goes to the program", async () => {
    const { grid, sent } = await mount(`${MOUSE_ON}first row`);
    const at = { x: 3 * COL + 4, y: 4 };
    mouse("mousedown", grid, at, { button: 2, buttons: 2 });
    mouse("mouseup", grid, at, { button: 2, buttons: 0 });
    expect(sent.join("")).toBe("\x1b[<2;4;1M\x1b[<2;4;1m");
  });

  it("a finger's tap, with the mouse events iOS sends after it, is a click", async () => {
    const { surface, grid, sent } = await mount(`${MOUSE_ON}first row`);
    const at = { x: 3 * COL + 4, y: 4 };
    const finger = [{ clientX: at.x, clientY: at.y }];
    act(() => {
      surface.dispatchEvent(touchEvent("touchstart", finger, finger));
      grid.dispatchEvent(touchEvent("touchend", [], finger));
    });
    mouse("mousemove", grid, at, { buttons: 0 });
    mouse("mousedown", grid, at);
    mouse("mouseup", grid, at);
    expect(sent.join("")).toBe("\x1b[<0;4;1M\x1b[<0;4;1m");
    expect(activeTouchSelection()).toBeNull();
  });
});

describe("a mouse in a phone terminal whose program did not take it", () => {
  it("nothing of this runs: xterm's own press and selection stay as they are", async () => {
    const { grid, sent, reached } = await mount("first row\r\nsecond row");
    const down = mouse("mousedown", grid, edge(0, 0));
    mouse("mousemove", grid, edge(5, 1));
    await frame();
    mouse("mouseup", grid, edge(5, 1));
    expect(reached).toEqual([down]);
    expect(activeTouchSelection()).toBeNull();
    expect(sent).toEqual([]);
  });
});

function activeTerm(): Terminal {
  const s = activeTouchSelection();
  if (!s) throw new Error("nothing selected");
  return s.term;
}

function touchEvent(
  type: string,
  touches: { clientX: number; clientY: number }[],
  changed: { clientX: number; clientY: number }[],
): Event {
  const e = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(e, "touches", { value: touches });
  Object.defineProperty(e, "changedTouches", { value: changed });
  return e;
}
