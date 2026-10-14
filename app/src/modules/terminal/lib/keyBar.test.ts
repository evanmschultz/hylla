import { afterEach, describe, expect, it } from "vitest";
import {
  applyTypedModifiers,
  armModifiers,
  type ChordContext,
  type ChordMods,
  chordAction,
  ctrlChord,
  getModifiers,
  NO_MODS,
  pasteBytes,
  resetModifiers,
  tapModifier,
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

describe("ctrlChord", () => {
  it("maps letters to C0 and refuses multi-char input", () => {
    expect(ctrlChord("c")).toBe("\x03");
    expect(ctrlChord("C")).toBe("\x03");
    expect(ctrlChord(" ")).toBe("\x00");
    expect(ctrlChord("?")).toBe("\x7f");
    expect(ctrlChord("1")).toBeNull();
    expect(ctrlChord("ab")).toBeNull();
  });
});

describe("chordAction", () => {
  it("arrows follow DECCKM; Ctrl+Esc and Tab pass through", () => {
    const pc: ChordContext = { ...TUI, desktopIsMac: false };
    expect(sent(NO_MODS, "up", pc)).toBe("\x1b[A");
    expect(sent(NO_MODS, "up", { ...pc, applicationCursor: true })).toBe(
      "\x1bOA",
    );
    expect(sent(mods("ctrl"), "left", { ...pc, applicationCursor: true })).toBe(
      "\x1b[1;5D",
    );
    expect(sent(mods("ctrl"), "esc", pc)).toBe("\x1b");
    expect(sent(NO_MODS, "tab", pc)).toBe("\t");
  });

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
      why: "Control has no code for 1.",
    });
  });

  const APP_CURSOR: ChordContext = { ...TUI, applicationCursor: true };

  /**
   * The keys the sheet adds, each with the bytes the desktop's own terminal
   * (xterm 6.0.0, `common/input/Keyboard.ts`, plus the prompt rewrites in
   * `keymap.ts`) sends for the same key pressed on the Mac.
   */
  it.each<[string, ChordMods, string, ChordContext, string]>([
    ["Home", NO_MODS, "home", TUI, "\x1b[H"],
    ["Home, application cursor", NO_MODS, "home", APP_CURSOR, "\x1bOH"],
    ["Home at a Mac prompt", NO_MODS, "home", SHELL, "\x1bOH"],
    ["End", NO_MODS, "end", TUI, "\x1b[F"],
    ["End, application cursor", NO_MODS, "end", APP_CURSOR, "\x1bOF"],
    ["End at a Mac prompt", NO_MODS, "end", SHELL, "\x1bOF"],
    ["Control+Home", mods("ctrl"), "home", TUI, "\x1b[1;5H"],
    ["Control+Home at a prompt", mods("ctrl"), "home", SHELL, "\x1b[1;5H"],
    ["Control+End", mods("ctrl"), "end", APP_CURSOR, "\x1b[1;5F"],
    ["Shift+Home", mods("shift"), "home", TUI, "\x1b[1;2H"],
    ["Page Up", NO_MODS, "pageup", TUI, "\x1b[5~"],
    ["Page Down", NO_MODS, "pagedown", TUI, "\x1b[6~"],
    ["Control+Page Up", mods("ctrl"), "pageup", TUI, "\x1b[5;5~"],
    [
      "Control+Option+Page Down",
      mods("ctrl", "alt"),
      "pagedown",
      TUI,
      "\x1b[6;7~",
    ],
    ["Option+Page Up", mods("alt"), "pageup", TUI, "\x1b[5~"],
    ["Forward Delete", NO_MODS, "delete", TUI, "\x1b[3~"],
    ["Forward Delete at a prompt", NO_MODS, "delete", SHELL, "\x1b[3~"],
    ["Control+Forward Delete", mods("ctrl"), "delete", TUI, "\x1b[3;5~"],
    ["Option+Forward Delete", mods("alt"), "delete", TUI, "\x1bd"],
    ["Command+Forward Delete", mods("cmd"), "delete", SHELL, "\x0b"],
    ["F1", NO_MODS, "f1", TUI, "\x1bOP"],
    ["F2", NO_MODS, "f2", TUI, "\x1bOQ"],
    ["F3", NO_MODS, "f3", TUI, "\x1bOR"],
    ["F4", NO_MODS, "f4", TUI, "\x1bOS"],
    ["F5", NO_MODS, "f5", TUI, "\x1b[15~"],
    ["F6", NO_MODS, "f6", TUI, "\x1b[17~"],
    ["F7", NO_MODS, "f7", TUI, "\x1b[18~"],
    ["F8", NO_MODS, "f8", TUI, "\x1b[19~"],
    ["F9", NO_MODS, "f9", TUI, "\x1b[20~"],
    ["F10", NO_MODS, "f10", TUI, "\x1b[21~"],
    ["F11", NO_MODS, "f11", TUI, "\x1b[23~"],
    ["F12", NO_MODS, "f12", TUI, "\x1b[24~"],
    ["Shift+F1", mods("shift"), "f1", TUI, "\x1b[1;2P"],
    ["Control+F5", mods("ctrl"), "f5", TUI, "\x1b[15;5~"],
    ["Shift+F12", mods("shift"), "f12", TUI, "\x1b[24;2~"],
  ])("%s sends what the desktop sends", (_, m, key, ctx, want) => {
    expect(sent(m, key, ctx)).toBe(want);
  });

  /**
   * The chords the sheet's own Enter, Backspace and Space are for, each with
   * the bytes the Mac's own terminal sends for it: Command Delete clears the
   * line (End, then Ctrl+U, `keymap.ts`) at a prompt and in a full-screen
   * program alike; Option Delete takes the word behind at a prompt and is
   * xterm's ESC DEL in a full-screen program, which reads it itself.
   */
  it.each<[string, ChordMods, string, ChordContext, string]>([
    [
      "Command+Backspace at a prompt",
      mods("cmd"),
      "backspace",
      SHELL,
      "\x1bOF\x15",
    ],
    [
      "Command+Backspace in a full-screen program",
      mods("cmd"),
      "backspace",
      TUI,
      "\x1bOF\x15",
    ],
    ["Option+Backspace at a prompt", mods("alt"), "backspace", SHELL, "\x17"],
    [
      "Option+Backspace in a full-screen program",
      mods("alt"),
      "backspace",
      TUI,
      "\x1b\x7f",
    ],
    ["Backspace", NO_MODS, "backspace", SHELL, "\x7f"],
    ["Control+Backspace", mods("ctrl"), "backspace", TUI, "\b"],
    ["Enter", NO_MODS, "enter", SHELL, "\r"],
    ["Shift+Enter", mods("shift"), "enter", SHELL, "\x1b\r"],
    ["Option+Enter", mods("alt"), "enter", SHELL, "\x1b\r"],
    ["Space", NO_MODS, "space", SHELL, " "],
    ["Option+Space", mods("alt"), "space", TUI, "\x1b "],
    ["Control+C", mods("ctrl"), "c", SHELL, "\x03"],
    ["Insert", NO_MODS, "insert", TUI, "\x1b[2~"],
    ["Option+Insert", mods("alt"), "insert", TUI, "\x1b[2~"],
    ["|", NO_MODS, "|", SHELL, "|"],
    ["/", NO_MODS, "/", SHELL, "/"],
    ["-", NO_MODS, "-", SHELL, "-"],
    ["~", NO_MODS, "~", SHELL, "~"],
    ["`", NO_MODS, "`", SHELL, "`"],
    ["\\", NO_MODS, "\\", SHELL, "\\"],
    ["Option+|", mods("alt"), "|", TUI, "\x1b|"],
    ["Shift+/", mods("shift"), "/", TUI, "/"],
    ["Control+\\", mods("ctrl"), "\\", TUI, "\x1c"],
  ])("%s sends what the desktop sends", (_, m, key, ctx, want) => {
    expect(sent(m, key, ctx)).toBe(want);
  });

  it("Insert with Control or Shift is the desktop's copy and paste, so it sends nothing", () => {
    for (const m of [mods("ctrl"), mods("shift")]) {
      expect(chordAction(m, "insert", TUI)).toEqual({
        kind: "none",
        why: "The desktop keeps this for copy and paste.",
      });
    }
    expect(sent(mods("cmd"), "insert")).toBe("none");
  });

  it("Control with a symbol that has no control code says so", () => {
    for (const c of ["|", "/", "-", "~", "`"]) {
      expect(chordAction(mods("ctrl"), c, TUI)).toEqual({
        kind: "none",
        why: `Control has no code for ${c}.`,
      });
    }
  });

  it("Shift+Page Up only scrolls the desktop, so it sends nothing", () => {
    expect(chordAction(mods("shift"), "pageup", TUI)).toEqual({
      kind: "none",
      why: "Shift with this key only scrolls the desktop.",
    });
  });

  it("a Command chord on a new key is the Mac's, never the terminal's", () => {
    for (const key of ["home", "end", "pageup", "f1", "f12"]) {
      expect(sent(mods("cmd"), key)).toBe("none");
    }
  });
});

describe("modifiers held for the next typed key", () => {
  /**
   * The sheet has no Return, Delete or space bar: the phone's keyboard has
   * them. A chord with one is the modifier held on the sheet and the key
   * typed there, and it must send what the sheet's own key sent.
   */
  it.each<
    [
      string,
      Partial<Record<"ctrl" | "alt" | "shift", boolean>>,
      string,
      ChordContext,
      string,
    ]
  >([
    ["Shift+Return", { shift: true }, "\r", TUI, "\x1b\r"],
    ["Option+Return", { alt: true }, "\r", TUI, "\x1b\r"],
    ["Control+Space", { ctrl: true }, " ", TUI, "\x00"],
    ["Control+Delete", { ctrl: true }, "\x7f", TUI, "\b"],
    ["Option+Delete at a Mac prompt", { alt: true }, "\x7f", SHELL, "\x17"],
    ["Control+C", { ctrl: true }, "c", TUI, "\x03"],
    ["Shift+c", { shift: true }, "c", TUI, "C"],
  ])("%s", (_, held, typed, ctx, want) => {
    armModifiers({ ctrl: false, alt: false, shift: false, ...held }, () => ctx);
    expect(applyTypedModifiers(typed)).toBe(want);
    // One key only: the next is typed as it is.
    expect(applyTypedModifiers(typed)).toBe(typed);
  });

  it("a word the keyboard inserts whole is never read as a key's name", () => {
    armModifiers({ ctrl: true, alt: false, shift: false }, () => TUI);
    expect(applyTypedModifiers("esc")).toBe("esc");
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
});
