// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  drawnWithWebgl,
  installTerminalHost,
  layOutCells,
  parsed,
} from "../terminalBoundary.test-support";
import { selectedText, wordCellsAt } from "../lib/textLayer";
import {
  activeTouchSelection,
  EDGE_STEP_MS,
  LONG_PRESS_MS,
  touchSelectionFor,
  trackTerminalPress,
} from "../lib/touchSelection";
import { trackTouchScroll } from "../lib/touchScroll";
import {
  END_HANDLE_NAME,
  START_HANDLE_NAME,
  TerminalTouchSelection,
} from "./TerminalTouchSelection";

// A real xterm on a surface carrying the phone's real press and scroll
// handlers, and the real overlay. jsdom lays nothing out: the grid is put at
// the page's top left, 8 x 15 px a cell.

const ROW = 15;
const COL = 8;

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
  Reflect.deleteProperty(navigator, "clipboard");
});

/** The phone's surface over a grid; `sent` is everything the program got. */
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
  const emptyHold = vi.fn();
  unbind.push(
    trackTouchScroll(surface, {
      term: () => term,
      rowHeight: () => ROW,
    }),
    trackTerminalPress(surface, {
      term: () => term,
      onEmptyHold: emptyHold,
      wordAt: wordCellsAt,
    }),
  );
  render(<TerminalTouchSelection />);
  term.write(text);
  await parsed(term);
  return { term, surface, sent, emptyHold };
}

const mid = (col: number, row: number) => ({
  clientX: col * COL + COL / 2,
  clientY: row * ROW + ROW / 2,
});

function touch(
  el: Element,
  type: "touchStart" | "touchMove" | "touchEnd",
  at: { clientX: number; clientY: number } | null,
): boolean {
  const finger = at ? [at] : [];
  return fireEvent[type](el, {
    touches: type === "touchEnd" ? [] : finger,
    changedTouches: finger,
  });
}

/** A finger held still on (col, row) past a long-press, then lifted. */
function hold(el: Element, col: number, row: number): boolean {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    touch(el, "touchStart", mid(col, row));
    act(() => {
      vi.advanceTimersByTime(LONG_PRESS_MS);
    });
    return touch(el, "touchEnd", mid(col, row));
  } finally {
    vi.useRealTimers();
  }
}

const handle = (name: string) => screen.getByRole("button", { name });
const frame = () =>
  act(() => new Promise<void>((done) => requestAnimationFrame(() => done())));

/** Drags the handle named `name` from its knob to (x, y) of the page. */
async function dragHandle(name: string, x: number, y: number) {
  const el = handle(name);
  const ends = activeTouchSelection()?.range();
  if (!ends) throw new Error("nothing selected");
  const end = name === START_HANDLE_NAME ? ends.start : ends.end;
  // The finger lands on the knob's row, so it moves the end by as much.
  const from = {
    clientX: end.col * COL,
    clientY: ROW / 2 + (end.line - 0) * ROW,
  };
  const start = touch(el, "touchStart", from);
  const move = touch(el, "touchMove", { clientX: x, clientY: y });
  await frame();
  const lift = touch(el, "touchEnd", { clientX: x, clientY: y });
  return { start, move, lift };
}

describe("the app's own touch selection in a phone terminal", () => {
  it("a hold on a word selects it, with two named handles and the bar", async () => {
    const { term, surface } = await mount("hello world");
    const lift = hold(surface, 7, 0);
    // The lift is the press's: no click, no keyboard.
    expect(lift).toBe(false);
    expect(term.getSelection()).toBe("world");
    expect(handle(START_HANDLE_NAME)).toBeTruthy();
    expect(handle(END_HANDLE_NAME)).toBeTruthy();
    const bar = screen.getByRole("toolbar", { name: "Edit" });
    expect(
      Array.from(bar.querySelectorAll("button")).map((b) => b.textContent),
    ).toEqual(["Copy", "Select all"]);
  });

  it("a hold on empty space offers Paste and selects nothing", async () => {
    const { term, surface, emptyHold } = await mount("hello");
    hold(surface, 15, 2);
    expect(emptyHold).toHaveBeenCalledTimes(1);
    expect(term.hasSelection()).toBe(false);
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
  });

  it("dragging a handle widens it and sends the program nothing, mouse on", async () => {
    const { term, surface, sent } = await mount(
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[Hfirst row\r\nsecond row\r\nthird row",
    );
    hold(surface, 1, 0);
    expect(term.getSelection()).toBe("first");
    sent.length = 0;
    const drag = await dragHandle(END_HANDLE_NAME, 5 * COL, 2 * ROW + ROW / 2);
    // Nothing of the drag scrolled the page, or reached the terminal.
    expect(drag).toEqual({ start: false, move: false, lift: false });
    expect(term.getSelection()).toBe("first row\nsecond row\nthird");
    expect(sent).toEqual([]);
    // Control: the same drag on the grid itself is the program's scroll.
    touch(surface, "touchStart", mid(10, 0));
    touch(surface, "touchMove", { clientX: 84, clientY: 3 * ROW });
    touch(surface, "touchEnd", { clientX: 84, clientY: 3 * ROW });
    expect(sent.join("")).toMatch(/\x1b\[<6[45];/);
    // And the selection stays through it: xterm drops its copy on what it
    // counts as input, and it is drawn again before the next frame.
    expect(selectedText(term)).toBe("first row\nsecond row\nthird");
    await Promise.resolve();
    expect(term.getSelection()).toBe("first row\nsecond row\nthird");
  });

  it("a handle dragged past the other swaps their names", async () => {
    const { term, surface } = await mount("hello world\r\nsecond line");
    hold(surface, 8, 1); // "line"
    await dragHandle(END_HANDLE_NAME, 6 * COL, ROW / 2);
    expect(term.getSelection()).toBe("world\nsecond ");
    await frame();
    // The handle under the finger is the start now.
    const names = screen
      .getAllByTestId("terminal-selection-handle")
      .map((h) => h.getAttribute("aria-label"));
    expect(names.sort()).toEqual([END_HANDLE_NAME, START_HANDLE_NAME].sort());
  });

  it("a handle at the bottom edge scrolls the history, one row a step", async () => {
    const lines = Array.from({ length: 30 }, (_, i) => `line ${i}`);
    const { term, surface } = await mount(lines.join("\r\n"));
    term.scrollLines(-10);
    const top = term.buffer.active.viewportY;
    hold(surface, 0, 0);
    const el = handle(END_HANDLE_NAME);
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      touch(el, "touchStart", { clientX: 4 * COL, clientY: ROW / 2 });
      touch(el, "touchMove", { clientX: 4 * COL, clientY: 4 * ROW - 2 });
      await frame();
      act(() => {
        vi.advanceTimersByTime(EDGE_STEP_MS * 5);
      });
      await frame();
      // Five steps, five rows: never a jump.
      expect(term.buffer.active.viewportY).toBe(top + 5);
      touch(el, "touchEnd", { clientX: 4 * COL, clientY: 4 * ROW - 2 });
      act(() => {
        vi.advanceTimersByTime(EDGE_STEP_MS * 5);
      });
      expect(term.buffer.active.viewportY).toBe(top + 5);
    } finally {
      vi.useRealTimers();
    }
    // It widened with the scroll, down to the row under the finger.
    expect(touchSelectionFor(term).range()?.end.line).toBe(top + 5 + 3);
  });

  it("does not scroll the other screen, which has no history", async () => {
    const { term, surface, sent } = await mount(
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[Hword here",
    );
    hold(surface, 0, 0);
    sent.length = 0;
    const el = handle(END_HANDLE_NAME);
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      touch(el, "touchStart", { clientX: 4 * COL, clientY: ROW / 2 });
      touch(el, "touchMove", { clientX: 4 * COL, clientY: 4 * ROW - 2 });
      await frame();
      act(() => {
        vi.advanceTimersByTime(EDGE_STEP_MS * 5);
      });
      touch(el, "touchEnd", { clientX: 4 * COL, clientY: 4 * ROW - 2 });
    } finally {
      vi.useRealTimers();
    }
    expect(sent).toEqual([]);
    expect(term.buffer.active.viewportY).toBe(0);
    // It still widened to the row under the finger.
    expect(touchSelectionFor(term).range()?.end.line).toBe(3);
  });

  it("a tap elsewhere ends it, and reaches neither the program nor a click", async () => {
    const { term, surface, sent } = await mount(
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[Hhello world",
    );
    hold(surface, 0, 0);
    sent.length = 0;
    touch(surface, "touchStart", mid(10, 2));
    const lift = touch(surface, "touchEnd", mid(10, 2));
    expect(lift).toBe(false);
    expect(activeTouchSelection()).toBeNull();
    expect(term.hasSelection()).toBe(false);
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
    expect(sent).toEqual([]);
  });

  it("a finger scrolling outside the handles scrolls and keeps it", async () => {
    const lines = Array.from({ length: 30 }, (_, i) => `line ${i}`);
    const { term, surface } = await mount(lines.join("\r\n"));
    hold(surface, 0, 3);
    const was = term.getSelection();
    const top = term.buffer.active.viewportY;
    touch(surface, "touchStart", mid(10, 0));
    touch(surface, "touchMove", { clientX: 84, clientY: 3 * ROW });
    touch(surface, "touchEnd", { clientX: 84, clientY: 3 * ROW });
    expect(term.buffer.active.viewportY).toBeLessThan(top);
    expect(activeTouchSelection()?.term).toBe(term);
    expect(term.getSelection()).toBe(was);
  });

  it("Copy writes the selection once and ends it", async () => {
    const writeText = vi.fn(async (_t: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    const { term, surface } = await mount("hello world\r\nnext");
    hold(surface, 0, 0);
    await dragHandle(END_HANDLE_NAME, 2 * COL, ROW + ROW / 2);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(writeText.mock.calls).toEqual([["hello world\nne"]]);
    expect(activeTouchSelection()).toBeNull();
    expect(term.hasSelection()).toBe(false);
  });

  it("Select all holds the whole screen", async () => {
    const { term, surface } = await mount("one\r\ntwo");
    hold(surface, 0, 0);
    fireEvent.click(screen.getByRole("button", { name: "Select all" }));
    expect(term.getSelection()).toContain("one\ntwo");
    expect(activeTouchSelection()?.term).toBe(term);
  });

  it("arrow keys move a focused handle by a cell", async () => {
    const { term, surface } = await mount("hello world");
    hold(surface, 0, 0);
    const end = handle(END_HANDLE_NAME);
    end.focus();
    fireEvent.keyDown(end, { key: "ArrowRight" });
    expect(term.getSelection()).toBe("hello ");
    fireEvent.keyDown(end, { key: "ArrowLeft" });
    fireEvent.keyDown(end, { key: "ArrowLeft" });
    expect(term.getSelection()).toBe("hell");
  });

  it("Escape, with nothing in the terminal focused, ends it", async () => {
    const { surface } = await mount("hello world");
    hold(surface, 0, 0);
    const key = fireEvent.keyDown(document.body, { key: "Escape" });
    expect(key).toBe(false);
    expect(activeTouchSelection()).toBeNull();
  });

  it("a hardware Cmd+C, nothing focused, copies it and keeps it", async () => {
    const writeText = vi.fn(async (_t: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    const { surface } = await mount("hello world");
    hold(surface, 7, 0);
    const key = fireEvent.keyDown(document.body, {
      key: "c",
      code: "KeyC",
      metaKey: true,
    });
    expect(key).toBe(false);
    expect(writeText.mock.calls).toEqual([["world"]]);
    expect(activeTouchSelection()).not.toBeNull();
  });
});
