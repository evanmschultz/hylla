import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clipboardFailure,
  dismissClipboardFailure,
  NO_TEXT_ON_CLIPBOARD,
  readTerminalClipboard,
  writeTerminalClipboard,
} from "./terminalClipboard";

// The plugin is Tauri's, across IPC: the true boundary of this module.
const native = vi.hoisted(() => ({
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => native);

const web = {
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
};

function desktopApp() {
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke: () => {} });
}

beforeEach(() => {
  vi.resetAllMocks();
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
    web.readText.mockRejectedValue(
      new DOMException("The request is not allowed", "NotAllowedError"),
    );
    await expect(readTerminalClipboard()).resolves.toBeNull();
    expect(clipboardFailure()).toEqual({
      action: "paste",
      reason: "The request is not allowed",
    });
  });

  it("a browser preview uses the web clipboard", async () => {
    web.writeText.mockResolvedValue();
    await expect(writeTerminalClipboard("preview")).resolves.toBe(true);
    expect(web.writeText).toHaveBeenCalledWith("preview");
    expect(native.writeText).not.toHaveBeenCalled();
  });
});
