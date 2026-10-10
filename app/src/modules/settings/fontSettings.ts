/**
 * Which font every area of the app draws with, from the settings. One rule:
 * the General font settings decide every font; an area's own settings count
 * only while that area's override switch is on.
 *
 * Pure, so each window and the tests resolve the same answer from the same
 * prefs.
 */

/**
 * The px the app's main text is written at against a 16px root: `text-xs`,
 * 0.75rem, the size the interface uses most. The root is scaled so this text
 * draws at exactly the General size, the size the terminal and editor draw at:
 * one number, one size, side by side. Smaller and larger interface text keeps
 * its proportion to it.
 */
export const APP_TEXT_DESIGN_PX = 12;

/**
 * The General size a fresh install starts at: the developer's own, and the
 * app text's design size, so by default the root stays the browser's 100% and
 * every surface draws as designed.
 */
export const FONT_SIZE_DEFAULT = APP_TEXT_DESIGN_PX;
export const FONT_SIZE_MIN = 10;
export const FONT_SIZE_MAX = 24;
export const FONT_SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24] as const;

/**
 * The editor's size before the General font existed. Settings saved then are
 * compared with it on upgrade; nothing draws at it.
 */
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
  /** `BOLD_WEIGHT_AUTO`, or a weight from the picker. */
  codeFontBoldWeight: string;
  terminalFontOverride: boolean;
  terminalFontSize: number;
  phoneTerminalFontSize: number;
  terminalFontFamily: string;
  terminalFontWeight: string;
  terminalFontBoldWeight: string;
  terminalLetterSpacing: number;
  editorFontOverride: boolean;
  editorFontSize: number;
};

/** Bold follows the text's weight: `BOLD_STEP` heavier, up to CSS's heaviest. */
export const BOLD_WEIGHT_AUTO = "auto";
/** Light's bold is Semi-Bold, Normal's is Bold. */
export const BOLD_STEP = 300;
/**
 * CSS's heaviest weight. A font without a face this heavy draws its heaviest
 * one: CSS font matching and the host's face lookup both take the nearest.
 */
const HEAVIEST = 900;

/** A stored weight as the number CSS matches on. */
export function weightNumber(weight: string): number {
  if (weight === "normal") return 400;
  if (weight === "bold") return 700;
  const n = Number(weight);
  return Number.isFinite(n) && n > 0 ? n : 400;
}

/** The weight bold text draws at, as the number CSS and xterm take. */
export function boldWeight(weight: string, bold: string): string {
  if (bold === BOLD_WEIGHT_AUTO) {
    return String(Math.min(weightNumber(weight) + BOLD_STEP, HEAVIEST));
  }
  return String(weightNumber(bold));
}

export function clampFontSize(value: number): number {
  if (!Number.isFinite(value)) return FONT_SIZE_DEFAULT;
  return Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, Math.round(value)));
}

/** The General size over the app text's design size: how much every rem grows. */
export function fontScale(p: Pick<FontPrefs, "fontSize">): number {
  return clampFontSize(p.fontSize) / APP_TEXT_DESIGN_PX;
}

/**
 * The root element's font size. Every text size in the app is written in rem
 * against a 16px root, so scaling the root by `fontScale` makes the app's main
 * text draw at exactly the General size and moves every other size by the
 * same ratio. `systemScale` is the reader's system text size over its default
 * (iOS Text Size on the phone; 1 elsewhere), so the General size applies on
 * top of it.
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
  /** Resolved by `boldWeight`: a number, never `auto`. */
  boldWeight: string;
  letterSpacing: number;
};

/**
 * The terminal's font on this build. Off, it is the General size, code font
 * and code weights exactly. On, the terminal's own settings apply, and a
 * blank face still means the General code font rather than a second, hidden
 * default.
 */
export function terminalFont(
  p: Pick<
    FontPrefs,
    | "fontSize"
    | "codeFontFamily"
    | "codeFontWeight"
    | "codeFontBoldWeight"
    | "terminalFontOverride"
    | "terminalFontSize"
    | "phoneTerminalFontSize"
    | "terminalFontFamily"
    | "terminalFontWeight"
    | "terminalFontBoldWeight"
    | "terminalLetterSpacing"
  >,
  phone: boolean,
): TerminalFont {
  if (!p.terminalFontOverride) {
    return {
      size: clampFontSize(p.fontSize),
      family: p.codeFontFamily,
      weight: p.codeFontWeight,
      boldWeight: boldWeight(p.codeFontWeight, p.codeFontBoldWeight),
      letterSpacing: 0,
    };
  }
  return {
    size: phone ? p.phoneTerminalFontSize : p.terminalFontSize,
    family: p.terminalFontFamily.trim() || p.codeFontFamily,
    weight: p.terminalFontWeight,
    boldWeight: boldWeight(p.terminalFontWeight, p.terminalFontBoldWeight),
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

/**
 * The editor's text size in px: the General size exactly, or its own while
 * its override is on.
 */
export function editorFontSize(
  p: Pick<FontPrefs, "fontSize" | "editorFontOverride" | "editorFontSize">,
): number {
  if (p.editorFontOverride) return p.editorFontSize;
  return clampFontSize(p.fontSize);
}

/**
 * The same size as CSS. While it follows General it is the app text's rem, so
 * the root makes it the General size and it moves with every other text; px
 * while overridden, because that size is the user's own and General must not
 * move it.
 */
export function editorFontSizeCss(
  p: Pick<FontPrefs, "editorFontOverride" | "editorFontSize">,
): string {
  if (p.editorFontOverride) return `${p.editorFontSize}px`;
  return `${APP_TEXT_DESIGN_PX / 16}rem`;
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
