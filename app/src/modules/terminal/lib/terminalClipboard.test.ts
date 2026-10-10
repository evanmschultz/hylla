// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DesktopIpc } from "../terminalBoundary.test-support";
import {
  clipboardFailure,
  dismissClipboardFailure,
  NO_TEXT_ON_CLIPBOARD,
  readTerminalClipboard,
  writeTerminalClipboard,
} from "./terminalClipboard";

// The plugin is Tauri's, across IPC: the true boundary of this module. What
// the native clipboard answers to a read and a write.
const native = {
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
};
const ipc = new DesktopIpc().install();
const answer = (cmd: string, args: unknown) => {
  if (cmd === "plugin:clipboard-manager|read_text") return native.readText();
  if (cmd === "plugin:clipboard-manager|write_text") {
    return native.writeText((args as { text: string }).text);
  }
  throw new Error(`unexpected ${cmd}`);
};

const web = {
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
};

/** The desktop app's web view: Tauri's IPC is there, as installed above. */
function desktopApp() {
  expect(
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__,
  ).toBeDefined();
}

/** A page served to a plain browser: no Tauri IPC at all. */
function browserPreview() {
  vi.stubGlobal("__TAURI_INTERNALS__", undefined);
}

beforeEach(() => {
  vi.resetAllMocks();
  ipc.reset(answer);
  dismissClipboardFailure();
  vi.stubGlobal("navigator", { clipboard: web });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("the desktop app's terminal clipboard", () => {
  it("reads and writes the native clipboard, never the web one", async () => {
    desktopApp();
    native.readText.mockResolvedValue("external copy");
    native.writeText.mockResolvedValue();
    await expect(readTerminalClipboard()).resolves.toBe("external copy");
    await expect(writeTerminalClipboard("selection")).resolves.toBe(true);
    expect(native.writeText).toHaveBeenCalledWith("selection");
    expect(web.readText).not.toHaveBeenCalled();
    expect(web.writeText).not.toHaveBeenCalled();
    expect(clipboardFailure()).toBeNull();
  });

  it("reads a clipboard holding only an image as empty, and says nothing", async () => {
    desktopApp();
    native.readText.mockRejectedValue(NO_TEXT_ON_CLIPBOARD);
    await expect(readTerminalClipboard()).resolves.toBe("");
    expect(clipboardFailure()).toBeNull();
  });

  it("shows a failed read and pastes nothing", async () => {
    desktopApp();
    native.readText.mockRejectedValue("clipboard busy");
    await expect(readTerminalClipboard()).resolves.toBeNull();
    expect(clipboardFailure()).toEqual({
      action: "paste",
      reason: "clipboard busy",
    });
    expect(web.readText).not.toHaveBeenCalled();
  });

  it("clears a shown read failure once a read works", async () => {
    desktopApp();
    native.readText.mockRejectedValueOnce("clipboard busy");
    await readTerminalClipboard();
    native.readText.mockResolvedValue("retry");
    await expect(readTerminalClipboard()).resolves.toBe("retry");
    expect(clipboardFailure()).toBeNull();
  });

  it("shows a failed write", async () => {
    desktopApp();
    native.writeText.mockRejectedValue("clipboard busy");
    await expect(writeTerminalClipboard("text")).resolves.toBe(false);
    expect(clipboardFailure()).toEqual({
      action: "copy",
      reason: "clipboard busy",
    });
  });
});

describe("the phone and the browser preview", () => {
  it("the phone build reads the web clipboard: its shell has no plugin", async () => {
    desktopApp();
    vi.stubEnv("MODE", "mobile");
    web.readText.mockResolvedValue("web");
    await expect(readTerminalClipboard()).resolves.toBe("web");
    expect(native.readText).not.toHaveBeenCalled();
  });

  it("shows the web view's refusal instead of reading it as empty", async () => {
    vi.stubEnv("MODE", "mobile");
    // WebKit's DOMException is an Error, as WebIDL has it; jsdom's is not.
    web.readText.mockRejectedValue(
      Object.assign(new Error("The request is not allowed"), {
        name: "NotAllowedError",
      }),
    );
    await expect(readTerminalClipboard()).resolves.toBeNull();
    expect(clipboardFailure()).toEqual({
      action: "paste",
      reason: "The request is not allowed",
    });
  });

  it("a browser preview uses the web clipboard", async () => {
    browserPreview();
    web.writeText.mockResolvedValue();
    await expect(writeTerminalClipboard("preview")).resolves.toBe(true);
    expect(web.writeText).toHaveBeenCalledWith("preview");
    expect(native.writeText).not.toHaveBeenCalled();
    expect(ipc.commands()).toEqual([]);
  });
});
