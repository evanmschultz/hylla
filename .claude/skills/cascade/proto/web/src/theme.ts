import { THEMES } from "./themes.generated.js";
import type { Theme, ThemeColors, ThemeMode, ThemeVariant } from "./themes.generated.js";

export type { Theme, ThemeMode };

/**
 * Variable names are the contract with app/src/modules/theme/applyTheme.ts. A name that
 * drifts from that file silently unstyles whatever consumed it, so this map is a mirror
 * and not a design.
 */
const COLOR_VAR: Readonly<Record<keyof ThemeColors, string>> = {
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
  radius: "--radius",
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

const TERMINAL_VARS: readonly string[] = [
  "--terminal-background",
  "--terminal-foreground",
  "--terminal-cursor",
  "--terminal-cursor-accent",
  "--terminal-selection",
];

const ALL_VARS: readonly string[] = [
  ...Object.values(COLOR_VAR),
  ...TERMINAL_VARS,
  ...ANSI_VARS,
];

/**
 * terax-default declares both variants EMPTY: in the app its look comes from the base
 * stylesheet, which this prototype does not have. Offering it here would paint nothing,
 * so selection is restricted to presets that actually carry colours.
 */
export const SELECTABLE_THEMES: readonly Theme[] = THEMES.filter(
  (t) => hasColors(t.variants.dark) || hasColors(t.variants.light),
);

function hasColors(variant: ThemeVariant | undefined): boolean {
  return variant?.colors !== undefined;
}

const THEME_KEY = "cascade.board.theme";
const MODE_KEY = "cascade.board.mode";
const DEFAULT_THEME = "kanagawa";
const DEFAULT_MODE: ThemeMode = "dark";

/**
 * Bucket hue must mean the same thing in the board and in the graph, so both read this one
 * map. The slots are ansi because that is the only part of a theme that promises mutually
 * distinguishable categorical colour. Pairs that share a hue (repair/investigate,
 * decompose/seal, build_qa/lens_pair) take the normal and bright slot of that hue: a theme
 * whose bright ramp repeats its normal one collapses them back to one colour, which is the
 * behaviour to degrade to rather than an invented seventh hue.
 */
export const BUCKET_ANSI: Readonly<Record<string, string>> = {
  stuck: "--terminal-ansi-red",
  capped: "--terminal-ansi-magenta",
  repair: "--terminal-ansi-yellow",
  investigate: "--terminal-ansi-bright-yellow",
  decompose: "--terminal-ansi-blue",
  seal: "--terminal-ansi-bright-blue",
  builder: "--terminal-ansi-green",
  build_qa: "--terminal-ansi-cyan",
  lens_pair: "--terminal-ansi-bright-cyan",
};

export const EDGE_ANSI: Readonly<Record<string, string>> = {
  blocked_by: "--terminal-ansi-red",
  parent: "--terminal-ansi-bright-black",
  twin_of: "--terminal-ansi-cyan",
  supersedes: "--terminal-ansi-magenta",
};

export const NEUTRAL_ANSI = "--terminal-ansi-bright-black";

let activeTheme: Theme = pickTheme(DEFAULT_THEME);
let activeMode: ThemeMode = DEFAULT_MODE;
const listeners = new Set<() => void>();

function pickTheme(id: string): Theme {
  return SELECTABLE_THEMES.find((t) => t.id === id) ?? (SELECTABLE_THEMES[0] as Theme);
}

function readMode(raw: string | null): ThemeMode {
  return raw === "light" ? "light" : "dark";
}

function variantFor(theme: Theme, mode: ThemeMode): ThemeVariant | undefined {
  const wanted = mode === "light" ? theme.variants.light : theme.variants.dark;
  if (hasColors(wanted)) return wanted;
  // A one-variant preset (dracula, tokyo-night, kanagawa-dragon) answers in the one it has.
  return hasColors(theme.variants.dark) ? theme.variants.dark : theme.variants.light;
}

function paint(): void {
  const root = document.documentElement;
  for (const v of ALL_VARS) root.style.removeProperty(v);
  const variant = variantFor(activeTheme, activeMode);
  if (variant === undefined) return;
  const colors = variant.colors;
  if (colors !== undefined) {
    for (const key of Object.keys(colors) as (keyof ThemeColors)[]) {
      const value = colors[key];
      if (value !== undefined) root.style.setProperty(COLOR_VAR[key], value);
    }
  }
  const terminal = variant.terminal;
  if (terminal !== undefined) {
    if (terminal.background !== undefined)
      root.style.setProperty("--terminal-background", terminal.background);
    if (terminal.foreground !== undefined)
      root.style.setProperty("--terminal-foreground", terminal.foreground);
    if (terminal.cursor !== undefined) root.style.setProperty("--terminal-cursor", terminal.cursor);
    if (terminal.cursorAccent !== undefined)
      root.style.setProperty("--terminal-cursor-accent", terminal.cursorAccent);
    if (terminal.selection !== undefined)
      root.style.setProperty("--terminal-selection", terminal.selection);
    const ansi = terminal.ansi;
    if (ansi !== undefined) {
      for (let i = 0; i < ANSI_VARS.length && i < ansi.length; i++) {
        const name = ANSI_VARS[i];
        const value = ansi[i];
        if (name !== undefined && value !== undefined) root.style.setProperty(name, value);
      }
    }
  }
  root.style.colorScheme = resolvedMode();
  for (const fn of listeners) fn();
}

/** A one-variant preset is that variant whatever the toggle says; the picker must agree. */
export function resolvedMode(): ThemeMode {
  const wanted = activeMode === "light" ? activeTheme.variants.light : activeTheme.variants.dark;
  if (hasColors(wanted)) return activeMode;
  return hasColors(activeTheme.variants.dark) ? "dark" : "light";
}

export function currentTheme(): Theme {
  return activeTheme;
}

export function setTheme(id: string): void {
  activeTheme = pickTheme(id);
  window.localStorage.setItem(THEME_KEY, activeTheme.id);
  paint();
}

export function setMode(mode: ThemeMode): void {
  activeMode = mode;
  window.localStorage.setItem(MODE_KEY, mode);
  paint();
}

/** Canvas renderers need real values; a CSS variable name is useless to WebGL. */
export function resolveVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

export function bucketColors(): Record<string, string> {
  const style = getComputedStyle(document.documentElement);
  const out: Record<string, string> = {};
  for (const [bucket, name] of Object.entries(BUCKET_ANSI)) {
    out[bucket] = style.getPropertyValue(name).trim();
  }
  return out;
}

export function edgeColors(): Record<string, string> {
  const style = getComputedStyle(document.documentElement);
  const out: Record<string, string> = {};
  for (const [kind, name] of Object.entries(EDGE_ANSI)) {
    out[kind] = style.getPropertyValue(name).trim();
  }
  return out;
}

export function onThemeChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function initTheme(): void {
  activeTheme = pickTheme(window.localStorage.getItem(THEME_KEY) ?? DEFAULT_THEME);
  activeMode = readMode(window.localStorage.getItem(MODE_KEY));
  paint();
}

/** The picker rides in the header so it is reachable from both views, not just the board. */
export function mountThemePicker(host: HTMLElement): void {
  const wrap = document.createElement("div");
  wrap.className = "theme-picker";

  const select = document.createElement("select");
  select.className = "theme-select";
  select.setAttribute("aria-label", "theme");
  for (const theme of SELECTABLE_THEMES) {
    const option = document.createElement("option");
    option.value = theme.id;
    option.textContent = theme.name;
    select.append(option);
  }
  select.value = activeTheme.id;
  select.addEventListener("change", () => {
    setTheme(select.value);
    syncMode();
  });

  const modeButton = document.createElement("button");
  modeButton.type = "button";
  modeButton.className = "theme-mode";
  modeButton.addEventListener("click", () => {
    setMode(resolvedMode() === "dark" ? "light" : "dark");
    syncMode();
  });

  function syncMode(): void {
    const mode = resolvedMode();
    modeButton.textContent = mode === "dark" ? "☾" : "☀";
    modeButton.setAttribute("aria-label", `switch to ${mode === "dark" ? "light" : "dark"}`);
    const both =
      hasColors(activeTheme.variants.dark) && hasColors(activeTheme.variants.light);
    modeButton.disabled = !both;
    modeButton.title = both ? "light / dark" : `${activeTheme.name} ships ${mode} only`;
  }

  syncMode();
  wrap.append(select, modeButton);
  host.append(wrap);
}
