// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";
import {
  saveActiveEditor,
  saveShortcutYieldsToTerminal,
} from "@/modules/editor/lib/saveShortcut";

function editor(dirty: boolean) {
  return { needsSave: () => dirty, save: vi.fn(async () => true) };
}

describe("the save shortcut", () => {
  it("saves a dirty active editor through its own save", async () => {
    const e = editor(true);
    await expect(saveActiveEditor(e)).resolves.toBe(true);
    expect(e.save).toHaveBeenCalledTimes(1);
  });

  it("a clean editor still goes through its save, which decides", async () => {
    const e = editor(false);
    await expect(saveActiveEditor(e)).resolves.toBe(true);
    expect(e.save).toHaveBeenCalledTimes(1);
  });

  it("an unexpected save error resolves false instead of escaping", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const e = { save: vi.fn(async () => Promise.reject(new Error("boom"))) };
    await expect(saveActiveEditor(e)).resolves.toBe(false);
    expect(error).toHaveBeenCalledWith("[save]", new Error("boom"));
    error.mockRestore();
  });

  it("is a quiet no-op with no editor", () => {
    expect(saveActiveEditor(undefined)).toBeNull();
    expect(saveActiveEditor(null)).toBeNull();
  });

  it("macOS keeps Cmd+S from the terminal", () => {
    const term = document.createElement("div");
    term.className = "xterm";
    const input = document.createElement("textarea");
    term.append(input);
    expect(saveShortcutYieldsToTerminal(input, true)).toBe(false);
  });

  it("elsewhere a focused terminal keeps Ctrl+S", () => {
    const term = document.createElement("div");
    term.className = "xterm";
    const input = document.createElement("textarea");
    term.append(input);
    expect(saveShortcutYieldsToTerminal(input, false)).toBe(true);
    expect(
      saveShortcutYieldsToTerminal(document.createElement("div"), false),
    ).toBe(false);
  });
});
