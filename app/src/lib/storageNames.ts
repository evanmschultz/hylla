/**
 * Every localStorage key the app writes, in one place, so one test can hold
 * them to the naming rule. Settings and stores live in settings.db
 * (`appStore.ts`); these are per-window conveniences and pre-React paint
 * shadows. The sidebar's pre-settings.db keys are imported once and removed
 * (`modules/sidebar/layout.ts`), so they are not listed here.
 */
export const LOCAL_KEYS = {
  paletteMru: "hylla-palette-mru",
  miniWindowGeometry: "hylla-ui-mini-window-geom",
  themeMode: "hylla-ui-theme-shadow",
  themeId: "hylla-ui-theme-id-shadow",
  themeRecord: "hylla-ui-theme-record-shadow",
  backgroundKind: "hylla-ui-bg-kind-shadow",
  backgroundImage: "hylla-ui-bg-image-shadow",
  backgroundCleanupLedger: "hylla-background-cleanup-ledger",
  demoState: "hylla-demo-state",
  demoTheme: "hylla-demo-theme",
} as const;

export type LocalKey = (typeof LOCAL_KEYS)[keyof typeof LOCAL_KEYS];

/** The forked app's name, which a current persisted name must never carry. */
export const FORKED_APP_NAME = /terax/i;

/** Keys the forked app never wrote, so no older name can hold their value. */
type NewLocalKey =
  | typeof LOCAL_KEYS.themeRecord
  | typeof LOCAL_KEYS.demoState
  | typeof LOCAL_KEYS.demoTheme;
export const NEW_LOCAL_KEYS: ReadonlySet<LocalKey> = new Set<NewLocalKey>([
  LOCAL_KEYS.themeRecord,
  LOCAL_KEYS.demoState,
  LOCAL_KEYS.demoTheme,
]);

/**
 * The same values under the forked app's names. Read only while the current
 * key is absent, and removed once the current key holds a value: a failed
 * write leaves the old value to be read again, and a current key the app
 * later removes cannot bring the old value back.
 */
export const LEGACY_LOCAL_KEYS: Readonly<
  Record<Exclude<LocalKey, NewLocalKey>, string>
> = {
  [LOCAL_KEYS.paletteMru]: "terax-palette-mru",
  [LOCAL_KEYS.miniWindowGeometry]: "terax-ui-mini-window-geom",
  [LOCAL_KEYS.themeMode]: "terax-ui-theme-shadow",
  [LOCAL_KEYS.themeId]: "terax-ui-theme-id-shadow",
  [LOCAL_KEYS.backgroundKind]: "terax-ui-bg-kind-shadow",
  [LOCAL_KEYS.backgroundImage]: "terax-ui-bg-image-shadow",
  [LOCAL_KEYS.backgroundCleanupLedger]: "terax-background-cleanup-ledger",
};

function legacyName(key: LocalKey): string | undefined {
  return (LEGACY_LOCAL_KEYS as Readonly<Partial<Record<LocalKey, string>>>)[
    key
  ];
}

/**
 * `localStorage.getItem` for a current key, moving an older build's value
 * under it on first read. Throws what `localStorage` throws, like the call it
 * replaces.
 */
export function readLocal(key: LocalKey): string | null {
  const legacy = legacyName(key);
  const current = window.localStorage.getItem(key);
  if (legacy === undefined) return current;
  if (current !== null) {
    window.localStorage.removeItem(legacy);
    return current;
  }
  const old = window.localStorage.getItem(legacy);
  if (old === null) return null;
  window.localStorage.setItem(key, old);
  window.localStorage.removeItem(legacy);
  return old;
}

/**
 * `localStorage.removeItem` for a current key and its older name, so a value
 * removed before it was ever read cannot be carried back by {@link readLocal}.
 */
export function removeLocal(key: LocalKey): void {
  window.localStorage.removeItem(key);
  const legacy = legacyName(key);
  if (legacy !== undefined) window.localStorage.removeItem(legacy);
}
