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
 * `left`, `right`), or the one character a key types.
 */
export type ChordKey = string;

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

const ARROW_KEY = {
  up: "ArrowUp",
  down: "ArrowDown",
  left: "ArrowLeft",
  right: "ArrowRight",
} as const;

function isArrow(key: ChordKey): key is keyof typeof ARROW_KEY {
  return key === "up" || key === "down" || key === "left" || key === "right";
}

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

  const named =
    key === "backspace" ? "Backspace" : isArrow(key) ? ARROW_KEY[key] : null;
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
    const mod =
      1 +
      (mods.shift ? 1 : 0) +
      (mods.alt ? 2 : 0) +
      (mods.ctrl ? 4 : 0) +
      (mods.cmd ? 8 : 0);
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
      return { kind: "none", why: `Ctrl has no code for ${typed}.` };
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

export type Modifier = "ctrl" | "alt";
export type ModifierState = "off" | "once";
export type Modifiers = Readonly<Record<Modifier, ModifierState>>;

const OFF: Modifiers = { ctrl: "off", alt: "off" };
let mods: Modifiers = OFF;
const listeners = new Set<() => void>();

function setMods(next: Modifiers): void {
  if (next.ctrl === mods.ctrl && next.alt === mods.alt) return;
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
  setMods(OFF);
}

/** Active flags for the next key; one-shot modifiers release as they are read. */
export function consumeModifiers(): { ctrl: boolean; alt: boolean } {
  const active = { ctrl: mods.ctrl !== "off", alt: mods.alt !== "off" };
  setMods({
    ctrl: mods.ctrl === "once" ? "off" : mods.ctrl,
    alt: mods.alt === "once" ? "off" : mods.alt,
  });
  return active;
}

/**
 * Typed input (the soft keyboard's letters reach xterm, not the bar), so an
 * armed bar modifier must shape it here or Ctrl-then-c would send a plain c.
 */
export function applyTypedModifiers(data: string): string {
  if (mods.ctrl === "off" && mods.alt === "off") return data;
  const { ctrl, alt } = consumeModifiers();
  const chord = ctrl ? (ctrlChord(data) ?? data) : data;
  return alt ? `\x1b${chord}` : chord;
}
