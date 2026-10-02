import { afterEach, describe, expect, it } from "vitest";
import {
  applyTypedModifiers,
  type ChordContext,
  type ChordMods,
  chordAction,
  getModifiers,
  NO_MODS,
  pasteBytes,
  resetModifiers,
  tapModifier,
  wordAt,
} from "./keyBar";

afterEach(resetModifiers);

const mods = (...held: (keyof ChordMods)[]): ChordMods => ({
  ...NO_MODS,
  ...Object.fromEntries(held.map((m) => [m, true])),
});

/** A full-screen program on a Mac: Claude Code, as the phone meets it. */
const TUI: ChordContext = {
  applicationCursor: false,
  altScreen: true,
  desktopIsMac: true,
};
/** A shell prompt on the same Mac. */
const SHELL: ChordContext = { ...TUI, altScreen: false };

const sent = (m: ChordMods, key: string, ctx: ChordContext = TUI) => {
  const action = chordAction(m, key, ctx);
  return action.kind === "bytes" ? action.data : action.kind;
};

describe("chordAction", () => {
  it("encodes Shift-Tab, Alt and Ctrl+Alt the way xterm does", () => {
    expect(sent(mods("shift"), "tab")).toBe("\x1b[Z");
    expect(sent(mods("alt"), "left")).toBe("\x1b[1;3D");
    expect(sent(mods("ctrl", "alt"), "up")).toBe("\x1b[1;7A");
    expect(sent(mods("alt"), "esc")).toBe("\x1b\x1b");
    expect(sent(mods("shift"), "up")).toBe("\x1b[1;2A");
  });

  it("sends the control codes a terminal is interrupted and ended with", () => {
    expect(sent(mods("ctrl"), "c")).toBe("\x03");
    expect(sent(mods("ctrl"), "d")).toBe("\x04");
    expect(sent(mods("ctrl", "shift"), "c")).toBe("\x03");
    expect(sent(mods("ctrl", "alt"), "c")).toBe("\x1b\x03");
    expect(sent(mods("ctrl"), "space")).toBe("\x00");
    expect(sent(mods("shift"), "c")).toBe("C");
  });

  it("an unmodified arrow follows the program's cursor-key mode", () => {
    expect(sent(NO_MODS, "up")).toBe("\x1b[A");
    expect(sent(NO_MODS, "up", { ...TUI, applicationCursor: true })).toBe(
      "\x1bOA",
    );
  });

  it("Shift-Enter is a new line in an agent's prompt, as on the desktop", () => {
    expect(sent(NO_MODS, "enter")).toBe("\r");
    expect(sent(mods("shift"), "enter")).toBe("\x1b\r");
  });

  /**
   * A Mac's Cmd chords are its own menus: a terminal is never sent Cmd+D or
   * Cmd+W. The ones below are the whole set the desktop's own terminal turns
   * into bytes or a clipboard act, and the phone sends exactly those.
   */
  it("Cmd sends what the Mac's own terminal sends, and nothing else", () => {
    // Line start, line end and clear-the-line, as the desktop's keymap sends
    // them (`keymap.ts`): Home, End, and End then Ctrl+U.
    expect(sent(mods("cmd"), "left", SHELL)).toBe("\x1bOH");
    expect(sent(mods("cmd"), "right", SHELL)).toBe("\x1bOF");
    expect(sent(mods("cmd"), "backspace", SHELL)).toBe("\x1bOF\x15");
    // A Cmd chord has no encoding a program could read, so a full-screen
    // program is sent the same; an arrow Cmd means nothing on keeps xterm's
    // own Meta report.
    expect(sent(mods("cmd"), "left")).toBe("\x1bOH");
    expect(sent(mods("cmd"), "up")).toBe("\x1b[1;9A");
    expect(sent(mods("cmd"), "v")).toBe("paste");
    expect(sent(mods("cmd"), "c")).toBe("copy");
    for (const key of ["d", "w", "k", "tab", "enter", "esc", "space"]) {
      expect(chordAction(mods("cmd"), key, TUI)).toEqual({
        kind: "none",
        why: "The Mac keeps this shortcut.",
      });
    }
  });

  // Option on a Mac deletes a word at a prompt; elsewhere Ctrl does.
  it("word-delete follows the desktop's platform, never the phone's", () => {
    expect(sent(mods("alt"), "backspace", SHELL)).toBe("\x17");
    expect(
      sent(mods("ctrl"), "backspace", { ...SHELL, desktopIsMac: false }),
    ).toBe("\x17");
    expect(
      sent(mods("alt"), "backspace", { ...SHELL, desktopIsMac: false }),
    ).toBe("\x1b\x7f");
  });

  it("says why a chord has no code instead of sending the bare key", () => {
    expect(chordAction(mods("ctrl"), "1", TUI)).toEqual({
      kind: "none",
      why: "Ctrl has no code for 1.",
    });
  });
});

describe("keyBar", () => {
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
