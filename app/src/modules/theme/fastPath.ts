/**
 * The theme a webview can paint BEFORE React, with no backend call.
 *
 * WHY a leaf, and why every secondary window needs it: the theme AUTHORITY is
 * the desktop's settings store, reached through Tauri — which throws in a plain
 * browser and is not available at all in a window that never mounts
 * `ThemeProvider`. So the mode AND the chosen theme id are mirrored into
 * `localStorage` by the authority, and any window reads them synchronously at
 * boot. A window that reads only the MODE renders the shadcn defaults while the
 * rest of the app renders the user's theme, which is two products in one window
 * frame.
 *
 * `colorScheme` is not cosmetic here: every native control the browser paints
 * itself — the `<select>` popup, a search field's clear button, scrollbars,
 * autofill — ignores CSS variables and follows this property alone, so a dark
 * page that leaves it `normal` gets light chrome punched through it.
 *
 * Only built-in ids resolve without the authority; a custom theme lands when
 * `ThemeProvider` mounts, and windows without one keep the default.
 */

import { applyTheme } from "./applyTheme";
import { getBuiltinTheme, getDefaultTheme } from "./themes";
import type { ThemeMode } from "./types";

export type FastThemeMode = "system" | "light" | "dark";

const FAST_PATH_MODE_KEY = "terax-ui-theme-shadow";
const FAST_PATH_THEME_ID_KEY = "terax-ui-theme-id-shadow";

/** The mode this webview settled on last session. */
export function readFastMode(fallback: FastThemeMode): FastThemeMode {
  if (typeof window === "undefined") return fallback;
  const v = window.localStorage.getItem(FAST_PATH_MODE_KEY);
  return v === "dark" || v === "light" || v === "system" ? v : fallback;
}

export function writeFastMode(mode: FastThemeMode): void {
  try {
    window.localStorage.setItem(FAST_PATH_MODE_KEY, mode);
  } catch {
    /* a webview with storage denied still renders; it just forgets */
  }
}

/** The theme the authority last selected; every other window's copy of it. */
export function readFastThemeId(fallback: string): string {
  if (typeof window === "undefined") return fallback;
  return window.localStorage.getItem(FAST_PATH_THEME_ID_KEY) ?? fallback;
}

export function writeFastThemeId(id: string): void {
  try {
    window.localStorage.setItem(FAST_PATH_THEME_ID_KEY, id);
  } catch {
    /* see writeFastMode */
  }
}

export function resolveFastMode(
  stored: FastThemeMode,
  systemDark: boolean,
): ThemeMode {
  if (stored !== "system") return stored;
  return systemDark ? "dark" : "light";
}

/**
 * Paints the stored theme onto `root`: the light/dark class, the native
 * `color-scheme`, and the theme's own colour variables.
 *
 * @param firstRunMode what to assume before anything has ever been stored.
 */
export function paintStoredTheme(
  root: HTMLElement,
  firstRunMode: FastThemeMode = "dark",
): ThemeMode {
  const mode = resolveFastMode(
    readFastMode(firstRunMode),
    typeof window === "undefined" ||
      window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  root.classList.remove("light", "dark");
  root.classList.add(mode);
  root.style.colorScheme = mode;
  const id = readFastThemeId(getDefaultTheme().id);
  applyTheme(getBuiltinTheme(id) ?? getDefaultTheme(), mode);
  return mode;
}
