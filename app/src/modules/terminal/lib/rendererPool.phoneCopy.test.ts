// @vitest-environment jsdom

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

// The iPad app's own terminals with a hardware keyboard: the phone build, the
// renderer pool's real xterm, its real key handler and its real text layer.
// xterm reads the platform once, at import, and takes any page with a titled
// `process` for Node; the title is put back once xterm has looked.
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
// The text layer is the old way of selecting by touch: this file holds it.
// The app-drawn way's Cmd+C is held in `rendererPool.touchSelect.test.ts`.
vi.mock("./touchSelectionSwitch", () => ({ APP_DRAWS_TOUCH_SELECTION: false }));

// The phone shell has no native clipboard: a copy goes to the web clipboard.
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
const { clipboardFailure, dismissClipboardFailure } = await import(
  "./terminalClipboard"
);
if (processTitle) Object.defineProperty(process, "title", processTitle);

const CELL = { width: 8, height: 16 };

beforeAll(() => layOutCells(CELL));
afterEach(() => {
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  document.getSelection()?.removeAllRanges();
  document.body.replaceChildren();
  writeText.mockReset();
  writeText.mockImplementation(async () => {});
  dismissClipboardFailure();
  vi.stubEnv("MODE", "mobile");
});

let nextLeaf = 1;

/** A terminal on the page showing `text`. */
async function shown(text: string) {
  const container = document.createElement("div");
  document.body.append(container);
  const tab = await mountSession(nextLeaf++, { container });
  const term = tab.term;
  drawnWithWebgl(term, 1);
  shells.output(tab.pty, text);
  await parsed(term);
  await rendered(term);
  ipc.calls.length = 0;
  return { term, typed: () => shells.typed(tab.pty) };
}

/** Resolves after the grid's next render, as the screen would draw it. */
function rendered(term: Terminal): Promise<void> {
  return new Promise((done) => {
    const sub = term.onRender(() => {
      sub.dispose();
      done();
    });
    term.refresh(0, term.rows - 1);
  });
}

/** A primary-button drag across row 0, from column `from` to `to`. */
function drag(term: Terminal, from: number, to: number) {
  const screen = term.element?.querySelector(".xterm-screen");
  if (!screen) throw new Error("no screen");
  const at = (col: number) => ({
    clientX: col * CELL.width + 1,
    clientY: CELL.height / 2,
  });
  screen.dispatchEvent(
    new MouseEvent("mousedown", {
      ...at(from),
      button: 0,
      buttons: 1,
      detail: 1,
      bubbles: true,
      cancelable: true,
    }),
  );
  document.dispatchEvent(
    new MouseEvent("mousemove", { ...at(to), buttons: 1, bubbles: true }),
  );
  document.dispatchEvent(
    new MouseEvent("mouseup", { ...at(to), button: 0, bubbles: true }),
  );
}

/** Selects `length` characters of row 0 of the layer's text, from `start`. */
function selectInLayer(term: Terminal, start: number, length: number) {
  const row = term.element?.querySelector(
    `.${TEXT_LAYER_CLASS} [data-term-row="0"]`,
  );
  const text = row?.firstChild;
  if (!text) throw new Error("no laid text on row 0");
  const range = document.createRange();
  range.setStart(text, start);
  range.setEnd(text, start + length);
  const sel = document.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
  document.dispatchEvent(new Event("selectionchange"));
}

/** A hardware key pressed at `target`, as the keyboard sends it. */
function press(target: EventTarget, init: KeyboardEventInit): KeyboardEvent {
  const e = new KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(e);
  return e;
}

const cmdC = { metaKey: true, key: "c", code: "KeyC", keyCode: 67 };
const ctrlC = { ctrlKey: true, key: "c", code: "KeyC", keyCode: 67 };

/**
 * Everything the keys sent before now, read once a Ctrl+C sent after them
 * reaches the shell: typing goes out in order, so nothing earlier is still on
 * its way.
 */
async function sentBefore(
  term: Terminal,
  typed: () => string[],
): Promise<string> {
  textarea(term).focus();
  press(textarea(term), ctrlC);
  await vi.waitFor(() => expect(typed().join("")).toMatch(/\x03$/));
  return typed().join("").slice(0, -1);
}

function textarea(term: Terminal): HTMLTextAreaElement {
  if (!term.textarea) throw new Error("no textarea");
  return term.textarea;
}

describe("Cmd+C from an iPad's hardware keyboard", () => {
  it("copies what a trackpad drag selected in the terminal", async () => {
    const { term, typed } = await shown("hello world");
    drag(term, 0, 5);
    expect(term.getSelection()).toBe("hello");
    textarea(term).focus();

    const key = press(textarea(term), cmdC);
    expect(writeText.mock.calls).toEqual([["hello"]]);
    expect(key.defaultPrevented).toBe(true);
    // The selection stays, as the keys sheet's copy leaves it.
    expect(term.getSelection()).toBe("hello");
    expect(await sentBefore(term, typed)).toBe("");
  });

  it("copies what a long-press selected over the grid, nothing focused", async () => {
    const { term, typed } = await shown("hello world");
    textarea(term).blur();
    selectInLayer(term, 6, 5);

    const key = press(document.body, cmdC);
    expect(writeText.mock.calls).toEqual([["world"]]);
    expect(key.defaultPrevented).toBe(true);
    expect(document.getSelection()?.toString()).toBe("world");
    expect(await sentBefore(term, typed)).toBe("");
  });

  it("copies the text over the grid once when the terminal is focused", async () => {
    const { term } = await shown("hello world");
    textarea(term).focus();
    selectInLayer(term, 0, 5);
    expect(document.activeElement).toBe(textarea(term));

    const key = press(textarea(term), cmdC);
    expect(writeText.mock.calls).toEqual([["hello"]]);
    expect(key.defaultPrevented).toBe(true);
  });

  it("copies once from the terminal whose text is selected, of two", async () => {
    const first = await shown("first one");
    const second = await shown("second one");
    textarea(first.term).blur();
    textarea(second.term).blur();
    selectInLayer(second.term, 0, 6);

    press(document.body, cmdC);
    expect(writeText.mock.calls).toEqual([["second"]]);
  });

  it("shows a copy the clipboard refused", async () => {
    writeText.mockImplementation(async () => {
      throw new Error("not allowed");
    });
    const { term } = await shown("hello world");
    drag(term, 0, 5);
    textarea(term).focus();

    press(textarea(term), cmdC);
    await vi.waitFor(() =>
      expect(clipboardFailure()).toEqual({
        action: "copy",
        reason: "not allowed",
      }),
    );
  });

  it("with nothing selected, writes nothing and leaves the key to WebKit", async () => {
    const { term, typed } = await shown("hello world");
    textarea(term).focus();

    const onTerminal = press(textarea(term), cmdC);
    expect(onTerminal.defaultPrevented).toBe(false);
    textarea(term).blur();
    const onPage = press(document.body, cmdC);
    expect(onPage.defaultPrevented).toBe(false);
    expect(writeText).not.toHaveBeenCalled();
    expect(await sentBefore(term, typed)).toBe("");
  });

  it("Ctrl+C still interrupts the shell, with a selection and without", async () => {
    const { term, typed } = await shown("hello world");
    textarea(term).focus();
    press(textarea(term), ctrlC);

    drag(term, 0, 5);
    expect(term.getSelection()).toBe("hello");
    press(textarea(term), ctrlC);

    selectInLayer(term, 6, 5);
    press(textarea(term), ctrlC);

    await vi.waitFor(() => expect(typed().join("")).toBe("\x03\x03\x03"));
    expect(writeText).not.toHaveBeenCalled();
  });

  it("is the phone's alone: on the desktop build WebKit's Copy keeps it", async () => {
    vi.stubEnv("MODE", "test");
    const { term } = await shown("hello world");
    expect(term.element?.querySelector(`.${TEXT_LAYER_CLASS}`)).toBeNull();
    drag(term, 0, 5);
    expect(term.getSelection()).toBe("hello");
    textarea(term).focus();

    const key = press(textarea(term), cmdC);
    expect(key.defaultPrevented).toBe(false);
    expect(writeText).not.toHaveBeenCalled();
    expect(ipc.commands()).not.toContain("plugin:clipboard-manager|write_text");
  });
});
