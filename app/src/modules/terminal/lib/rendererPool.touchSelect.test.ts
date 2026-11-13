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
afterEach(() => {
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
