import { terminalShellRewrite } from "./keymap";

const ARROW_FINAL: Record<"up" | "down" | "right" | "left", string> = {
  up: "A",
  down: "B",
  right: "C",
  left: "D",
};

/** Control byte for one typed character, or null when Ctrl has no C0 mapping for it. */
export function ctrlChord(data: string): string | null {
  if (data.length !== 1) return null;
  if (data === " ") return "\x00";
  if (data === "?") return "\x7f";
  const code = data.toUpperCase().charCodeAt(0);
  if (code >= 0x40 && code <= 0x5f) return String.fromCharCode(code & 0x1f);
  return null;
}

export type ChordMods = {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  /** Offered only when the desktop is a Mac. */
  cmd: boolean;
};

export const NO_MODS: ChordMods = {
  ctrl: false,
  alt: false,
  shift: false,
  cmd: false,
};

/**
 * A named key (`esc`, `tab`, `enter`, `backspace`, `space`, `up`, `down`,
 * `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `delete`, `f1` to
 * `f12`), or the one character a key types.
 */
export type ChordKey = string;

/** Keys xterm sends as `CSI <n> ~`, or `CSI <n> ; <mod> ~` with a modifier. */
const TILDE_CODE: Record<string, number> = {
  pageup: 5,
  pagedown: 6,
  delete: 3,
  f5: 15,
  f6: 17,
  f7: 18,
  f8: 19,
  f9: 20,
  f10: 21,
  f11: 23,
  f12: 24,
};

/** F1 to F4 are `SS3 <final>`, or `CSI 1 ; <mod> <final>` with a modifier. */
const SS3_FINAL: Record<string, string> = {
  f1: "P",
  f2: "Q",
  f3: "R",
  f4: "S",
};

export type ChordContext = {
  applicationCursor: boolean;
  /** A full-screen program reads native keys; a shell prompt gets readline's. */
  altScreen: boolean;
  /** The DESKTOP's platform, never the phone's: its keyboard is the model. */
  desktopIsMac: boolean;
};

/** What sending a chord does. `none` says why nothing can be sent. */
export type ChordAction =
  | { kind: "bytes"; data: string }
  | { kind: "paste" }
  | { kind: "copy" }
  | { kind: "none"; why: string };

/**
 * A terminal is sent bytes; a Mac keeps most Cmd chords for its own menus.
 * One line on a zoomed phone: the keys sheet holds one line for it, and a
 * second would push every key up from under the finger.
 */
const MAC_KEEPS = "The Mac keeps this shortcut.";
const SCROLLS_ONLY = "Shift with this key only scrolls the desktop.";

const ARROW_KEY = {
  up: "ArrowUp",
  down: "ArrowDown",
  left: "ArrowLeft",
  right: "ArrowRight",
} as const;

function isArrow(key: ChordKey): key is keyof typeof ARROW_KEY {
  return key === "up" || key === "down" || key === "left" || key === "right";
}

/** The desktop keymap's name for each key it may rewrite at a prompt. */
const REWRITTEN_KEY: Record<string, string> = {
  ...ARROW_KEY,
  backspace: "Backspace",
  home: "Home",
  end: "End",
  delete: "Delete",
};

/**
 * The bytes a desktop keyboard sends for a chord, by the rules the desktop's
 * own terminal uses: xterm's encoding (common/input/Keyboard.ts), with the
 * readline rewrites a shell prompt gets (`terminalShellRewrite`). A modifier
 * on an arrow forces the CSI `1;<mod+1>` form, else DECCKM picks SS3 over
 * CSI: Shift is bit 1, Alt 2, Ctrl 4, and Cmd 8, as xterm reports Meta.
 */
export function chordAction(
  mods: ChordMods,
  key: ChordKey,
  ctx: ChordContext,
): ChordAction {
  const bytes = (data: string): ChordAction => ({ kind: "bytes", data });
  const meta = mods.alt ? "\x1b" : "";
  const mod =
    1 +
    (mods.shift ? 1 : 0) +
    (mods.alt ? 2 : 0) +
    (mods.ctrl ? 4 : 0) +
    (mods.cmd ? 8 : 0);

  const named = REWRITTEN_KEY[key];
  if (named) {
    const rewrite = terminalShellRewrite(
      {
        key: named,
        code: named,
        altKey: mods.alt,
        ctrlKey: mods.ctrl,
        metaKey: mods.cmd,
      },
      { isMac: ctx.desktopIsMac, altScreen: ctx.altScreen },
    );
    // Shift is no part of a rewrite: with it the key keeps its own encoding.
    if (rewrite && !mods.shift) return bytes(rewrite);
  }

  if (isArrow(key)) {
    const final = ARROW_FINAL[key];
    if (mod > 1) return bytes(`\x1b[1;${mod}${final}`);
    return bytes(ctx.applicationCursor ? `\x1bO${final}` : `\x1b[${final}`);
  }
  if (key === "backspace") {
    return bytes(`${meta}${mods.ctrl ? "\b" : "\x7f"}`);
  }

  if (mods.cmd) {
    if (!mods.ctrl && !mods.alt && !mods.shift) {
      if (key === "v") return { kind: "paste" };
      if (key === "c") return { kind: "copy" };
    }
    return { kind: "none", why: MAC_KEEPS };
  }

  if (key === "home" || key === "end") {
    const final = key === "home" ? "H" : "F";
    if (mod > 1) return bytes(`\x1b[1;${mod}${final}`);
    return bytes(ctx.applicationCursor ? `\x1bO${final}` : `\x1b[${final}`);
  }
  if (key === "pageup" || key === "pagedown") {
    // xterm keeps Shift+Page Up for its own scrollback and reads Alt on
    // these keys only beside Ctrl; the desktop's terminal is that xterm.
    if (mods.shift) return { kind: "none", why: SCROLLS_ONLY };
    const code = TILDE_CODE[key];
    return bytes(mods.ctrl ? `\x1b[${code};${mod}~` : `\x1b[${code}~`);
  }
  const ss3 = SS3_FINAL[key];
  if (ss3) return bytes(mod > 1 ? `\x1b[1;${mod}${ss3}` : `\x1bO${ss3}`);
  const tilde = TILDE_CODE[key];
  if (tilde) return bytes(mod > 1 ? `\x1b[${tilde};${mod}~` : `\x1b[${tilde}~`);

  switch (key) {
    case "esc":
      return bytes(`${meta}\x1b`);
    case "tab":
      return bytes(mods.shift ? `${meta}\x1b[Z` : `${meta}\t`);
    case "enter":
      // Shift-Enter is a new line in an agent's prompt, as on the desktop.
      return bytes(mods.shift ? "\x1b\r" : `${meta}\r`);
    case "space":
      return bytes(`${meta}${mods.ctrl ? "\x00" : " "}`);
  }

  if ([...key].length !== 1) {
    return { kind: "none", why: "Pick one key to send." };
  }
  const typed = mods.shift ? key.toUpperCase() : key;
  if (mods.ctrl) {
    const control = ctrlChord(typed);
    if (control === null) {
      return { kind: "none", why: `Control has no code for ${typed}.` };
    }
    return bytes(`${meta}${control}`);
  }
  return bytes(`${meta}${typed}`);
}

/** Same bytes xterm's own paste produces, so a program sees one paste either way. */
export function pasteBytes(text: string, bracketed: boolean): string {
  const body = text.replace(/\r?\n/g, "\r");
  return bracketed ? `\x1b[200~${body}\x1b[201~` : body;
}

/** Word under a column, as xterm `select()` wants it; null on whitespace. */
export function wordAt(
  line: string,
  col: number,
): { start: number; length: number } | null {
  const isWord = (c: string | undefined) => c !== undefined && /\S/.test(c);
  if (!isWord(line[col])) return null;
  let start = col;
  while (start > 0 && isWord(line[start - 1])) start--;
  let end = col + 1;
  while (end < line.length && isWord(line[end])) end++;
  return { start, length: end - start };
}

export type Modifier = "ctrl" | "alt" | "shift";
export type ModifierState = "off" | "once";
export type Modifiers = Readonly<Record<Modifier, ModifierState>>;

const OFF: Modifiers = { ctrl: "off", alt: "off", shift: "off" };
let mods: Modifiers = OFF;
const listeners = new Set<() => void>();

/** Plain xterm encoding: no prompt rewrite, as when nothing says otherwise. */
const NATIVE: ChordContext = {
  applicationCursor: false,
  altScreen: true,
  desktopIsMac: false,
};
/** The terminal the held modifiers were armed for, read when the key comes. */
let armedFor: () => ChordContext = () => NATIVE;

function setMods(next: Modifiers): void {
  if (
    next.ctrl === mods.ctrl &&
    next.alt === mods.alt &&
    next.shift === mods.shift
  ) {
    return;
  }
  mods = next;
  for (const l of listeners) l();
}

export function subscribeModifiers(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function getModifiers(): Modifiers {
  return mods;
}

/** Tap: off arms it for one key; any armed state disarms. */
export function tapModifier(m: Modifier): void {
  setMods({ ...mods, [m]: mods[m] === "off" ? "once" : "off" });
}

export function resetModifiers(): void {
  armedFor = () => NATIVE;
  setMods(OFF);
}

/**
 * Holds modifiers for the next key typed on the phone's own keyboard, encoded
 * for the terminal `context` describes when that key arrives.
 */
export function armModifiers(
  held: Readonly<Record<Modifier, boolean>>,
  context: () => ChordContext,
): void {
  armedFor = context;
  setMods({
    ctrl: held.ctrl ? "once" : "off",
    alt: held.alt ? "once" : "off",
    shift: held.shift ? "once" : "off",
  });
}

/** Active flags for the next key; one-shot modifiers release as they are read. */
export function consumeModifiers(): Record<Modifier, boolean> {
  const active = {
    ctrl: mods.ctrl !== "off",
    alt: mods.alt !== "off",
    shift: mods.shift !== "off",
  };
  setMods({
    ctrl: mods.ctrl === "once" ? "off" : mods.ctrl,
    alt: mods.alt === "once" ? "off" : mods.alt,
    shift: mods.shift === "once" ? "off" : mods.shift,
  });
  return active;
}

/** What the phone's keyboard types for the keys the sheet leaves to it. */
const TYPED_KEY: Record<string, ChordKey> = {
  "\r": "enter",
  "\x7f": "backspace",
  " ": "space",
  "\t": "tab",
  "\x1b": "esc",
};

/**
 * Typed input (the soft keyboard's letters reach xterm, not the bar), so an
 * armed bar modifier must shape it here or Ctrl-then-c would send a plain c.
 * The sheet has no Return, Delete or space bar, so Shift+Return and the like
 * are made here: the modifier held on the sheet, the key from the keyboard.
 */
export function applyTypedModifiers(data: string): string {
  if (mods.ctrl === "off" && mods.alt === "off" && mods.shift === "off") {
    return data;
  }
  const context = armedFor();
  const held = consumeModifiers();
  // A word the keyboard inserts whole is text, never a key's name.
  const key = TYPED_KEY[data] ?? ([...data].length === 1 ? data : null);
  if (key !== null) {
    const action = chordAction({ ...NO_MODS, ...held }, key, context);
    if (action.kind === "bytes") return action.data;
  }
  const chord = held.ctrl ? (ctrlChord(data) ?? data) : data;
  return held.alt ? `\x1b${chord}` : chord;
}
