// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  KEYSTROKE_SCRIPT,
  typeLikeAKeyboard,
} from "../../../../tests/real-app/keystroke";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
} from "../terminalBoundary.test-support";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// Before the session module loads: it subscribes to the desktop as it does.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");

beforeEach(() => ipc.reset(shells.answering()));
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

let nextLeaf = 1;

/**
 * The terminal's own input, focused in the page: the textarea xterm reads
 * every key from.
 */
async function terminalInput() {
  const container = document.createElement("div");
  document.body.append(container);
  const tab = await mountSession(nextLeaf++, { container });
  const textarea = tab.term.textarea;
  if (!textarea) throw new Error("xterm made no textarea");
  textarea.focus();
  expect(document.activeElement).toBe(textarea);
  return { textarea, pty: tab.pty };
}

/**
 * What the in-app WebDriver (tauri-plugin-wdio-webdriver 1.4.0,
 * `dispatch_regular_key` in src/platform/executor.rs) does for one key of an
 * action chain: a keydown whose keyCode is the CHARACTER's code, then, whether
 * or not the page cancelled that keydown, the text appended and an `input`
 * event; no keypress. A browser never sends text after a cancelled keydown,
 * so this is the driver's own shape, kept here to show what it does to xterm.
 */
function driverKeystroke(target: HTMLTextAreaElement, ch: string): void {
  const code = /[a-z]/i.test(ch) ? `Key${ch.toUpperCase()}` : ch;
  const key = ch.charCodeAt(0);
  const init = { key: ch, code, keyCode: key, which: key, bubbles: true };
  target.dispatchEvent(
    new KeyboardEvent("keydown", { ...init, cancelable: true }),
  );
  target.value += ch;
  target.dispatchEvent(
    new InputEvent("input", {
      bubbles: true,
      cancelable: true,
      inputType: "insertText",
      data: ch,
    }),
  );
  target.dispatchEvent(new KeyboardEvent("keyup", init));
}

describe("a key typed into a desktop terminal reaches the shell once", () => {
  // The order WebKit sends for a person's keystroke: keydown with the key's
  // own code, then keypress and the text's input only while nothing cancelled
  // the step before. xterm cancels the keydown it turns into text.
  it("a keyboard's 'a' writes 'a' once", async () => {
    const { textarea, pty } = await terminalInput();
    typeLikeAKeyboard(textarea, "a");
    await vi.waitFor(() => expect(shells.typed(pty)).toEqual(["a"]));
    // Nothing more arrives after the first write.
    await new Promise((r) => setTimeout(r, 50));
    expect(shells.typed(pty)).toEqual(["a"]);
  });

  it("a keyboard's line of letters, capitals, digits and signs arrives as typed", async () => {
    const { textarea, pty } = await terminalInput();
    const line = "echo Hi 42 -n ./a_b;";
    typeLikeAKeyboard(textarea, line);
    await vi.waitFor(() => expect(shells.typed(pty).join("")).toBe(line));
    await new Promise((r) => setTimeout(r, 50));
    expect(shells.typed(pty).join("")).toBe(line);
  });

  // The WebDriver helper sends the script's source into the page, where it
  // runs with nothing from this module around it.
  it("the script WebDriver's keys() sends writes each key once", async () => {
    const { pty } = await terminalInput();
    new Function(KEYSTROKE_SCRIPT)("ab");
    await vi.waitFor(() => expect(shells.typed(pty).join("")).toBe("ab"));
    await new Promise((r) => setTimeout(r, 50));
    expect(shells.typed(pty)).toEqual(["a", "b"]);
  });

  // Why the lane's WebDriver helper does not use the driver's own key
  // actions on a terminal: xterm writes once from the keydown and again from
  // the input the driver sends after it.
  it("the driver's own key action writes 'a' twice", async () => {
    const { textarea, pty } = await terminalInput();
    driverKeystroke(textarea, "a");
    await vi.waitFor(() => expect(shells.typed(pty)).toEqual(["a", "a"]));
  });
});

describe("typeLikeAKeyboard in a plain text box", () => {
  // The same helper types into the app's other text boxes, where nothing
  // cancels the keydown and the text lands at the caret.
  it("inserts each key at the caret and announces it", () => {
    const box = document.createElement("textarea");
    document.body.append(box);
    box.value = "ac";
    box.setSelectionRange(1, 1);
    const seen: string[] = [];
    box.addEventListener("input", (e) =>
      seen.push((e as InputEvent).data ?? ""),
    );
    typeLikeAKeyboard(box, "bB");
    expect(box.value).toBe("abBc");
    expect(seen).toEqual(["b", "B"]);
    box.remove();
  });
});
