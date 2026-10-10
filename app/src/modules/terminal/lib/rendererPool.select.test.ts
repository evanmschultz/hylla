// @vitest-environment jsdom

import type { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  drawnWithWebgl,
  installTerminalHost,
  keyHandlerOf,
  layOutCells,
  mountSession,
  parsed,
  recordKeyHandlers,
} from "../terminalBoundary.test-support";
import { TEXT_LAYER_CLASS } from "./textLayer";

// The Mac desktop app's own terminals: the renderer pool's real xterm, its
// real options and key handler. xterm reads the platform once, at import, and
// takes any page with a titled `process` for Node, a platform with no Mac; the
// title is put back once xterm has looked.
const processTitle = vi.hoisted(() => {
  for (const [key, value] of [
    ["platform", "MacIntel"],
    [
      "userAgent",
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
    ],
  ]) {
    Object.defineProperty(window.navigator, key, { configurable: true, value });
  }
  const title = Object.getOwnPropertyDescriptor(process, "title");
  Reflect.deleteProperty(process, "title");
  return title;
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// Tauri's clipboard plugin, across IPC: what the native clipboard was given.
let copied: string[] = [];
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
const answer = shells.answering((cmd, args) => {
  if (cmd === "plugin:clipboard-manager|write_text") {
    copied.push(String((args as { text?: unknown }).text));
    return null;
  }
  throw new Error(`unexpected ${cmd}`);
});
ipc.reset(answer);

installTerminalHost();
recordKeyHandlers();
const session = await import("./useTerminalSession");
if (processTitle) Object.defineProperty(process, "title", processTitle);

const CELL = { width: 8, height: 16 };

beforeAll(() => layOutCells(CELL));
afterEach(() => {
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  copied = [];
});

let nextLeaf = 1;

/** A Mac terminal on screen showing `text`, a program holding the mouse. */
async function heldMouse(text: string) {
  const tab = await mountSession(nextLeaf++);
  const term = tab.term;
  drawnWithWebgl(term, 1);
  // What Claude Code asks for: every button, reported SGR-style.
  shells.output(tab.pty, `${text}\x1b[?1002h\x1b[?1006h`);
  await parsed(term);
  ipc.calls.length = 0;
  return { term, typed: () => shells.typed(tab.pty) };
}

/** A primary-button drag across row 0, from column `from` to `to`. */
function drag(term: Terminal, from: number, to: number, mods: MouseEventInit) {
  const screen = term.element?.querySelector(".xterm-screen");
  if (!screen) throw new Error("no screen");
  const at = (col: number) => ({
    clientX: col * CELL.width + 1,
    clientY: CELL.height / 2,
    ...mods,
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

/** What WebKit's copy event, fired at the focused terminal, comes back with. */
function copiedByWebKit(term: Terminal): string | null {
  let text: string | null = null;
  const e = new Event("copy", { bubbles: true, cancelable: true });
  Object.defineProperty(e, "clipboardData", {
    value: {
      setData: (type: string, value: string) => {
        if (type === "text/plain") text = value;
      },
    },
  });
  term.textarea?.dispatchEvent(e);
  return e.defaultPrevented ? text : null;
}

const cmdC = () =>
  new KeyboardEvent("keydown", {
    metaKey: true,
    key: "c",
    code: "KeyC",
    cancelable: true,
  });

describe("selecting while a program holds the mouse, on a Mac", () => {
  it("a plain drag goes to the program and selects nothing", async () => {
    const { term, typed } = await heldMouse("hello world");
    // The phone's text over the grid is the phone's alone: here the mouse
    // selects on the grid itself.
    expect(term.element?.querySelector(`.${TEXT_LAYER_CLASS}`)).toBeNull();
    drag(term, 0, 5, {});
    expect(term.hasSelection()).toBe(false);
    // Control: the program was sent the press, as SGR mouse reports.
    expect(typed().join("")).toContain("\x1b[<0;1;1M");
  });

  it("an Option-drag selects, and Cmd+C copies it", async () => {
    const { term, typed } = await heldMouse("hello world");
    drag(term, 0, 5, { altKey: true });
    expect(term.getSelection()).toBe("hello");
    expect(typed()).toEqual([]);

    // Cmd+C is WebKit's: the key goes on to the Edit menu's Copy, which fires
    // the page's copy event, and xterm answers it with the selection.
    const key = cmdC();
    expect(keyHandlerOf(term)(key)).toBe(true);
    expect(key.defaultPrevented).toBe(false);
    expect(copiedByWebKit(term)).toBe("hello");
    expect(copied).toEqual([]);
  });
});
