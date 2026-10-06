/**
 * Which font every area of the app draws with, from the settings. One rule:
 * the General font settings decide every font; an area's own settings count
 * only while that area's override switch is on.
 *
 * Pure, so each window and the tests resolve the same answer from the same
 * prefs.
 */

/** The General size the app was designed at. Every other size keeps its ratio to it. */
export const FONT_SIZE_DEFAULT = 14;
export const FONT_SIZE_MIN = 10;
export const FONT_SIZE_MAX = 24;
export const FONT_SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24] as const;

/** The editor's size at the design size. It keeps this ratio as General moves. */
export const EDITOR_DESIGN_SIZE = 13;

/** The interface face when the General setting is blank. Bundled, so always present. */
export const UI_FONT_FALLBACK = "'Inter Variable', sans-serif";

/** Settings stored before this version had no General font or override switches. */
export const FONT_SETTINGS_VERSION = 1;

export type FontPrefs = {
  fontSize: number;
  uiFontFamily: string;
  codeFontFamily: string;
  codeFontWeight: string;
  terminalFontOverride: boolean;
  terminalFontSize: number;
  phoneTerminalFontSize: number;
  terminalFontFamily: string;
  terminalFontWeight: string;
  terminalLetterSpacing: number;
  editorFontOverride: boolean;
  editorFontSize: number;
};

export function clampFontSize(value: number): number {
  if (!Number.isFinite(value)) return FONT_SIZE_DEFAULT;
  return Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, Math.round(value)));
}

/** The General size over the design size: how much every text size grows. */
export function fontScale(p: Pick<FontPrefs, "fontSize">): number {
  return clampFontSize(p.fontSize) / FONT_SIZE_DEFAULT;
}

/**
 * The root element's font size. Every text size in the app is written in rem
 * against a 16px root, so at the design size the root stays at the browser's
 * own 100% and each size draws exactly as designed; any other General size
 * moves all of them by the same ratio. `systemScale` is the reader's
 * system text size over its default (iOS Text Size on the phone; 1 elsewhere),
 * so the General size applies on top of it.
 */
export function rootFontSize(
  p: Pick<FontPrefs, "fontSize">,
  systemScale = 1,
): string {
  return `${fontScale(p) * systemScale * 100}%`;
}

export type TerminalFont = {
  size: number;
  /** As the user typed it; blank means auto-detect (`resolveFontFamily`). */
  family: string;
  weight: string;
  letterSpacing: number;
};

/**
 * The terminal's font on this build. Off, it is the General size, code font
 * and code weight exactly. On, the terminal's own four settings apply, and a
 * blank face still means the General code font rather than a second, hidden
 * default.
 */
export function terminalFont(
  p: Pick<
    FontPrefs,
    | "fontSize"
    | "codeFontFamily"
    | "codeFontWeight"
    | "terminalFontOverride"
    | "terminalFontSize"
    | "phoneTerminalFontSize"
    | "terminalFontFamily"
    | "terminalFontWeight"
    | "terminalLetterSpacing"
  >,
  phone: boolean,
): TerminalFont {
  if (!p.terminalFontOverride) {
    return {
      size: clampFontSize(p.fontSize),
      family: p.codeFontFamily,
      weight: p.codeFontWeight,
      letterSpacing: 0,
    };
  }
  return {
    size: phone ? p.phoneTerminalFontSize : p.terminalFontSize,
    family: p.terminalFontFamily.trim() || p.codeFontFamily,
    weight: p.terminalFontWeight,
    letterSpacing: p.terminalLetterSpacing,
  };
}

/** The settings box a person changes to change the terminal's font. */
export type TerminalFontField = "terminal" | "code";

/**
 * Which box sets the terminal's face: its own while the switch is on and the
 * box is filled, else the Code font, as `terminalFont` resolves it.
 */
export function terminalFontField(
  p: Pick<FontPrefs, "terminalFontOverride" | "terminalFontFamily">,
): TerminalFontField {
  return p.terminalFontOverride && p.terminalFontFamily.trim()
    ? "terminal"
    : "code";
}

/** The editor's text size in px: its own only while its override is on. */
export function editorFontSize(
  p: Pick<FontPrefs, "fontSize" | "editorFontOverride" | "editorFontSize">,
): number {
  if (p.editorFontOverride) return p.editorFontSize;
  return EDITOR_DESIGN_SIZE * fontScale(p);
}

/**
 * The same size as CSS. Rem while it follows General, so it moves with the
 * root like every other text; px while overridden, because that size is the
 * user's own and General must not move it.
 */
export function editorFontSizeCss(
  p: Pick<FontPrefs, "editorFontOverride" | "editorFontSize">,
): string {
  if (p.editorFontOverride) return `${p.editorFontSize}px`;
  return `${EDITOR_DESIGN_SIZE / 16}rem`;
}

/** The CSS stack for the interface face the user named, or the bundled one. */
export function uiFontStack(input: string): string {
  const name = input.trim();
  if (!name) return UI_FONT_FALLBACK;
  // A comma means a full stack; otherwise quote the one family. Quotes are
  // stripped first so a stray one cannot end the token early.
  const head = name.includes(",") ? name : `"${name.replace(/['"]/g, "")}"`;
  return `${head}, ${UI_FONT_FALLBACK}`;
}

export type FontMigration = {
  terminalFontOverride: boolean;
  editorFontOverride: boolean;
};

/**
 * The override switches for settings saved before the General font existed.
 * An area whose saved font differs from what General now gives it gets its
 * switch turned on, so nobody's terminal or editor changes size or face on
 * upgrade. Null once migrated: a later change to General is the user's.
 */
export function migrateFontPrefs(
  get: (key: string) => unknown,
  phone: boolean,
): FontMigration | null {
  if (get("fontSettingsVersion") !== undefined) return null;
  const num = (k: string) => {
    const v = get(k);
    return typeof v === "number" && Number.isFinite(v) ? v : undefined;
  };
  const str = (k: string) => {
    const v = get(k);
    return typeof v === "string" ? v.trim() : "";
  };
  const size = num(phone ? "phoneTerminalFontSize" : "terminalFontSize");
  const weight = str("terminalFontWeight");
  const spacing = num("terminalLetterSpacing");
  const terminal =
    (size !== undefined && size !== FONT_SIZE_DEFAULT) ||
    str("terminalFontFamily") !== "" ||
    (weight !== "" && weight !== "normal") ||
    (spacing !== undefined && spacing !== 0);
  const editor = num("editorFontSize");
  return {
    terminalFontOverride: terminal,
    editorFontOverride: editor !== undefined && editor !== EDITOR_DESIGN_SIZE,
  };
}
