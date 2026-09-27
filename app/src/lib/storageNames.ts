/**
 * localStorage keys carried off the forked name, in one place, so one test can
 * hold them to the naming rule. NOT every key the app writes: the theme fast
 * path (`fastPath.ts`), the background shadow (`preferences.ts`) and the
 * background cleanup ledger (`ThemesSection.tsx`) still use `terax-` names.
 * Settings and stores live in settings.db (`appStore.ts`); these are
 * per-window conveniences.
 */
export const LOCAL_KEYS = {
  paletteMru: "hylla-palette-mru",
  miniWindowGeometry: "hylla-ui-mini-window-geom",
} as const;

export type LocalKey = (typeof LOCAL_KEYS)[keyof typeof LOCAL_KEYS];

/**
 * The same values under the forked app's names. Read once, when the current
 * key is absent, and never removed: a failed write leaves the old value to be
 * read again rather than lost.
 */
export const LEGACY_LOCAL_KEYS: Readonly<Record<LocalKey, string>> = {
  [LOCAL_KEYS.paletteMru]: "terax-palette-mru",
  [LOCAL_KEYS.miniWindowGeometry]: "terax-ui-mini-window-geom",
};

/**
 * `localStorage.getItem` for a current key, carrying an older build's value
 * forward on first read. Throws what `localStorage` throws, like the call it
 * replaces.
 */
export function readLocal(key: LocalKey): string | null {
  const current = window.localStorage.getItem(key);
  if (current !== null) return current;
  const old = window.localStorage.getItem(LEGACY_LOCAL_KEYS[key]);
  if (old === null) return null;
  window.localStorage.setItem(key, old);
  return old;
}
