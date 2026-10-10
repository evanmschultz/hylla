// @vitest-environment jsdom

import { createEvent, fireEvent } from "@testing-library/dom";
import type { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";
import { scrollHistory, takeRows, trackTouchScroll } from "./touchScroll";

const ROW = 20;

/** A terminal as far as scrolling reads it. */
function fakeTerm(type: "normal" | "alternate") {
  const element = document.createElement("div");
  const screen = document.createElement("div");
  screen.className = "xterm-screen";
  screen.getBoundingClientRect = () =>
    ({ left: 0, top: 100, right: 378, bottom: 600 }) as DOMRect;
  element.append(screen);
  document.body.append(element);
  const wheels: { deltaY: number; deltaMode: number; x: number; y: number }[] =
    [];
  element.addEventListener("wheel", (e) =>
    wheels.push({
      deltaY: e.deltaY,
      deltaMode: e.deltaMode,
      x: e.clientX,
      y: e.clientY,
    }),
  );
  const scrolled: number[] = [];
  const term = {
    rows: 25,
    element,
    buffer: { active: { type } },
    scrollLines: (n: number) => scrolled.push(n),
  } as unknown as Terminal;
  return { term, wheels, scrolled };
}

/** A pane that scrolls as a browser's does: clamped to what it holds. */
function pane(reach: number, at: number) {
  const box = { top: at, left: 0 };
  const el = document.createElement("div");
  Object.defineProperty(el, "scrollTop", {
    get: () => box.top,
    set: (v: number) => {
      box.top = Math.max(0, Math.min(reach, v));
    },
  });
  Object.defineProperty(el, "scrollLeft", {
    get: () => box.left,
    set: (v: number) => {
      box.left = Math.max(0, v);
    },
  });
  document.body.append(el);
  return el;
}

const finger = (y: number, x = 200) => ({
  touches: [{ clientX: x, clientY: y }],
});

/** One finger down at `from`, moved through `to`, and lifted slowly. */
function drag(el: HTMLElement, from: number, ...to: number[]) {
  fireEvent.touchStart(el, finger(from));
  for (const y of to) fireEvent.touchMove(el, finger(y));
  fireEvent.touchEnd(el, { touches: [] });
}

afterEach(() => {
  document.body.replaceChildren();
});

describe("takeRows", () => {
  it("turns travel into whole rows and carries the rest", () => {
    expect(takeRows(0, 50, ROW)).toEqual({ rows: 2, carry: 10 });
    expect(takeRows(10, 10, ROW)).toEqual({ rows: 1, carry: 0 });
    expect(takeRows(0, -30, ROW)).toEqual({ rows: -1, carry: -10 });
    expect(takeRows(5, 4, ROW)).toEqual({ rows: 0, carry: 9 });
  });

  it("moves nothing before the renderer has a row height", () => {
    expect(takeRows(0, 500, 0)).toEqual({ rows: 0, carry: 0 });
  });
});

describe("scrollHistory", () => {
  it("moves xterm's own scrollback on the normal screen", () => {
    const { term, scrolled, wheels } = fakeTerm("normal");
    scrollHistory(term, 3, { x: 10, y: 10 });
    scrollHistory(term, -2, { x: 10, y: 10 });
    expect(scrolled).toEqual([-3, 2]);
    expect(wheels).toEqual([]);
  });

  /**
   * A full-screen program owns its history, and xterm reaches it by wheel
   * only: a mouse report where the program asked for one, else arrow keys.
   * One wheel event is one step, so a row of travel is one event, aimed at a
   * cell inside the grid, where xterm can name it in a report.
   */
  it("sends one wheel step a row on the alternate screen, inside the grid", () => {
    const { term, scrolled, wheels } = fakeTerm("alternate");
    scrollHistory(term, 3, { x: 900, y: 5 });
    expect(scrolled).toEqual([]);
    expect(wheels).toHaveLength(3);
    for (const w of wheels) {
      expect(w.deltaY).toBeLessThan(0);
      expect(w.deltaMode).toBe(WheelEvent.DOM_DELTA_LINE);
      expect(w.x).toBeLessThan(378);
      expect(w.y).toBeGreaterThan(100);
    }
    scrollHistory(term, -1, { x: 200, y: 300 });
    expect(wheels[3].deltaY).toBeGreaterThan(0);
  });
});

describe("trackTouchScroll", () => {
  /**
   * The phone's terminal showed one screen and no more: xterm 6.0.0 binds no
   * touch event, so a finger never reached Claude Code's history. With the
   * grid whole on screen there is no pane to scroll, and the drag is history.
   */
  it("a drag down a full-screen program scrolls back through its history", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, { term: () => term, rowHeight: () => ROW });

    drag(el, 100, 120, 160, 200);

    // 100 px of travel at 20 px a row: the text keeps up with the finger.
    expect(wheels).toHaveLength(5);
    expect(wheels.every((w) => w.deltaY < 0)).toBe(true);
  });

  it("a drag up scrolls forward again", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, { term: () => term, rowHeight: () => ROW });

    drag(el, 300, 280, 240);

    expect(wheels).toHaveLength(3);
    expect(wheels.every((w) => w.deltaY > 0)).toBe(true);
  });

  it("scrolls the shell's scrollback on the normal screen", () => {
    const { term, scrolled } = fakeTerm("normal");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, { term: () => term, rowHeight: () => ROW });

    drag(el, 100, 120, 180);

    expect(scrolled.reduce((a, b) => a + b, 0)).toBe(-4);
  });

  /**
   * With the keyboard up the grid is taller than its pane. The pane scrolls
   * first, and only travel it cannot take goes on to the history: one finger,
   * one motion, from the prompt to the first line of the session.
   */
  it("scrolls the pane to its end before the history", () => {
    const { term, wheels } = fakeTerm("alternate");
    const scroller = pane(280, 280);
    trackTouchScroll(scroller, {
      scroller: () => scroller,
      term: () => term,
      rowHeight: () => ROW,
    });

    // 220 px of travel, all of it the pane's.
    drag(scroller, 100, 120, 320);
    expect(scroller.scrollTop).toBe(60);
    expect(wheels).toHaveLength(0);

    // 60 px more is the pane's; the 100 past its top are five rows back.
    drag(scroller, 100, 120, 260);
    expect(scroller.scrollTop).toBe(0);
    expect(wheels).toHaveLength(5);
  });

  /**
   * What a terminal keeps beside its grid reaches far below it, so the pane
   * can be scrolled on into empty space: measured on a phone as 880 px of
   * scroll height over a 260 px grid. A drag up from the prompt went there,
   * the screen went blank, and the history never moved forward again. The
   * pane goes as far as the grid's last row and the rest is history.
   */
  it("goes no further down than the grid, however far the pane itself scrolls", () => {
    const { term, scrolled } = fakeTerm("normal");
    // 620 px of empty space under a grid that ends 45 px down.
    const scroller = pane(665, 45);
    trackTouchScroll(scroller, {
      scroller: () => scroller,
      reach: () => 45,
      term: () => term,
      rowHeight: () => ROW,
    });

    // A finger moving up 100 px at the prompt: all of it is history.
    drag(scroller, 300, 280, 200);
    expect(scroller.scrollTop).toBe(45);
    expect(scrolled.reduce((a, b) => a + b, 0)).toBe(5);

    // Back down: the pane's own 45 px first, then the history.
    drag(scroller, 100, 120, 245);
    expect(scroller.scrollTop).toBe(0);
    expect(scrolled.reduce((a, b) => a + b, 0)).toBe(0);
  });

  // A pane something else left past its reach is not yanked back by a drag.
  it("leaves a pane already past its reach where it is", () => {
    const { term, scrolled } = fakeTerm("normal");
    const scroller = pane(665, 300);
    trackTouchScroll(scroller, {
      scroller: () => scroller,
      reach: () => 45,
      term: () => term,
      rowHeight: () => ROW,
    });

    drag(scroller, 300, 280, 200);
    expect(scroller.scrollTop).toBe(300);
    expect(scrolled.reduce((a, b) => a + b, 0)).toBe(5);
  });

  it("a tap scrolls nothing", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, { term: () => term, rowHeight: () => ROW });

    drag(el, 100, 104);

    expect(wheels).toHaveLength(0);
  });

  // Two fingers are a pinch, which sizes the font.
  it("leaves two fingers to the pinch", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, { term: () => term, rowHeight: () => ROW });

    const two = (y: number) => ({
      touches: [
        { clientX: 100, clientY: y },
        { clientX: 200, clientY: y },
      ],
    });
    fireEvent.touchStart(el, two(100));
    fireEvent.touchMove(el, two(200));
    fireEvent.touchEnd(el, { touches: [] });

    expect(wheels).toHaveLength(0);
  });

  /** A move as the page hands it on, and whether it was kept from the page. */
  function moveTo(el: HTMLElement, y: number): boolean {
    const e = createEvent.touchMove(el, finger(y));
    fireEvent(el, e);
    return e.defaultPrevented;
  }

  // A selection's handle is dragged by the system, from the page's moves.
  it("leaves a drag that starts on a selection's handle to the selection", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    trackTouchScroll(el, {
      term: () => term,
      rowHeight: () => ROW,
      yields: (at) => at.y === 100,
    });

    fireEvent.touchStart(el, finger(100));
    expect(moveTo(el, 150)).toBe(false);
    expect(moveTo(el, 200)).toBe(false);
    fireEvent.touchEnd(el, { touches: [] });
    expect(wheels).toHaveLength(0);

    // Anywhere else the same drag scrolls.
    fireEvent.touchStart(el, finger(300));
    expect(moveTo(el, 350)).toBe(true);
    expect(moveTo(el, 400)).toBe(true);
    fireEvent.touchEnd(el, { touches: [] });
    expect(wheels.length).toBeGreaterThan(0);
  });

  // A long-press selects while the finger is still down; moving on widens it.
  it("leaves the selection a drag whose long-press just made one", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    let selected = false;
    trackTouchScroll(el, {
      term: () => term,
      rowHeight: () => ROW,
      yields: () => selected,
    });

    fireEvent.touchStart(el, finger(100));
    selected = true;
    expect(moveTo(el, 150)).toBe(false);
    expect(moveTo(el, 200)).toBe(false);
    fireEvent.touchEnd(el, { touches: [] });
    expect(wheels).toHaveLength(0);
  });

  it("stops listening once unbound", () => {
    const { term, wheels } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    const off = trackTouchScroll(el, {
      term: () => term,
      rowHeight: () => ROW,
    });
    off();

    drag(el, 100, 120, 200);

    expect(wheels).toHaveLength(0);
  });
});

/** A touch `t` ms into the gesture, so the drag has the speed it is given. */
function timed(
  el: HTMLElement,
  type: "touchStart" | "touchMove" | "touchEnd",
  y: number | null,
  t: number,
): void {
  const e = createEvent[type](el, y === null ? { touches: [] } : finger(y));
  Object.defineProperty(e, "timeStamp", { value: t });
  fireEvent(el, e);
}

/**
 * A cover over the grid gives way while the rows are moving (DL-526), so the
 * drag says when it starts and when the view comes to rest.
 */
describe("trackTouchScroll's drag signal", () => {
  function tracked() {
    const { term } = fakeTerm("alternate");
    const el = document.createElement("div");
    document.body.append(el);
    const said: boolean[] = [];
    trackTouchScroll(el, {
      term: () => term,
      rowHeight: () => ROW,
      onDrag: (d) => said.push(d),
    });
    return { el, said };
  }

  it("says nothing for a tap", () => {
    const { el, said } = tracked();
    timed(el, "touchStart", 100, 0);
    timed(el, "touchMove", 104, 100);
    timed(el, "touchEnd", null, 100);
    expect(said).toEqual([]);
  });

  it("says a slow drag starts, and ends where the finger lifts", () => {
    const { el, said } = tracked();
    timed(el, "touchStart", 100, 0);
    timed(el, "touchMove", 140, 1000);
    expect(said).toEqual([true]);
    timed(el, "touchEnd", null, 1000);
    expect(said).toEqual([true, false]);
  });

  it("keeps a flung view moving until its glide stops", async () => {
    const { el, said } = tracked();
    timed(el, "touchStart", 100, 0);
    timed(el, "touchMove", 140, 20);
    timed(el, "touchMove", 180, 40);
    timed(el, "touchEnd", null, 40);
    // Still gliding: the rows are still moving under the reader.
    expect(said).toEqual([true]);
    await vi.waitFor(() => expect(said).toEqual([true, false]), {
      timeout: 5000,
    });
  });
});
