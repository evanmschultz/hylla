/**
 * Which font every area of the app draws with, from the settings. One rule:
 * the General font settings decide every font; an area's own settings count
 * only while that area's override switch is on.
 *
 * Pure, so each window and the tests resolve the same answer from the same
 * prefs.
 */

/**
 * The General size the layout was spaced for. Spacing, widths and corners are
 * rem, and the root is scaled by the General size over this, so the room
 * around text grows with the text (DL-550). Text itself is sized by its role
 * (`typeScale`), never by the root.
 */
export const APP_TEXT_DESIGN_PX = 12;

/**
 * The General size a fresh install starts at: the developer's own, and the
 * size the layout was spaced for, so by default the root stays the browser's
 * 100%.
 */
export const FONT_SIZE_DEFAULT = APP_TEXT_DESIGN_PX;

/**
 * THE TEXT ROLES (DL-598): every piece of text on every surface is one of
 * these, each a fixed share of its surface's base. One set for the whole app,
 * so a heading on the board is the same size as a heading in Settings, and
 * everything moves together when the base changes. Bold never changes a size:
 * size comes from the role alone.
 */
export const TEXT_ROLES = {
  /** Meta, counts, hints, captions. */
  small: 0.9,
  /** Running text: rows, card titles, descriptions, messages. */
  body: 1,
  /** Buttons, fields, menu items, tabs. */
  label: 1,
  /** A titled group inside a panel: a board column, a settings group. */
  section: 1.15,
  /** A panel's or a dialog's title. */
  panel: 1.3,
  /** A page's one title. */
  page: 1.5,
} as const;

export type TextRole = keyof typeof TEXT_ROLES;
export const TEXT_ROLE_NAMES = Object.keys(TEXT_ROLES) as TextRole[];

/**
 * How much larger the phone's text roles draw than the desktop's at the same
 * General size. Before one scale, the phone drew most text at 14 of a 12
 * base, measured on main's phone build, and that look is kept (card
 * 17ff396b). Only text: the room around it and the terminal stay as they were.
 */
export const PHONE_TEXT_SCALE = 7 / 6;

/** Each role's size in whole px, as drawn. */
export type TypeScale = Record<TextRole, number>;

/** The CSS variable a role's size is written to; the `text-<role>` class reads it. */
export function roleVar(role: TextRole): string {
  return `--fs-${role}`;
}

/**
 * Each role's px at `base`, rounded to a whole pixel so a role draws crisply
 * and two surfaces at one base can never differ by a fraction. `systemScale`
 * is the reader's system text size over its default (see `rootFontSize`).
 */
export function typeScale(base: number, systemScale = 1): TypeScale {
  // Not clamped to the General range: the editor's own size reaches further.
  const b =
    (Number.isFinite(base) && base > 0 ? base : FONT_SIZE_DEFAULT) *
    systemScale;
  const out = {} as TypeScale;
  for (const role of TEXT_ROLE_NAMES) {
    out[role] = Math.max(1, Math.round(b * TEXT_ROLES[role]));
  }
  return out;
}

/**
 * The surfaces whose text takes its roles from its own rule. Each follows the
 * General size unless it has its own; then the General size no longer moves
 * it, and clearing its own returns it to General.
 */
export const FONT_SURFACES = [
  "sidebar",
  "board",
  "graph",
  "settings",
  "terminal",
  "editor",
] as const;
export type FontSurface = (typeof FONT_SURFACES)[number];

/**
 * The surfaces whose own size lives in `surfaceFontSizes`, each set beside
 * that surface's other settings (DL-608 item 1). The terminal and the editor
 * keep their own switches; the graph's size waits for the graph work, and
 * Settings has none, so both follow General.
 */
export const OWN_SIZE_SURFACES = ["sidebar", "board"] as const;
export type PlainSurface = (typeof OWN_SIZE_SURFACES)[number];
/** Own sizes by surface; a surface absent here follows General. */
export type SurfaceFontSizes = Partial<Record<PlainSurface, number>>;

/** The attribute a surface's outermost element carries, so its own size reaches it. */
export const SURFACE_ATTR = "data-font-surface";

/**
 * The surface a tab's view belongs to, so the terminal's or the editor's own
 * size reaches its own chrome (its find field) and not only the grid or the
 * code (DL-599). The tab strip and the status bar are shared and never take it.
 * Every view that draws code at the editor's size is the editor's; every
 * other view is the window's.
 */
export function tabFontSurface(
  kind: string | undefined,
): "terminal" | "editor" | undefined {
  switch (kind) {
    case "terminal":
      return "terminal";
    case "editor":
    case "ai-diff":
    case "git-diff":
    case "git-commit-file":
      return "editor";
    default:
      return undefined;
  }
}

/**
 * A stored own-size map, kept to surfaces and sizes the picker offers; a
 * stray entry is dropped, never trusted.
 */
export function coerceSurfaceFontSizes(value: unknown): SurfaceFontSizes {
  if (typeof value !== "object" || value === null) return {};
  const out: SurfaceFontSizes = {};
  for (const surface of OWN_SIZE_SURFACES) {
    const v = (value as Record<string, unknown>)[surface];
    if (typeof v === "number" && Number.isFinite(v)) {
      out[surface] = clampFontSize(v);
    }
  }
  return out;
}

/**
 * A surface's own size, or null while it follows General. The terminal and
 * the editor keep the switches they always had; the rest share one map.
 */
export function surfaceOwnSize(
  p: Pick<
    FontPrefs,
    | "terminalFontOverride"
    | "terminalFontSize"
    | "phoneTerminalFontSize"
    | "editorFontOverride"
    | "editorFontSize"
    | "surfaceFontSizes"
  >,
  surface: FontSurface,
  phone: boolean,
): number | null {
  if (surface === "terminal") {
    if (!p.terminalFontOverride) return null;
    return phone ? p.phoneTerminalFontSize : p.terminalFontSize;
  }
  if (surface === "editor") {
    return p.editorFontOverride ? p.editorFontSize : null;
  }
  if (surface === "sidebar" || surface === "board") {
    return p.surfaceFontSizes[surface] ?? null;
  }
  return null;
}

/** The base a surface's roles scale from: its own size, else General. */
export function surfaceBase(
  p: Pick<
    FontPrefs,
    | "fontSize"
    | "terminalFontOverride"
    | "terminalFontSize"
    | "phoneTerminalFontSize"
    | "editorFontOverride"
    | "editorFontSize"
    | "surfaceFontSizes"
  >,
  surface: FontSurface,
  phone: boolean,
): number {
  return surfaceOwnSize(p, surface, phone) ?? clampFontSize(p.fontSize);
}

/**
 * The line height of each role, as a share of its size. Written in whole px
 * like the sizes: a fractional line puts every line below it between pixels,
 * and a control at the foot of a form or a sheet is then drawn a fraction of a
 * pixel past the edge of the area that scrolls it.
 */
export const LINE_HEIGHTS = {
  small: 1.5,
  body: 1.5,
  label: 1.5,
  section: 1.4,
  panel: 1.3,
  page: 1.25,
} as const satisfies Record<TextRole, number>;

/** The CSS variable a role's line height is read from. */
export function lineHeightVar(role: TextRole): string {
  return `--lh-${role}`;
}

/**
 * Every role's size and line height, in whole px, for a rule or the root's
 * own style.
 */
export function roleDeclarations(scale: TypeScale): [string, string][] {
  const sizes = TEXT_ROLE_NAMES.map((role): [string, string] => [
    roleVar(role),
    `${scale[role]}px`,
  ]);
  const lines = TEXT_ROLE_NAMES.map((role): [string, string] => [
    lineHeightVar(role),
    `${Math.round(scale[role] * LINE_HEIGHTS[role])}px`,
  ]);
  return [...sizes, ...lines];
}

/**
 * The stylesheet that gives each surface its roles: from its own size, or
 * from General. Every surface gets a rule, even one that follows General: a
 * surface can sit inside another (the board in a sidebar), and without its
 * own rule it would inherit the outer surface's own size.
 */
export function surfaceFontCss(
  p: Pick<
    FontPrefs,
    | "fontSize"
    | "terminalFontOverride"
    | "terminalFontSize"
    | "phoneTerminalFontSize"
    | "editorFontOverride"
    | "editorFontSize"
    | "surfaceFontSizes"
  >,
  phone: boolean,
  systemScale = 1,
): string {
  const rules: string[] = [];
  for (const surface of FONT_SURFACES) {
    const base = surfaceBase(p, surface, phone);
    const decls = roleDeclarations(typeScale(base, systemScale))
      .map(([name, value]) => `${name}:${value}`)
      .join(";");
    rules.push(`[${SURFACE_ATTR}="${surface}"]{${decls}}`);
  }
  return rules.join("\n");
}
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
  /** How much heavier bold is than the weight it sits on (`BOLD_STEPS`). */
  boldStep: number;
  terminalFontOverride: boolean;
  terminalFontSize: number;
  phoneTerminalFontSize: number;
  terminalFontFamily: string;
  terminalFontWeight: string;
  terminalLetterSpacing: number;
  editorFontOverride: boolean;
  editorFontSize: number;
  surfaceFontSizes: SurfaceFontSizes;
};

/**
 * The weight text draws at on a fresh install: the developer's own Light,
 * thin by choice (DL-609 item 2).
 */
export const FONT_WEIGHT_DEFAULT = "300";

/** The steps bold may take above the weight it sits on. */
export const BOLD_STEPS = [100, 200, 300, 400] as const;
/** The thinnest step that still reads as bold (DL-609 item 2). */
export const BOLD_STEP_DEFAULT = 100;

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

/** A stored step as the nearest one the picker offers; a non-number is the default. */
export function coerceBoldStep(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return BOLD_STEP_DEFAULT;
  }
  let best: number = BOLD_STEPS[0];
  for (const step of BOLD_STEPS) {
    // A tie goes to the heavier step: halfway is meant to be bolder.
    if (Math.abs(step - value) <= Math.abs(best - value)) best = step;
  }
  return best;
}

/** The weight bold text draws at, as the number CSS and xterm take. */
export function boldWeight(weight: string, step: number): string {
  return String(
    Math.min(weightNumber(weight) + coerceBoldStep(step), HEAVIEST),
  );
}

/** What the retired bold pickers stored for "follow the weight". */
const LEGACY_BOLD_AUTO = "auto";
/** The weights the retired bold pickers offered. */
const LEGACY_BOLD_WEIGHTS = new Set([
  "100",
  "200",
  "300",
  "normal",
  "500",
  "600",
  "bold",
  "800",
  "900",
]);

/**
 * The bold step for settings saved while bold had its own pickers: the step
 * that draws a chosen bold again, the General one first, since every surface
 * drew with it; the shipped step for Auto or nothing. Null once a step is
 * saved, which is the person's own.
 */
export function migrateBoldStep(get: (key: string) => unknown): number | null {
  if (get("boldStep") !== undefined) return null;
  const chosen = (boldKey: string, weightKey: string): number | null => {
    const bold = get(boldKey);
    if (
      typeof bold !== "string" ||
      bold === LEGACY_BOLD_AUTO ||
      !LEGACY_BOLD_WEIGHTS.has(bold)
    ) {
      return null;
    }
    const weight = get(weightKey);
    // Saved before the weight had its own default, an unsaved weight was Normal.
    const base = typeof weight === "string" ? weight : "normal";
    return weightNumber(bold) - weightNumber(base);
  };
  const general = chosen("codeFontBoldWeight", "codeFontWeight");
  if (general !== null) return coerceBoldStep(general);
  if (get("terminalFontOverride") === true) {
    const terminal = chosen("terminalFontBoldWeight", "terminalFontWeight");
    if (terminal !== null) return coerceBoldStep(terminal);
  }
  return BOLD_STEP_DEFAULT;
}

export function clampFontSize(value: number): number {
  if (!Number.isFinite(value)) return FONT_SIZE_DEFAULT;
  return Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, Math.round(value)));
}

/** The General size over the size the layout was spaced for: how much every rem grows. */
export function fontScale(p: Pick<FontPrefs, "fontSize">): number {
  return clampFontSize(p.fontSize) / APP_TEXT_DESIGN_PX;
}

/**
 * The root element's font size. Spacing, widths and corners are rem against a
 * 16px root, so scaling the root by `fontScale` gives text the room its size
 * needs. Text sizes come from the roles, not from here. `systemScale` is the
 * reader's system text size over its default (iOS Text Size on the phone; 1
 * elsewhere), so the General size applies on top of it.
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
  /** Resolved by `boldWeight`: a number. */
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
    | "boldStep"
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
      boldWeight: boldWeight(p.codeFontWeight, p.boldStep),
      letterSpacing: 0,
    };
  }
  // The bold step is General's alone: one way to make bold, everywhere.
  return {
    size: phone ? p.phoneTerminalFontSize : p.terminalFontSize,
    family: p.terminalFontFamily.trim() || p.codeFontFamily,
    weight: p.terminalFontWeight,
    boldWeight: boldWeight(p.terminalFontWeight, p.boldStep),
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
 * The same size as CSS. While it follows General it is the body role, so it is
 * the General size exactly, with the phone's system text size on top, and
 * moves with every other text; px while overridden, because that size is the
 * user's own and General must not move it.
 */
export function editorFontSizeCss(
  p: Pick<FontPrefs, "editorFontOverride" | "editorFontSize">,
): string {
  if (p.editorFontOverride) return `${p.editorFontSize}px`;
  return `var(${roleVar("body")})`;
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
