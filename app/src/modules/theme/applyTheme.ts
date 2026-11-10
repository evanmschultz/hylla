import { boardColours, boardColourToken } from "./boardColours";
import { newDotFill, readableAccent } from "./readableAccent";
import type { TerminalPalette, Theme, ThemeColors, ThemeMode } from "./types";

// A theme sets colours only. The corner size is the app's one value
// (`--radius` in `globals.css`), so a theme's `radius` is read and never
// written: a theme that rounded its own corners would make pills.
type AppliedColor = Exclude<keyof ThemeColors, "radius">;

const COLOR_VAR: Record<AppliedColor, string> = {
  background: "--background",
  foreground: "--foreground",
  card: "--card",
  cardForeground: "--card-foreground",
  popover: "--popover",
  popoverForeground: "--popover-foreground",
  primary: "--primary",
  primaryForeground: "--primary-foreground",
  secondary: "--secondary",
  secondaryForeground: "--secondary-foreground",
  muted: "--muted",
  mutedForeground: "--muted-foreground",
  accent: "--accent",
  accentForeground: "--accent-foreground",
  destructive: "--destructive",
  destructiveForeground: "--destructive-foreground",
  border: "--border",
  input: "--input",
  ring: "--ring",
  sidebar: "--sidebar",
  sidebarForeground: "--sidebar-foreground",
  sidebarPrimary: "--sidebar-primary",
  sidebarPrimaryForeground: "--sidebar-primary-foreground",
  sidebarAccent: "--sidebar-accent",
  sidebarAccentForeground: "--sidebar-accent-foreground",
  sidebarBorder: "--sidebar-border",
  sidebarRing: "--sidebar-ring",
};

const ANSI_VARS: readonly string[] = [
  "--terminal-ansi-black",
  "--terminal-ansi-red",
  "--terminal-ansi-green",
  "--terminal-ansi-yellow",
  "--terminal-ansi-blue",
  "--terminal-ansi-magenta",
  "--terminal-ansi-cyan",
  "--terminal-ansi-white",
  "--terminal-ansi-bright-black",
  "--terminal-ansi-bright-red",
  "--terminal-ansi-bright-green",
  "--terminal-ansi-bright-yellow",
  "--terminal-ansi-bright-blue",
  "--terminal-ansi-bright-magenta",
  "--terminal-ansi-bright-cyan",
  "--terminal-ansi-bright-white",
];

/** A count bubble's fill, made from the accent (`readableAccent.ts`). */
const COUNT_ACCENT_VAR = "--count-accent";

/** The phone bar's new dot, made from the accent (`readableAccent.ts`). */
const NEW_DOT_VAR = "--new-dot";

const ALL_VARS: readonly string[] = [
  ...Object.values(COLOR_VAR),
  COUNT_ACCENT_VAR,
  NEW_DOT_VAR,
  "--terminal-background",
  "--terminal-foreground",
  "--terminal-cursor",
  "--terminal-cursor-accent",
  "--terminal-selection",
  ...ANSI_VARS,
];

let lastApplied: string | null = null;
let boardTokens: string[] = [];

function clearBoardColours(root: HTMLElement): void {
  for (const token of boardTokens) root.style.removeProperty(token);
  boardTokens = [];
}

export function applyTheme(theme: Theme, mode: ThemeMode): void {
  const root = document.documentElement;
  root.style.colorScheme = mode;
  const variant =
    theme.variants[mode] ?? theme.variants.dark ?? theme.variants.light;
  if (!variant) {
    clearTheme();
    return;
  }
  const colors = variant.colors;
  const terminal = variant.terminal;
  for (const v of ALL_VARS) root.style.removeProperty(v);
  if (colors) writeColors(root, colors);
  if (terminal) writeTerminal(root, terminal);
  clearBoardColours(root);
  for (const [name, colour] of Object.entries(boardColours(variant))) {
    const token = boardColourToken(name);
    root.style.setProperty(token, colour);
    boardTokens.push(token);
  }
  lastApplied = theme.id;
}

export function clearTheme(): void {
  if (lastApplied === null) return;
  const root = document.documentElement;
  for (const v of ALL_VARS) root.style.removeProperty(v);
  clearBoardColours(root);
  lastApplied = null;
}

function writeColors(root: HTMLElement, c: ThemeColors): void {
  for (const k of Object.keys(COLOR_VAR) as AppliedColor[]) {
    const v = c[k];
    if (v) root.style.setProperty(COLOR_VAR[k], v);
  }
  writeCountAccent(root, c);
  writeNewDot(root, c);
}

/**
 * The phone bar's new dot: the accent, nudged just enough to stand out from
 * the bar (`card`) at 3:1 where it does not. A theme naming neither leaves the
 * stylesheet's; one spelled in a way this cannot measure is said.
 */
function writeNewDot(root: HTMLElement, c: ThemeColors): void {
  const { primary, card } = c;
  if (!primary || !card) return;
  const fill = newDotFill(primary, card);
  if (fill === null) {
    console.warn(
      `theme: the new dot draws the accent unadjusted, since its contrast cannot be measured: primary ${primary}, card ${card}; write them as #rrggbb`,
    );
    return;
  }
  root.style.setProperty(NEW_DOT_VAR, fill);
}

/**
 * The count bubble's fill: the accent, adjusted just enough for AA where its
 * label is under it. A theme naming no accent leaves the stylesheet's, which
 * is the accent as drawn; one spelled in a way this cannot measure is said,
 * and draws its accent unadjusted.
 */
function writeCountAccent(root: HTMLElement, c: ThemeColors): void {
  const { primary, primaryForeground } = c;
  if (!primary || !primaryForeground) return;
  const fill = readableAccent(primary, primaryForeground);
  if (fill === null) {
    console.warn(
      `theme: a count bubble draws the accent unadjusted, since its contrast cannot be measured: primary ${primary}, primaryForeground ${primaryForeground}; write them as #rrggbb`,
    );
    return;
  }
  root.style.setProperty(COUNT_ACCENT_VAR, fill);
}

function writeTerminal(root: HTMLElement, t: TerminalPalette): void {
  if (t.background)
    root.style.setProperty("--terminal-background", t.background);
  if (t.foreground)
    root.style.setProperty("--terminal-foreground", t.foreground);
  if (t.cursor) root.style.setProperty("--terminal-cursor", t.cursor);
  if (t.cursorAccent)
    root.style.setProperty("--terminal-cursor-accent", t.cursorAccent);
  if (t.selection) root.style.setProperty("--terminal-selection", t.selection);
  if (t.ansi) {
    for (let i = 0; i < ANSI_VARS.length && i < t.ansi.length; i++) {
      root.style.setProperty(ANSI_VARS[i], t.ansi[i]);
    }
  }
}
