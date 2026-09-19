export type BarKey =
  | "esc"
  | "tab"
  | "shift-tab"
  | "up"
  | "down"
  | "right"
  | "left";

const ARROW_FINAL: Record<"up" | "down" | "right" | "left", string> = {
  up: "A",
  down: "B",
  right: "C",
  left: "D",
};

// xterm's own encoding (common/input/Keyboard.ts): a modifier forces the CSI
// `1;<mod+1>` form, else DECCKM picks SS3 over CSI. Alt is bit 2, Ctrl bit 4.
export function barKeyBytes(
  key: BarKey,
  applicationCursor: boolean,
  ctrl: boolean,
  alt = false,
): string {
  const meta = alt ? "\x1b" : "";
  switch (key) {
    case "esc":
      return `${meta}\x1b`;
    case "tab":
      return `${meta}\t`;
    case "shift-tab":
      return `${meta}\x1b[Z`;
    default: {
      const final = ARROW_FINAL[key];
      const mod = 1 + (alt ? 2 : 0) + (ctrl ? 4 : 0);
      if (mod > 1) return `\x1b[1;${mod}${final}`;
      return applicationCursor ? `\x1bO${final}` : `\x1b[${final}`;
    }
  }
}

/** Control byte for one typed character, or null when Ctrl has no C0 mapping for it. */
export function ctrlChord(data: string): string | null {
  if (data.length !== 1) return null;
  if (data === " ") return "\x00";
  if (data === "?") return "\x7f";
  const code = data.toUpperCase().charCodeAt(0);
  if (code >= 0x40 && code <= 0x5f) return String.fromCharCode(code & 0x1f);
  return null;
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
export type ModifierState = "off" | "once" | "locked";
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

export function lockModifier(m: Modifier): void {
  setMods({ ...mods, [m]: "locked" });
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
