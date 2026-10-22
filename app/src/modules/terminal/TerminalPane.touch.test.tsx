// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { cleanup, waitFor } from "@testing-library/react";
import type { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, vi } from "vitest";
import {
  DesktopIpc,
  DesktopMirror,
  dropOrphanedStyleSheets,
  type IpcAnswer,
  installTerminalHost,
  it,
  layOutCells,
  parsed,
  renderPane,
  resized,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

const ROW = 20;

/** The phone's own shell's output channel, once `pty_open` has handed it over. */
let shellOutput: { onmessage: (m: ArrayBuffer) => void } | null = null;
/** The desktop, across IPC: a shell opens as pty 41; nothing else to say. */
const desktop: IpcAnswer = (cmd, args) => {
  if (cmd === "pty_open") {
    shellOutput = (args as { onData: typeof shellOutput }).onData;
    return 41;
  }
  return null;
};
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
// The renderer's row: 20 px.
layOutCells({ width: 8, height: ROW });

const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");
// Loaded with the file, not inside the first test's time: the pane's module
// tree is most of what a first `renderPane` waited on.
await Promise.all([import("./TerminalPane"), import("@/modules/theme")]);

const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

/** One finger down, dragged five rows down the screen, and lifted. */
function dragDown(el: Element) {
  fireEvent.touchStart(el, finger(100));
  fireEvent.touchMove(el, finger(150));
  fireEvent.touchMove(el, finger(100 + 5 * ROW));
  fireEvent.touchEnd(el, { touches: [] });
}

let nextLeaf = 1;
const lines = (n: number) =>
  Array.from({ length: n }, (_, i) => `line ${i}`).join("\r\n");

/** The pane drawn and its terminal bound, as the app shows one. */
async function pane(mirror?: DesktopMirror) {
  const leafId = nextLeaf++;
  const remote = mirror
    ? { connection: await mirror.connection(), sessionId: 7 }
    : undefined;
  const { container } = await renderPane({ leafId, remote });
  await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
  if (mirror) await waitFor(() => expect(mirror.attaches()).toEqual([7]));
  const term = pool.getSlotForLeaf(leafId)?.term as Terminal;
  return { root: container, leafId, term };
}

/** A mirrored pane showing the desktop's 40x25 grid over 200 lines of output. */
async function mirroredWithHistory() {
  const mirror = new DesktopMirror(ipc, desktop);
  const shown = await pane(mirror);
  mirror.send({ kind: "size", cols: 40, rows: 25 });
  mirror.send({ kind: "output", data: new TextEncoder().encode(lines(200)) });
  await parsed(shown.term);
  return { ...shown, mirror };
}

/** The phone's own pane over 200 lines of its shell's output. */
async function ownWithHistory() {
  const shown = await pane();
  await waitFor(() => expect(session.ptyIdForLeaf(shown.leafId)).toBe(41));
  shellOutput?.onmessage(new TextEncoder().encode(lines(200)).buffer);
  await parsed(shown.term);
  return shown;
}

/** How many rows the terminal's history moved since `from`: down is positive. */
const moved = (term: Terminal, from: number) =>
  term.buffer.active.viewportY - from;

/** The element a plain pane draws its grid in: the wrapper's first child. */
function grid(root: HTMLElement): Element {
  const el = root.firstElementChild?.firstElementChild;
  if (!el) throw new Error("the pane drew no grid element");
  return el;
}

/** jsdom lays nothing out: the view says the box the browser gives it. */
function sized(view: HTMLElement, width: number, height: number) {
  Object.defineProperty(view, "clientWidth", { value: width });
  Object.defineProperty(view, "clientHeight", { value: height });
  resized(view);
}

const restHeight = (el: Element) =>
  (el as HTMLElement).style.getPropertyValue("--phone-rest-height");

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
  ipc.reset(desktop);
  shellOutput = null;
  dropOrphanedStyleSheets();
});

/**
 * DL-458 on the phone's own terminal. Its grid was drawn straight into the
 * pane, which nothing scrolled: with the keyboard up the grid ran on under the
 * keys, and the prompt with it. Measured on a simulator: the pane 346 px tall,
 * the grid 500, its last rows cut off at the key bar.
 */
describe("TerminalPane on the phone, keyboard up", () => {
  it("the phone's own terminal draws its grid in a view that slides", async () => {
    vi.stubEnv("MODE", "mobile");
    const { root, term } = await pane();
    const view = root.querySelector<HTMLElement>("[data-phone-scroll]");
    expect(view).not.toBeNull();
    const box = view?.firstElementChild as HTMLElement | null;
    // The grid's box keeps the height the view has with nothing over it, so
    // the keyboard resizes no program; the view slides over it instead.
    expect(box?.style.height).toBe("max(100%, var(--phone-rest-height, 0px))");
    // The slide is bound to the view: it holds the box at the view's rest.
    const font = term.options.fontSize;
    sized(view as HTMLElement, 390, 600);
    await waitFor(() => expect(restHeight(view as HTMLElement)).toBe("600px"));
    // Its own grid is the fit of its box: the slide leaves its font alone.
    expect(term.options.fontSize).toBe(font);
  });

  it("a mirrored terminal's grid box is held the same way", async () => {
    vi.stubEnv("MODE", "mobile");
    const mirror = new DesktopMirror(ipc, desktop);
    const { root } = await pane(mirror);
    const view = root.querySelector<HTMLElement>("[data-phone-scroll]");
    expect(view?.hasAttribute("data-mirror-scroll")).toBe(true);
    const box = view?.firstElementChild as HTMLElement | null;
    expect(box?.style.height).toBe("max(100%, var(--phone-rest-height, 0px))");
    sized(view as HTMLElement, 390, 600);
    await waitFor(() => expect(restHeight(view as HTMLElement)).toBe("600px"));
    // A mirror's view tells the desktop the screen it holds.
    await waitFor(() =>
      expect(
        ipc.argsOf("pty_resize").some((a) => (a as { id: number }).id === 7),
      ).toBe(true),
    );
  });

  // A desktop window keeps its fit to its box: its keyboard covers nothing.
  it("the desktop's own terminal has no sliding view", async () => {
    const { root } = await pane();
    expect(root.querySelector("[data-phone-scroll]")).toBeNull();
    for (const el of root.querySelectorAll("*")) {
      expect(restHeight(el)).toBe("");
    }
  });
});

/**
 * xterm binds no touch event, so the drag reaches the terminal's history only
 * because this pane binds it. The gesture's own tests pass with the binding
 * gone; these are the ones that do not.
 */
describe("TerminalPane touch scrolling", () => {
  it("a drag on a mirrored pane scrolls the terminal's history", async () => {
    const { root, term } = await mirroredWithHistory();
    const scroller = root.querySelector("[data-mirror-scroll]");
    expect(scroller).not.toBeNull();
    // A pane already at its top, as a browser holds it: it cannot go further,
    // so the drag is the history's.
    Object.defineProperty(scroller, "scrollTop", { get: () => 0, set() {} });
    const from = term.buffer.active.viewportY;

    dragDown(scroller as Element);

    expect(moved(term, from)).toBe(-5);
  }, 60_000);

  /**
   * The pane's scroll height reaches far past the grid's last row, and a
   * drag up from the prompt was spent on that empty space: the screen went
   * blank and the history never came forward. The pane hands the drag the
   * grid's own extent, so the drag stops at the last row.
   */
  it("a drag up on a mirrored pane stops at the grid's last row and moves the history", async () => {
    const { root, term } = await mirroredWithHistory();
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
    // The reader is ten rows back in the history.
    term.scrollLines(-10);
    const from = term.buffer.active.viewportY;

    // One finger down, dragged five rows UP the screen, and lifted.
    fireEvent.touchStart(scroller, finger(300));
    fireEvent.touchMove(scroller, finger(250));
    fireEvent.touchMove(scroller, finger(300 - 5 * ROW));
    fireEvent.touchEnd(scroller, { touches: [] });

    expect(top).toBe(200);
    expect(moved(term, from)).toBe(5);
  });

  // No phone owns a terminal (DL-656): every pane in the phone build mirrors.
  it("a drag on a pane in the phone build scrolls the terminal's history", async () => {
    vi.stubEnv("MODE", "mobile");
    const { root, term } = await mirroredWithHistory();
    const scroller = root.querySelector("[data-mirror-scroll]") as Element;
    // The view at its top, as a browser holds it: the drag is the history's.
    Object.defineProperty(scroller, "scrollTop", { get: () => 0, set() {} });
    const from = term.buffer.active.viewportY;

    dragDown(scroller);

    expect(moved(term, from)).toBe(-5);
  });

  // A desktop window has a wheel; a touch there is left to the browser.
  it("the desktop's own terminal binds no drag", async () => {
    const { root, term } = await ownWithHistory();
    const from = term.buffer.active.viewportY;
    // Control: the terminal has history a drag could move.
    expect(term.buffer.active.baseY).toBeGreaterThan(5);

    dragDown(grid(root));

    expect(moved(term, from)).toBe(0);
  });
});
