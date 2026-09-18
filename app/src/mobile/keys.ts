export type BarKey = "esc" | "tab" | "up" | "down" | "right" | "left";

const ARROW_FINAL: Record<"up" | "down" | "right" | "left", string> = {
  up: "A",
  down: "B",
  right: "C",
  left: "D",
};

// xterm's own encoding (common/input/Keyboard.ts): a modifier forces the CSI
// `1;<mod+1>` form, else DECCKM picks SS3 over CSI. Ctrl is modifier bit 4.
export function barKeyBytes(
  key: BarKey,
  applicationCursor: boolean,
  ctrl: boolean,
): string {
  switch (key) {
    case "esc":
      return "\x1b";
    case "tab":
      return "\t";
    default: {
      const final = ARROW_FINAL[key];
      if (ctrl) return `\x1b[1;5${final}`;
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
