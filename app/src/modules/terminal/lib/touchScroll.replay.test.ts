// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { Terminal } from "@xterm/xterm";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { trackTouchScroll } from "./touchScroll";

/**
 * What the desktop puts in front of a cut replay of Claude Code in fullscreen
 * mode: the modes its start-up switched on, long gone from the ring. The
 * desktop's own test of the same bytes is
 * `a_cut_replay_opens_in_the_modes_its_lost_start_switched_on` in
 * `src-tauri/src/modules/pty/fanout.rs`.
 */
const HEADER =
  "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?25l";
/** The newest part of the program's output: its own redraws, no switches. */
const BODY = "\x1b[H\x1b[2Kthe newest lines\r\n".repeat(40);

const ROW = 17;
const restore: (() => void)[] = [];

/** Defines `prop` on every element for the test's life. */
function stub<K extends keyof HTMLElement>(
  prop: K,
  get: (el: HTMLElement) => HTMLElement[K],
): void {
  const before = Object.getOwnPropertyDescriptor(HTMLElement.prototype, prop);
  Object.defineProperty(HTMLElement.prototype, prop, {
    configurable: true,
    get() {
      return get(this as HTMLElement);
    },
  });
  restore.push(() => {
    if (before) Object.defineProperty(HTMLElement.prototype, prop, before);
  });
}

beforeAll(() => {
  // jsdom has neither; xterm's open() reaches for both.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  window.matchMedia ??= (() => ({
    matches: false,
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  // jsdom lays nothing out, so xterm measures a 0x0 cell and will not name a
  // cell in a mouse report. A cell the size a phone draws makes it.
  const measuring = (el: HTMLElement) =>
    el.classList.contains("xterm-char-measure-element");
  stub("offsetWidth", (el) => (measuring(el) ? 9 * 32 : 0));
  stub("offsetHeight", (el) => (measuring(el) ? ROW : 0));
});

afterAll(() => {
  for (const undo of restore.splice(0)) undo();
});

const opened: Terminal[] = [];
const unbind: (() => void)[] = [];
afterEach(() => {
  for (const off of unbind.splice(0)) off();
  for (const t of opened.splice(0)) t.dispose();
  document.body.replaceChildren();
});

/** A phone's mirrored pane: reset, then the replay, as the phone draws one. */
async function mirrored(replay: string) {
  const term = new Terminal({ cols: 80, rows: 24 });
  opened.push(term);
  const host = document.createElement("div");
  document.body.append(host);
  term.open(host);
  const sent: string[] = [];
  term.onData((d) => sent.push(d));
  term.reset();
  await new Promise<void>((done) => term.write(replay, done));
  // What xterm answered while parsing the replay (a focus report for the
  // restored focus mode) is the session's to mute, and is tested there.
  sent.length = 0;
  const scrolled: number[] = [];
  const scrollLines = term.scrollLines.bind(term);
  term.scrollLines = (n: number) => {
    scrolled.push(n);
    scrollLines(n);
  };
  const surface = document.createElement("div");
  document.body.append(surface);
  unbind.push(
    trackTouchScroll(surface, { term: () => term, rowHeight: () => ROW }),
  );
  return { term, sent, scrolled, surface };
}

/**
 * One finger down at `from`, moved through `to`, then held still before it
 * lifts, so nothing glides on after the drag.
 */
function drag(el: HTMLElement, from: number, ...to: number[]) {
  const finger = (y: number) => ({ touches: [{ clientX: 100, clientY: y }] });
  fireEvent.touchStart(el, finger(from));
  for (const y of to) fireEvent.touchMove(el, finger(y));
  const rest = to.length > 0 ? to[to.length - 1] : from;
  for (let i = 0; i < 20; i++) fireEvent.touchMove(el, finger(rest));
  fireEvent.touchEnd(el, { touches: [] });
}

describe("a drag on a phone's mirror of a cut full-screen replay", () => {
  /**
   * The instrument's positive control, and the reported fault: a replay cut
   * past the program's start-up leaves the phone on the normal screen with the
   * mouse off, so a drag moves only lines the phone was sent.
   */
  it("control: without the modes, the drag scrolls the phone's own lines only", async () => {
    const { term, sent, scrolled, surface } = await mirrored(BODY);
    drag(surface, 100, 140, 180);
    expect(term.buffer.active.type).toBe("normal");
    expect(sent).toEqual([]);
    expect(scrolled.length).toBeGreaterThan(0);
  });

  it("sends the program wheel steps, as the desktop's wheel does", async () => {
    const { term, sent, scrolled, surface } = await mirrored(HEADER + BODY);
    drag(surface, 100, 120, 140, 160);
    expect(term.buffer.active.type).toBe("alternate");
    expect(term.modes.mouseTrackingMode).toBe("drag");
    expect(scrolled).toEqual([]);
    // Back in time, one step a row: 60 px at 17 px a row.
    expect(sent).toHaveLength(3);
    for (const step of sent) expect(step).toMatch(/^\x1b\[<64;\d+;\d+M$/);
  });

  it("a drag up steps the program forward again", async () => {
    const { sent, surface } = await mirrored(HEADER + BODY);
    drag(surface, 300, 280, 260);
    expect(sent).toHaveLength(2);
    for (const step of sent) expect(step).toMatch(/^\x1b\[<65;\d+;\d+M$/);
  });

  /**
   * Nothing a drag sends may read as a click: a press would act in the
   * program, and the desktop counts a click as taking the terminal.
   */
  it("sends wheel steps and nothing else", async () => {
    const { sent, surface } = await mirrored(HEADER + BODY);
    drag(surface, 100, 150, 220, 300);
    expect(sent.length).toBeGreaterThan(0);
    expect(sent.filter((s) => !/^\x1b\[<6[45];\d+;\d+M$/.test(s))).toEqual([]);
  });
});
