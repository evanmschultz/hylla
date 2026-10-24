// @vitest-environment jsdom

import { createEvent, fireEvent } from "@testing-library/dom";
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import type { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopMirror,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  parsed,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

const ROW = 20;
const PTY = 7;

/** Who the desktop says has the terminal now; nobody until a test says. */
let owner: unknown = null;
// The desktop's side of the link is the boundary: every word about who holds
// the terminal arrives across it.
const desktop: IpcAnswer = (cmd) => {
  switch (cmd) {
    case "terminal_owner":
      return owner;
    case "remote_connections":
      return [];
    default:
      return null;
  }
};
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
// The renderer's row: 20 px.
layOutCells({ width: 8, height: ROW });

const { setLinkStatus } = await import("@/lib/remote/linkStatus");
const { DESKTOP_CONNECTION, TERMINAL_OWNER_EVENT, rememberMyConnection } =
  await import("./lib/terminalOwner");
const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");
// Loaded here, with the boundaries in, so the first test's budget never pays
// for the pane's cold import: under load that alone ran past it.
await Promise.all([import("./TerminalPane"), import("@/modules/theme")]);

const lines = (n: number) =>
  Array.from({ length: n }, (_, i) => `line ${i}`).join("\r\n");

let nextLeaf = 1;

/**
 * A pane mirroring desktop session 7: a 40x10 grid holding `count` lines, as a
 * replay or live output leaves it; `cut` when the replay was cut short.
 */
async function mirrored({ count = 200, cut = false } = {}) {
  const leafId = nextLeaf++;
  const mirror = new DesktopMirror(ipc, desktop);
  const connection = await mirror.connection();
  const { container, unmount, rerender } = await renderPane({
    leafId,
    remote: { connection, sessionId: PTY },
  });
  await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
  await waitFor(() => expect(mirror.attaches()).toEqual([PTY]));
  const term = pool.getSlotForLeaf(leafId)?.term as Terminal;
  act(() => {
    mirror.send({ kind: "size", cols: 40, rows: 10 });
    mirror.send({ kind: "replay-begin", truncated: cut });
    mirror.send({
      kind: "output",
      data: new TextEncoder().encode(lines(count)),
    });
    mirror.send({ kind: "replay-end" });
  });
  await act(() => parsed(term));
  // On screen, as a person sees it: the grid has drawn the replay.
  const { leafHasScreen } = await import("./lib/leafScreen");
  await waitFor(() => expect(leafHasScreen(leafId)).toBe(true));
  const scroller = container.querySelector(
    "[data-mirror-scroll]",
  ) as HTMLElement;
  // A browser holds a pane at its top this way; jsdom keeps no scroll at all.
  let top = 0;
  Object.defineProperty(scroller, "scrollTop", {
    get: () => top,
    set: (v: number) => {
      top = Math.max(0, v);
    },
  });
  return {
    scroller,
    term,
    mirror,
    leafId,
    container,
    unmount,
    rerender,
    connection,
  };
}

/** The desktop's word on who holds the terminal, as it emits it. */
function ownerIs(device: string, connection: number) {
  owner = {
    pty: PTY,
    holder: null,
    holdMs: 400,
    owner: { device, connection },
  };
  act(() => {
    ipc.emit(TERMINAL_OWNER_EVENT, owner);
  });
}

/** Another device takes the terminal, so this pane is covered. */
async function heldElsewhere(): Promise<HTMLElement> {
  await waitFor(() =>
    expect(ipc.listening(TERMINAL_OWNER_EVENT)).toBeGreaterThan(0),
  );
  ownerIs("this Mac", 3);
  return screen.findByTestId("terminal-owner-blur");
}

const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

function takes(): unknown[] {
  return ipc.argsOf("terminal_take");
}

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
  owner = null;
  ipc.reset(desktop);
  setLinkStatus("live");
});

/**
 * Seen on a simulator: with the other side in control, the cover over the
 * terminal took every touch, so the history could not be read until a tap
 * took control and resized the program. The cover asks who should type; it
 * must not stop anyone reading.
 */
describe("the cover over a terminal the phone does not control", () => {
  it("lets a drag on it scroll the terminal's history", async () => {
    const { term } = await mirrored();
    const bottom = term.buffer.active.viewportY;
    const cover = await heldElsewhere();

    fireEvent.touchStart(cover, finger(100));
    fireEvent.touchMove(cover, finger(150));
    fireEvent.touchMove(cover, finger(100 + 5 * ROW));
    fireEvent.touchEnd(cover, { touches: [] });

    expect(bottom - term.buffer.active.viewportY).toBe(5);
  });

  it("forwards a wheel on the owner cover without taking control", async () => {
    const { term } = await mirrored();
    const cover = await heldElsewhere();
    const bottom = term.buffer.active.viewportY;
    const writes = ipc.argsOf("pty_write").length;
    const event = createEvent.wheel(cover, {
      deltaY: -160,
      deltaMode: WheelEvent.DOM_DELTA_PIXEL,
      clientX: 200,
      clientY: 100,
      bubbles: true,
      cancelable: true,
    });
    fireEvent(cover, event);
    expect(event.defaultPrevented).toBe(true);
    expect(term.buffer.active.viewportY).toBeLessThan(bottom);
    expect(ipc.argsOf("pty_write")).toHaveLength(writes);
    expect(takes()).toEqual([]);
    expect(screen.getByTestId("terminal-owner-blur")).toBe(cover);
  });

  it("does not turn a covered alternate-screen wheel into typing", async () => {
    const { term } = await mirrored();
    term.write("\x1b[?1049h");
    await act(() => parsed(term));
    const cover = await heldElsewhere();
    const typed: string[] = [];
    const writes = ipc.argsOf("pty_write").length;
    const listener = term.onData((data) => typed.push(data));
    const scroll = vi.spyOn(term, "scrollLines");
    try {
      fireEvent.wheel(cover, {
        deltaY: -160,
        deltaMode: WheelEvent.DOM_DELTA_PIXEL,
        bubbles: true,
        cancelable: true,
      });
      expect(typed).toEqual([]);
      expect(scroll).not.toHaveBeenCalled();
      expect(ipc.argsOf("pty_write")).toHaveLength(writes);
      expect(takes()).toEqual([]);
      expect(screen.getByTestId("terminal-owner-blur")).toBe(cover);
    } finally {
      listener.dispose();
      scroll.mockRestore();
    }
  });

  it("counts pixel, line, page and fractional wheels as local rows", async () => {
    const { term } = await mirrored();
    const cover = await heldElsewhere();
    const scroll = vi.spyOn(term, "scrollLines");
    try {
      for (const [deltaMode, deltaY] of [
        [0, -40],
        [1, -2],
        [2, -1],
        [0, -5],
        [0, -5],
        [0, -5],
        [0, -5],
      ]) {
        fireEvent.wheel(cover, {
          deltaMode,
          deltaY,
          bubbles: true,
          cancelable: true,
        });
      }
      expect(scroll.mock.calls.map(([rows]) => rows)).toEqual([
        -2,
        -2,
        -term.rows,
        -1,
      ]);
      expect(takes()).toEqual([]);
    } finally {
      scroll.mockRestore();
    }
  });

  it("ignores uncovered wheels and recovers after an unmeasured row", async () => {
    const { term } = await mirrored();
    const cover = await heldElsewhere();
    const scroll = vi.spyOn(term, "scrollLines");
    const fit = await import("./lib/mirrorFit");
    const height = vi.spyOn(fit, "drawnRowHeight");
    const wheel = (target: Element) =>
      fireEvent.wheel(target, {
        deltaY: -40,
        deltaMode: 0,
        bubbles: true,
        cancelable: true,
      });
    try {
      wheel(cover.parentElement as Element);
      expect(scroll).not.toHaveBeenCalled();
      for (const value of [0, Number.NaN, Number.POSITIVE_INFINITY]) {
        height.mockReturnValue(value);
        wheel(cover);
      }
      expect(scroll).not.toHaveBeenCalled();
      height.mockReturnValue(ROW);
      wheel(cover);
      expect(scroll.mock.calls).toEqual([[-2]]);
    } finally {
      height.mockRestore();
      scroll.mockRestore();
    }
  });

  it("ignores non-element targets and a released renderer", async () => {
    const { term, leafId } = await mirrored();
    const cover = await heldElsewhere();
    const text = document.createTextNode("history");
    cover.append(text);
    const errors: unknown[] = [];
    const onError = (event: ErrorEvent) => {
      errors.push(event.error);
      event.preventDefault();
    };
    window.addEventListener("error", onError);
    const scroll = vi.spyOn(term, "scrollLines");
    try {
      const event = new WheelEvent("wheel", {
        deltaY: -40,
        bubbles: true,
        cancelable: true,
      });
      text.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
      expect(scroll).not.toHaveBeenCalled();
      pool.disposeLeafSlot(leafId);
      expect(pool.getLiveSlotForLeaf(leafId)).toBeNull();
      const absent = createEvent.wheel(cover, {
        deltaY: -40,
        bubbles: true,
        cancelable: true,
      });
      fireEvent(cover, absent);
      expect(absent.defaultPrevented).toBe(false);
      expect(scroll).not.toHaveBeenCalled();
      expect(errors).toEqual([]);
    } finally {
      window.removeEventListener("error", onError);
      scroll.mockRestore();
    }
  });

  it("removes its non-passive wheel listener on hide and binds it again on show", async () => {
    const { createElement } = await import("react");
    const { ThemeProvider } = await import("@/modules/theme");
    const { TerminalPane } = await import("./TerminalPane");
    const add = vi.spyOn(HTMLElement.prototype, "addEventListener");
    const remove = vi.spyOn(HTMLElement.prototype, "removeEventListener");
    try {
      const pane = await mirrored();
      const cover = await heldElsewhere();
      const surface = cover.parentElement as HTMLElement;
      const registration = add.mock.calls.find(
        (args, i) =>
          add.mock.contexts[i] === surface &&
          args[0] === "wheel" &&
          (args[2] as AddEventListenerOptions)?.passive === false,
      );
      expect(registration).toBeDefined();
      const handler = registration?.[1];
      const render = (visible: boolean) =>
        createElement(
          ThemeProvider,
          null,
          createElement(TerminalPane, {
            leafId: pane.leafId,
            visible,
            remote: { connection: pane.connection, sessionId: PTY },
          }),
        );
      pane.rerender(render(false));
      expect(
        remove.mock.calls.some(
          (args, i) =>
            remove.mock.contexts[i] === surface &&
            args[0] === "wheel" &&
            args[1] === handler,
        ),
      ).toBe(true);
      const hidden = createEvent.wheel(cover, {
        deltaY: -40,
        bubbles: true,
        cancelable: true,
      });
      fireEvent(cover, hidden);
      expect(hidden.defaultPrevented).toBe(false);
      pane.rerender(render(true));
      await waitFor(() =>
        expect(pool.getLiveSlotForLeaf(pane.leafId)).not.toBeNull(),
      );
      const shown = createEvent.wheel(cover, {
        deltaY: -40,
        bubbles: true,
        cancelable: true,
      });
      fireEvent(cover, shown);
      expect(shown.defaultPrevented).toBe(true);
      pane.unmount();
      const gone = createEvent.wheel(cover, {
        deltaY: -40,
        bubbles: true,
        cancelable: true,
      });
      fireEvent(cover, gone);
      expect(gone.defaultPrevented).toBe(false);
    } finally {
      add.mockRestore();
      remove.mockRestore();
    }
  });

  // A drag ending on the cover must not also be read as the tap that takes
  // control: cancelling the lift is what keeps the browser from making a click.
  it("does not let a drag end as a tap", async () => {
    await mirrored();
    const cover = await heldElsewhere();

    fireEvent.touchStart(cover, finger(100));
    fireEvent.touchMove(cover, finger(100 + 5 * ROW));
    const clicks = fireEvent.touchEnd(cover, { touches: [] });

    expect(clicks).toBe(false);
  });
});

/**
 * Seen on a simulator: the desktop took the terminal back and the phone's
 * keyboard stayed up, over a terminal it could no longer type into.
 */
describe("control leaving this phone", () => {
  it("puts the keyboard away when another device takes the terminal", async () => {
    rememberMyConnection(5);
    try {
      const { scroller } = await mirrored({ count: 20 });
      await waitFor(() =>
        expect(ipc.listening(TERMINAL_OWNER_EVENT)).toBeGreaterThan(0),
      );
      ownerIs("iPhone", 5);
      await screen.findByTestId("terminal-owner-dot");
      // The terminal's input, where the phone was typing.
      const field = document.createElement("textarea");
      scroller.lastElementChild?.append(field);
      field.focus();
      expect(document.activeElement).toBe(field);

      ownerIs("iPhone", DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      await waitFor(() => expect(document.activeElement).not.toBe(field));
    } finally {
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });

  // No phone owns a terminal (DL-656): what the phone shows is always a
  // desktop terminal, here a tab the phone itself started.
  it("does the same in the phone build, where every terminal is the desktop's", async () => {
    vi.stubEnv("MODE", "mobile");
    rememberMyConnection(5);
    try {
      const { scroller } = await mirrored({ count: 20 });
      await waitFor(() =>
        expect(ipc.listening(TERMINAL_OWNER_EVENT)).toBeGreaterThan(0),
      );
      ownerIs("iPhone", 5);
      await screen.findByTestId("terminal-owner-dot");
      // The terminal's input, where the phone was typing.
      const field = document.createElement("textarea");
      scroller.lastElementChild?.append(field);
      field.focus();
      expect(document.activeElement).toBe(field);

      ownerIs("iPhone", DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      await waitFor(() => expect(document.activeElement).not.toBe(field));
    } finally {
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });

  it("leaves focus alone outside the terminal", async () => {
    rememberMyConnection(5);
    const elsewhere = document.createElement("input");
    document.body.append(elsewhere);
    try {
      await mirrored({ count: 20 });
      await waitFor(() =>
        expect(ipc.listening(TERMINAL_OWNER_EVENT)).toBeGreaterThan(0),
      );
      ownerIs("iPhone", 5);
      await screen.findByTestId("terminal-owner-dot");
      elsewhere.focus();

      ownerIs("iPhone", DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      expect(document.activeElement).toBe(elsewhere);
    } finally {
      elsewhere.remove();
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });
});

/**
 * Seen on a simulator: the note sat over the three oldest rows, and a reader
 * at the top could not move further, so those rows could never be read.
 */
describe("the note at the top of a cut history", () => {
  it("is shown in the scroll ahead of the grid, never over its rows", async () => {
    const { scroller, term } = await mirrored({ cut: true });
    act(() => term.scrollToTop());

    const note = await screen.findByTestId("history-top-note");

    expect(note.parentElement).toBe(scroller);
    expect(scroller.firstElementChild).toBe(note);
  });

  /**
   * Seen on a simulator: at the top of a cut history the "has control" bar was
   * drawn over the note, so neither could be read. A cover starts where the
   * note ends, and follows it as the pane scrolls it away.
   */
  it("is never under a cover: the cover starts where the note ends", async () => {
    const { scroller, term } = await mirrored({ cut: true });
    act(() => term.scrollToTop());
    const cover = await heldElsewhere();
    const note = await screen.findByTestId("history-top-note");
    const surface = scroller.parentElement as HTMLElement;
    // jsdom lays nothing out: the note says its own height.
    Object.defineProperty(note, "offsetHeight", { value: 48 });

    const { COVER_TOP_VAR } = await import("./TerminalCover");
    const top = () => surface.style.getPropertyValue(COVER_TOP_VAR);
    expect(cover.style.top).toBe(`var(${COVER_TOP_VAR}, 0px)`);
    act(() => {
      fireEvent.scroll(scroller);
    });
    await waitFor(() => expect(top()).toBe("48px"));

    // Scrolled part of the way off the top: the cover follows its edge.
    scroller.scrollTop = 20;
    act(() => {
      fireEvent.scroll(scroller);
    });
    await waitFor(() => expect(top()).toBe("28px"));

    // At the newest rows the note is gone, and the cover is the whole view.
    act(() => term.scrollToBottom());
    await waitFor(() =>
      expect(screen.queryByTestId("history-top-note")).toBeNull(),
    );
    expect(top()).toBe("");
  });

  it("is not shown at the newest rows", async () => {
    await mirrored({ cut: true });

    expect(screen.queryByTestId("history-top-note")).toBeNull();
  });

  // Taking control resizes the grid to this phone, and a resize moves no
  // scroll a reader made: a note checked only on scroll stayed up, false.
  it("is checked again when the grid is resized", async () => {
    const { term, mirror } = await mirrored({ cut: true });
    act(() => term.scrollToTop());
    await screen.findByTestId("history-top-note");

    // Tall enough for every line: nothing is above the grid any more.
    act(() => mirror.send({ kind: "size", cols: 40, rows: 250 }));

    await waitFor(() =>
      expect(screen.queryByTestId("history-top-note")).toBeNull(),
    );
  });
});

/**
 * Seen on a simulator, with the desktop in control: read back to the very top,
 * the mirror began mid-command. The prompt and the lines above it were in the
 * grid but under the "has control" bar, and a reader already at the oldest
 * row had nowhere further to scroll them out from under it. Taking control
 * took the bar away, and there they were.
 */
describe("the oldest rows under a cover's bar", () => {
  const BAR = 40;

  /** jsdom lays nothing out: the bar says its own height, as a browser would. */
  function barIsDrawn() {
    const measured = Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      "offsetHeight",
    );
    return vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        if (this.dataset.testid === "terminal-cover-bar") return BAR;
        return (measured?.get?.call(this) as number | undefined) ?? 0;
      });
  }

  /** Read back past the live rows, then to the oldest one the grid holds. */
  async function readToTheTop(cover: HTMLElement, term: Terminal) {
    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 5 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);
    await screen.findByTestId("terminal-cover-bar");
    act(() => term.scrollToTop());
  }

  const clearance = () => screen.queryByTestId("cover-bar-clearance");

  it("are given the bar's height ahead of the grid, so they come out from under it", async () => {
    const drawn = barIsDrawn();
    try {
      const { scroller, term } = await mirrored();
      const cover = await heldElsewhere();
      await readToTheTop(cover, term);

      await waitFor(() => expect(clearance()).not.toBeNull());
      const room = clearance() as HTMLElement;
      expect(room.parentElement).toBe(scroller);
      expect(room.nextElementSibling).toBe(scroller.lastElementChild);
      expect(room.style.height).toBe(`${BAR}px`);

      // At the newest rows the whole cover is back, and no room is kept.
      act(() => term.scrollToBottom());
      await waitFor(() => expect(clearance()).toBeNull());
    } finally {
      drawn.mockRestore();
    }
  });

  it("are reached by a drag: the pane moves over that room before the history does", async () => {
    const drawn = barIsDrawn();
    try {
      const { scroller, term } = await mirrored();
      // The grid's ten rows fill the view exactly: only the room overflows.
      Object.defineProperty(scroller, "clientWidth", { value: 320 });
      Object.defineProperty(scroller, "clientHeight", { value: 10 * ROW });
      const cover = await heldElsewhere();
      await readToTheTop(cover, term);
      await waitFor(() => expect(clearance()).not.toBeNull());
      scroller.scrollTop = 0;

      // Toward the newer rows, by one row's travel.
      slow(cover, "touchStart", 300, 3000);
      slow(cover, "touchMove", 300 - 15, 4000);
      slow(cover, "touchMove", 300 - 15 - ROW, 5000);
      slow(cover, "touchEnd", null, 5000);

      expect(term.buffer.active.viewportY, "the history did not move").toBe(0);
      // The whole travel, inside the room's 40 px.
      expect(scroller.scrollTop, "the pane moved").toBe(15 + ROW);
    } finally {
      drawn.mockRestore();
    }
  });

  it("keeps the note of a cut history above that room, never under the bar", async () => {
    const drawn = barIsDrawn();
    try {
      const { scroller, term } = await mirrored({ cut: true });
      const cover = await heldElsewhere();
      await readToTheTop(cover, term);

      await waitFor(() => expect(clearance()).not.toBeNull());
      expect(
        [...scroller.children].map(
          (c) => (c as HTMLElement).dataset.testid ?? "grid",
        ),
      ).toEqual(["history-top-note", "cover-bar-clearance", "grid"]);
    } finally {
      drawn.mockRestore();
    }
  });
});

/**
 * A touch `t` ms into the gesture. Spaced out, a drag is slow enough to leave
 * no glide behind it, so the view stops where the finger lifts.
 */
function slow(
  el: HTMLElement,
  type: "touchStart" | "touchMove" | "touchEnd",
  y: number | null,
  t: number,
): boolean {
  const e = createEvent[type](el, y === null ? { touches: [] } : finger(y));
  Object.defineProperty(e, "timeStamp", { value: t });
  return fireEvent(el, e);
}

/** The blur and the wash: what makes a cover hide the rows under it. */
function washed(cover: HTMLElement): boolean {
  return /\bbackdrop-blur|\bbg-background\/\d+/.test(cover.className);
}

/**
 * DL-526: a reader dragging, or reading back in the history, sees the rows,
 * not a blur. What the cover says stays, as a bar along the top; at the live
 * bottom the whole cover is back.
 */
describe("a cover over history being read", () => {
  it("drops its blur and wash while a finger drags, keeping its words", async () => {
    // No history to move: the drag alone is what this reads.
    await mirrored({ count: 5 });
    const cover = await heldElsewhere();
    expect(washed(cover), "the cover at rest").toBe(true);

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 160, 1000);

    await waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("has control.");
    expect(cover.textContent).toContain("Tap to take control.");

    slow(cover, "touchEnd", null, 1000);
    // At the live bottom with the finger gone, the cover is whole again.
    await waitFor(() => expect(washed(cover)).toBe(true));
  });

  it("stays a bar while the view is back in the history, and is whole at the bottom", async () => {
    const { term } = await mirrored();
    const cover = await heldElsewhere();

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 5 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);
    expect(term.buffer.active.viewportY).toBeLessThan(term.buffer.active.baseY);

    await waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("has control.");

    act(() => term.scrollToBottom());
    await waitFor(() => expect(washed(cover)).toBe(true));
  });

  /**
   * Seen on a simulator: the phone shows part of the desktop's taller screen,
   * so a drag back first moves the pane, not the terminal's history. Lifted
   * there, rows above the live ones were in view and the whole cover came
   * back over them.
   */
  it("stays a bar when the drag moved only the pane over a taller screen", async () => {
    const { scroller, term } = await mirrored();
    // Half the grid's height: the pane scrolls over the screen it shows.
    Object.defineProperty(scroller, "clientWidth", { value: 320 });
    Object.defineProperty(scroller, "clientHeight", { value: 5 * ROW });
    const cover = await heldElsewhere();
    // Pinned to the prompt on the grid's last row.
    fireEvent.scroll(scroller);
    await waitFor(() => expect(scroller.scrollTop).toBe(5 * ROW));
    const bottom = term.buffer.active.viewportY;

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 3 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);

    expect(scroller.scrollTop, "the pane moved").toBe(2 * ROW);
    expect(term.buffer.active.viewportY, "the history did not").toBe(bottom);
    // Long enough for every frame a lift starts to have run.
    await new Promise((r) => setTimeout(r, 100));
    expect(washed(cover)).toBe(false);
    expect(cover.getAttribute("data-reading")).toBe("true");
  });

  it("takes control from a tap on the bar while the view is back", async () => {
    const { term } = await mirrored();
    const cover = await heldElsewhere();
    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 5 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);
    const bar = await screen.findByTestId("terminal-cover-bar");
    const afterDrag = takes().length;

    // A tap: down and up in place, then the click the browser makes of it.
    const lifted = [
      slow(bar, "touchStart", 300, 3000),
      slow(bar, "touchEnd", null, 3100),
    ];
    fireEvent.click(bar);

    await waitFor(() => expect(takes()).toEqual([{ id: PTY }]));
    expect([afterDrag, lifted]).toEqual([0, [true, true]]);
    expect(term.buffer.active.viewportY).toBeLessThan(term.buffer.active.baseY);
  });

  /**
   * The cover is a live region, and words put back into one are said again. A
   * drag starting or ending changes how the cover is drawn, never what it says,
   * so a screen reader hears nothing; another device taking control is news.
   */
  it("says nothing again when a drag starts or ends, and speaks on a real change", async () => {
    await mirrored({ count: 5 });
    const cover = await heldElsewhere();
    const said: string[] = [];
    const watch = new MutationObserver((records) => {
      for (const r of records) {
        for (const n of r.addedNodes) said.push(`added ${n.textContent}`);
        for (const n of r.removedNodes) said.push(`removed ${n.textContent}`);
        if (r.type === "characterData")
          said.push(`text ${r.target.textContent}`);
      }
    });
    watch.observe(cover, {
      childList: true,
      characterData: true,
      subtree: true,
    });

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 160, 1000);
    await waitFor(() => expect(washed(cover)).toBe(false));
    slow(cover, "touchEnd", null, 1000);
    await waitFor(() => expect(washed(cover)).toBe(true));
    const overTheDrag = [...said];

    ownerIs("iPad", 4);
    await waitFor(() => expect(cover.textContent).toContain("iPad"));
    await waitFor(() => expect(said.length).toBeGreaterThan(0));
    watch.disconnect();

    expect(overTheDrag).toEqual([]);
  });

  it("does the same for the Not live cover of a mirrored terminal", async () => {
    const { term } = await mirrored();
    // The stream goes with the link.
    act(() => setLinkStatus("lost"));
    const cover = await screen.findByTestId(
      "mirror-not-live",
      {},
      { timeout: 3000 },
    );
    expect(washed(cover), "the cover at the bottom").toBe(true);

    act(() => term.scrollLines(-5));

    await waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("Not live.");
    expect(cover.textContent).toContain("This is the last screen from");
    expect(
      screen
        .getByRole("button", { name: "Reconnect" })
        .getAttribute("data-size"),
    ).toBe("touch");

    act(() => term.scrollToBottom());
    await waitFor(() => expect(washed(cover)).toBe(true));
  });

  it("does the same for the Not live cover in the phone build", async () => {
    vi.stubEnv("MODE", "mobile");
    const { term } = await mirrored();
    act(() => setLinkStatus("lost"));
    const cover = await screen.findByTestId(
      "mirror-not-live",
      {},
      { timeout: 3000 },
    );
    expect(washed(cover), "the cover at the bottom").toBe(true);

    act(() => term.scrollLines(-5));

    await waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("Not live.");

    act(() => term.scrollToBottom());
    await waitFor(() => expect(washed(cover)).toBe(true));
  });
});
