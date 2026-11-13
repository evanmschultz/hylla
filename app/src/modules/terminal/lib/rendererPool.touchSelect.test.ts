// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import type { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  drawnWithWebgl,
  installTerminalHost,
  layOutCells,
  mountSession,
  parsed,
} from "../terminalBoundary.test-support";
import { TEXT_LAYER_CLASS } from "./textLayer";

// The phone build's own terminals with the app drawing touch selection: the
// renderer pool's real xterm and its real key handler, as an iPad with a
// hardware keyboard drives them.
const processTitle = vi.hoisted(() => {
  vi.stubEnv("MODE", "mobile");
  for (const [key, value] of [
    ["platform", "iPad"],
    [
      "userAgent",
      "Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
    ],
  ]) {
    Object.defineProperty(window.navigator, key, { configurable: true, value });
  }
  const title = Object.getOwnPropertyDescriptor(process, "title");
  Reflect.deleteProperty(process, "title");
  return title;
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

const writeText = vi.fn(async (_text: string) => {});
Object.defineProperty(window.navigator, "clipboard", {
  configurable: true,
  value: { writeText },
});

const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");
const { activeTouchSelection, touchSelectionFor } = await import(
  "./touchSelection"
);
if (processTitle) Object.defineProperty(process, "title", processTitle);

const CELL = { width: 8, height: 16 };

beforeAll(() => layOutCells(CELL));
afterEach(async () => {
  vi.stubEnv("MODE", "mobile");
  (await import("@testing-library/react")).cleanup();
  activeTouchSelection()?.clear();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  document.body.replaceChildren();
  writeText.mockReset();
  writeText.mockImplementation(async () => {});
});

let nextLeaf = 1;

async function shown(text: string) {
  const container = document.createElement("div");
  document.body.append(container);
  const tab = await mountSession(nextLeaf++, { container });
  const term = tab.term;
  drawnWithWebgl(term, 1);
  shells.output(tab.pty, text);
  await parsed(term);
  return { term, typed: () => shells.typed(tab.pty) };
}

function textarea(term: Terminal): HTMLTextAreaElement {
  if (!term.textarea) throw new Error("no textarea");
  return term.textarea;
}

function press(target: EventTarget, init: KeyboardEventInit): KeyboardEvent {
  const e = new KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(e);
  return e;
}

/** A program that asked for the mouse, as Claude Code asks, on the normal screen. */
const MOUSE_ON = "\x1b[?1002h\x1b[?1006h";

/**
 * A terminal inside the surface the phone's gestures are bound on, by the
 * key bar as the terminal stack mounts it. `phone` false is the desktop
 * build, whose layout is never compact (`useCompactLayout`).
 */
async function onSurface(text: string, phone: boolean) {
  const { render } = await import("@testing-library/react");
  const { createElement } = await import("react");
  const { ActiveTerminalKeyBar } = await import("../components/TerminalKeyBar");
  const { isPhoneBuild } = await import("@/modules/settings/settingsSheet");
  const surface = document.createElement("div");
  const container = document.createElement("div");
  surface.append(container);
  document.body.append(surface);
  const leafId = nextLeaf++;
  const tab = await mountSession(leafId, { container });
  const term = tab.term;
  drawnWithWebgl(term, 1);
  const screen = term.element?.querySelector<HTMLElement>(".xterm-screen");
  if (!screen) throw new Error("no screen");
  screen.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      width: term.cols * CELL.width,
      height: term.rows * CELL.height,
      right: term.cols * CELL.width,
      bottom: term.rows * CELL.height,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
  shells.output(tab.pty, text);
  await parsed(term);
  if (!phone) vi.stubEnv("MODE", "development");
  const tabs = [
    {
      id: 1,
      kind: "terminal",
      title: "zsh",
      paneTree: { kind: "leaf", id: leafId },
      activeLeafId: leafId,
    },
  ] as unknown as Tab[];
  render(
    createElement(ActiveTerminalKeyBar, {
      tabs,
      activeId: 1,
      compact: isPhoneBuild(),
      surface: { current: surface },
    }),
  );
  return { term, surface, typed: () => shells.typed(tab.pty) };
}

/** A primary-button drag over the grid from one cell's left edge to another's. */
async function mouseDrag(
  term: Terminal,
  from: { col: number; row: number },
  to: { col: number; row: number },
) {
  const screen = term.element?.querySelector(".xterm-screen");
  if (!screen) throw new Error("no screen");
  const at = (c: { col: number; row: number }) => ({
    clientX: c.col * CELL.width + 1,
    clientY: c.row * CELL.height + CELL.height / 2,
  });
  const send = (type: string, c: { col: number; row: number }) =>
    screen.dispatchEvent(
      new MouseEvent(type, {
        bubbles: true,
        cancelable: true,
        button: 0,
        buttons: type === "mouseup" ? 0 : 1,
        ...at(c),
      }),
    );
  send("mousedown", from);
  send("mousemove", { col: (from.col + to.col) / 2, row: from.row });
  send("mousemove", to);
  await new Promise<void>((done) => requestAnimationFrame(() => done()));
  send("mouseup", to);
}

const cmdC = { metaKey: true, key: "c", code: "KeyC", keyCode: 67 };
const ctrlC = { ctrlKey: true, key: "c", code: "KeyC", keyCode: 67 };
const escKey = { key: "Escape", code: "Escape", keyCode: 27 };

describe("a phone terminal whose touch selection the app draws", () => {
  it("carries no text layer", async () => {
    const { term } = await shown("phone text");
    expect(term.element?.querySelector(`.${TEXT_LAYER_CLASS}`)).toBeNull();
  });

  it("a hardware Cmd+C copies the held selection and keeps it", async () => {
    const { term, typed } = await shown("hello world");
    touchSelectionFor(term).selectWord({ line: 0, start: 6, end: 11 });
    textarea(term).focus();
    const key = press(textarea(term), cmdC);
    expect(writeText.mock.calls).toEqual([["world"]]);
    expect(key.defaultPrevented).toBe(true);
    expect(activeTouchSelection()?.term).toBe(term);
    // Nothing of the key reached the shell.
    press(textarea(term), ctrlC);
    await vi.waitFor(() => expect(typed().join("")).toBe("\x03"));
  });

  it("Cmd+C copies it even after xterm dropped its own copy", async () => {
    const { term } = await shown("hello world");
    touchSelectionFor(term).selectWord({ line: 0, start: 0, end: 5 });
    // A rows change drops xterm's selection; the held one is read first.
    term.clearSelection();
    textarea(term).focus();
    press(textarea(term), cmdC);
    expect(writeText.mock.calls).toEqual([["hello"]]);
  });

  it("Ctrl+C still interrupts the shell with a selection held", async () => {
    const { term, typed } = await shown("hello world");
    touchSelectionFor(term).selectWord({ line: 0, start: 0, end: 5 });
    textarea(term).focus();
    press(textarea(term), ctrlC);
    await vi.waitFor(() => expect(typed().join("")).toBe("\x03"));
    expect(writeText).not.toHaveBeenCalled();
  });

  it("a mouse drag over a program that took the mouse selects; Cmd+C copies it", async () => {
    const { term, typed, surface } = await onSurface(
      `${MOUSE_ON}hello world\r\nsecond line`,
      true,
    );
    await mouseDrag(term, { col: 6, row: 0 }, { col: 6, row: 1 });
    expect(term.getSelection()).toBe("world\nsecond");
    textarea(term).focus();
    const key = press(textarea(term), cmdC);
    expect(writeText.mock.calls).toEqual([["world\nsecond"]]);
    expect(key.defaultPrevented).toBe(true);
    // Nothing of the drag or the key reached the program.
    press(textarea(term), ctrlC);
    await vi.waitFor(() => expect(typed().join("")).toBe("\x03"));
    surface.remove();
  });

  it("the desktop build binds none of it: the drag is the program's", async () => {
    const { term, typed, surface } = await onSurface(
      `${MOUSE_ON}hello world\r\nsecond line`,
      false,
    );
    await mouseDrag(term, { col: 6, row: 0 }, { col: 6, row: 1 });
    expect(activeTouchSelection()).toBeNull();
    // Press, motion with the button held, release: as xterm sends on the Mac.
    await vi.waitFor(() =>
      expect(typed().join("")).toMatch(/^\x1b\[<0;7;1M.*\x1b\[<32;.*m$/),
    );
    surface.remove();
  });

  it("Escape ends the selection and is not sent; with none held it is", async () => {
    const { term, typed } = await shown("hello world");
    touchSelectionFor(term).selectWord({ line: 0, start: 0, end: 5 });
    textarea(term).focus();
    const key = press(textarea(term), escKey);
    expect(key.defaultPrevented).toBe(true);
    expect(activeTouchSelection()).toBeNull();
    expect(term.hasSelection()).toBe(false);
    press(textarea(term), escKey);
    await vi.waitFor(() => expect(typed().join("")).toBe("\x1b"));
  });
});
