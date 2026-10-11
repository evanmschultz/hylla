// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  keyHandlerOf,
  mountSession,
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

// Tauri's clipboard plugin, across IPC: what the native clipboard answers.
const clipboard = { read: (): unknown => "" };
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
const answer = shells.answering((cmd) => {
  if (cmd === "plugin:clipboard-manager|read_text") return clipboard.read();
  throw new Error(`unexpected ${cmd}`);
});
ipc.reset(answer);

installTerminalHost();
recordKeyHandlers();
const session = await import("./useTerminalSession");
const { NO_TEXT_ON_CLIPBOARD, clipboardFailure, dismissClipboardFailure } =
  await import("./terminalClipboard");

beforeEach(() => {
  ipc.reset(answer);
  dismissClipboardFailure();
});
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
});

let nextLeaf = 1;
/** A terminal tab on screen, its shell open and nothing sent since. */
async function open() {
  const tab = await mountSession(nextLeaf++);
  ipc.calls.length = 0;
  return {
    keyHandler: keyHandlerOf(tab.term),
    typed: () => shells.typed(tab.pty),
  };
}

const cmdV = () =>
  new KeyboardEvent("keydown", {
    metaKey: true,
    key: "v",
    code: "KeyV",
    cancelable: true,
  });

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("Cmd+V in the Mac desktop app", () => {
  it("pastes what the native clipboard holds", async () => {
    clipboard.read = () => "HYLLA-MARKER";
    const term = await open();
    const e = cmdV();
    expect(term.keyHandler(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(term.typed()).toEqual(["HYLLA-MARKER"]));
  });

  it("sends an empty paste for an image, so Claude Code fetches it", async () => {
    clipboard.read = () => {
      throw NO_TEXT_ON_CLIPBOARD;
    };
    const term = await open();
    term.keyHandler(cmdV());
    await vi.waitFor(() => expect(term.typed()).toEqual([""]));
    expect(clipboardFailure()).toBeNull();
  });

  it("pastes nothing when the read fails, and shows why", async () => {
    clipboard.read = () => {
      throw "clipboard busy";
    };
    const term = await open();
    term.keyHandler(cmdV());
    await vi.waitFor(() =>
      expect(clipboardFailure()?.reason).toBe("clipboard busy"),
    );
    await settle();
    // Control: the native clipboard was asked.
    expect(ipc.commands()).toEqual(["plugin:clipboard-manager|read_text"]);
    expect(term.typed()).toEqual([]);
  });

  it("the phone build leaves Cmd+V to WebKit's own paste", async () => {
    vi.stubEnv("MODE", "mobile");
    const term = await open();
    const e = cmdV();
    expect(term.keyHandler(e)).toBe(true);
    expect(e.defaultPrevented).toBe(false);
    await settle();
    expect(ipc.commands()).toEqual([]);
  });
});
