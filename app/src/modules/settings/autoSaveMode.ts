export const AUTO_SAVE_MODES = [
  "off",
  "afterDelay",
  "onFocusChange",
  "onWindowChange",
] as const;

export type AutoSaveMode = (typeof AUTO_SAVE_MODES)[number];

export const AUTO_SAVE_MODE_DEFAULT: AutoSaveMode = "off";

export function isAutoSaveMode(v: unknown): v is AutoSaveMode {
  return (
    typeof v === "string" && (AUTO_SAVE_MODES as readonly string[]).includes(v)
  );
}

/**
 * A stored mode wins. Otherwise the old boolean decides: `true` was the only
 * mode that existed, save-after-delay.
 */
export function resolveAutoSaveMode(
  stored: unknown,
  legacyEnabled: unknown,
): AutoSaveMode {
  if (isAutoSaveMode(stored)) return stored;
  return legacyEnabled === true ? "afterDelay" : AUTO_SAVE_MODE_DEFAULT;
}
