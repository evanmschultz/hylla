import { afterEach, describe, expect, it } from "vitest";
import {
  applyTypedModifiers,
  barKeyBytes,
  getModifiers,
  pasteBytes,
  resetModifiers,
  tapModifier,
  wordAt,
} from "./keyBar";

afterEach(resetModifiers);

describe("keyBar", () => {
  it("encodes Shift-Tab, Alt and Ctrl+Alt the way xterm does", () => {
    expect(barKeyBytes("shift-tab", false, false)).toBe("\x1b[Z");
    expect(barKeyBytes("left", false, false, true)).toBe("\x1b[1;3D");
    expect(barKeyBytes("up", true, true, true)).toBe("\x1b[1;7A");
    expect(barKeyBytes("esc", false, false, true)).toBe("\x1b\x1b");
  });

  it("Alt one-shot prefixes ESC to the next typed key and releases", () => {
    tapModifier("alt");
    expect(applyTypedModifiers("b")).toBe("\x1bb");
    expect(getModifiers().alt).toBe("off");
    expect(applyTypedModifiers("b")).toBe("b");
  });

  it("paste normalises newlines to CR and brackets when the app asked", () => {
    expect(pasteBytes("a\nb\r\nc", false)).toBe("a\rb\rc");
    expect(pasteBytes("x", true)).toBe("\x1b[200~x\x1b[201~");
  });

  it("wordAt finds the run of non-space cells under a column", () => {
    expect(wordAt("git status --short", 6)).toEqual({ start: 4, length: 6 });
    expect(wordAt("git status", 3)).toBeNull();
    expect(wordAt("ab", 5)).toBeNull();
  });
});
