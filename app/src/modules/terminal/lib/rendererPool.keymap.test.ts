// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  keyHandlerOf,
  mountSession,
  parsed,
  recordKeyHandlers,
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
recordKeyHandlers();
const session = await import("./useTerminalSession");

beforeEach(() => ipc.reset(shells.answering()));
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
});

let nextLeaf = 1;
/** A terminal tab on screen, its shell open. */
const open = () => mountSession(nextLeaf++);

const optRight = () =>
  new KeyboardEvent("keydown", {
    altKey: true,
    key: "ArrowRight",
    code: "ArrowRight",
    cancelable: true,
    bubbles: true,
  });

describe("Opt+Arrow in a terminal", () => {
  // The key goes the way a person's does: onto xterm's textarea, through its
  // key handling and the app's, into the session and across to the shell.
  it("reaches the shell as a word jump, and only the shell it was typed in", async () => {
    const tab = await open();
    const other = await open();
    const textarea = tab.term.textarea;
    if (!textarea) throw new Error("xterm made no textarea");
    textarea.dispatchEvent(optRight());
    await vi.waitFor(() => expect(shells.typed(tab.pty)).toEqual(["\x1bf"]));
    expect(shells.typed(other.pty)).toEqual([]);
  });

  it("hands the native key to a full-screen program", async () => {
    const tab = await open();
    // What a full-screen program prints as it starts.
    shells.output(tab.pty, "\x1b[?1049h");
    await parsed(tab.term);
    expect(tab.term.buffer.active.type).toBe("alternate");
    expect(keyHandlerOf(tab.term)(optRight())).toBe(true);
    expect(shells.typed(tab.pty)).toEqual([]);
  });
});

const space = () =>
  new KeyboardEvent("keydown", { key: " ", code: "Space", cancelable: true });

// Wiring only; phoneTyping.test.ts drives a real xterm through the taps.
describe("the pool's key handler and the phone's typing", () => {
  it("the phone build types a space from its keydown and cancels it", async () => {
    vi.stubEnv("MODE", "mobile");
    const tab = await open();
    const e = space();
    expect(keyHandlerOf(tab.term)(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(shells.typed(tab.pty)).toEqual([" "]));
  });

  it("the desktop leaves the space to xterm, as before", async () => {
    vi.stubEnv("MODE", "production");
    const tab = await open();
    const e = space();
    expect(keyHandlerOf(tab.term)(e)).toBe(true);
    expect(e.defaultPrevented).toBe(false);
    expect(shells.typed(tab.pty)).toEqual([]);
  });
});
