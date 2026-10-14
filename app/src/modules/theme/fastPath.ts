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
 * A custom theme resolves without the authority only from the copy the
 * authority last kept here; with none kept, a window keeps the default until
 * `ThemeProvider` reaches the authority.
 */

import { LOCAL_KEYS, readLocal, removeLocal } from "@/lib/storageNames";
import { applyTheme } from "./applyTheme";
import { getBuiltinTheme, getDefaultTheme } from "./themes";
import type { Theme, ThemeMode } from "./types";
import { validateTheme } from "./validateTheme";

export type FastThemeMode = "system" | "light" | "dark";

/** The HTML entry points read this key inline, before any module loads. */
const FAST_PATH_MODE_KEY = LOCAL_KEYS.themeMode;
const FAST_PATH_THEME_ID_KEY = LOCAL_KEYS.themeId;
const FAST_PATH_THEME_RECORD_KEY = LOCAL_KEYS.themeRecord;

/**
 * The one answer for a webview that has stored no mode yet. The pre-React
 * paint and `ThemeProvider` both seed from HERE: a window that seeds them
 * separately paints its first screen in one mode and every screen after it in
 * the other, within a single launch, with no theme change in between.
 */
export const FIRST_RUN_MODE: FastThemeMode = "system";

/**
 * The mode to paint when nothing can decide one. A webview may refuse the media
 * query outright, and a seat that paints nothing shows the browser default
 * white — the flash the fast path exists to prevent. `mobile.html` paints this
 * same mode on its own refusal arm; the two must not part.
 */
const UNDECIDABLE_MODE_IS_DARK = true;

/**
 * Whether the device is asking for dark.
 *
 * WHY guarded: a refused media query decides nothing, it does not end the run.
 * `main.tsx` calls `applyMobileTheme` at module scope and `ThemeProvider` seeds
 * from this during render, so a throw here is a phone that shows a correct
 * first frame and nothing after it.
 */
export function readSystemDark(): boolean {
  if (typeof window === "undefined") return UNDECIDABLE_MODE_IS_DARK;
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return UNDECIDABLE_MODE_IS_DARK;
  }
}

/** The mode this webview settled on last session. */
export function readFastMode(fallback: FastThemeMode): FastThemeMode {
  if (typeof window === "undefined") return fallback;
  let v: string | null = null;
  try {
    v = readLocal(FAST_PATH_MODE_KEY);
  } catch {
    /* see writeFastMode: a denied store forgets, it does not take the app down */
  }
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
  try {
    return readLocal(FAST_PATH_THEME_ID_KEY) ?? fallback;
  } catch {
    /* see writeFastMode */
    return fallback;
  }
}

export function writeFastThemeId(id: string): void {
  try {
    window.localStorage.setItem(FAST_PATH_THEME_ID_KEY, id);
  } catch {
    /* see writeFastMode */
  }
}

/**
 * The custom theme the authority last selected, kept so a window that cannot
 * reach the authority (a phone with the desktop away) still draws it. Checked
 * as any theme file is, since what storage gives back is not trusted to be
 * what was written. Null for a built-in, which every window has already.
 */
export function readFastThemeRecord(id: string): Theme | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = readLocal(FAST_PATH_THEME_RECORD_KEY);
    if (raw === null) return null;
    const checked = validateTheme(JSON.parse(raw));
    return checked.ok && checked.theme.id === id ? checked.theme : null;
  } catch {
    /* see writeFastMode; a torn value reads as none */
    return null;
  }
}

/** Keeps `theme` as the last selected custom theme, or forgets it on null. */
export function writeFastThemeRecord(theme: Theme | null): void {
  try {
    if (theme === null) removeLocal(FAST_PATH_THEME_RECORD_KEY);
    else
      window.localStorage.setItem(
        FAST_PATH_THEME_RECORD_KEY,
        JSON.stringify(theme),
      );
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
  firstRunMode: FastThemeMode = FIRST_RUN_MODE,
): ThemeMode {
  const mode = resolveFastMode(readFastMode(firstRunMode), readSystemDark());
  root.classList.remove("light", "dark");
  root.classList.add(mode);
  root.style.colorScheme = mode;
  const id = readFastThemeId(getDefaultTheme().id);
  applyTheme(
    getBuiltinTheme(id) ?? readFastThemeRecord(id) ?? getDefaultTheme(),
    mode,
  );
  return mode;
}
