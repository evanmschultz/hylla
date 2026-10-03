export const AUTO_SAVE_MODES = [
  "off",
  "afterDelay",
  "onFocusChange",
  "onWindowChange",
] as const;

export type AutoSaveMode = (typeof AUTO_SAVE_MODES)[number];

/** Leaving the editor saves: nothing typed is lost, and no save interrupts typing. */
export const AUTO_SAVE_MODE_DEFAULT: AutoSaveMode = "onFocusChange";

export function isAutoSaveMode(v: unknown): v is AutoSaveMode {
  return (
    typeof v === "string" && (AUTO_SAVE_MODES as readonly string[]).includes(v)
  );
}

/**
 * A stored mode wins. Otherwise the old boolean decides, since it was a choice
 * too: `true` was the only mode that existed, save-after-delay, and `false`
 * was off. With neither, the default.
 */
export function resolveAutoSaveMode(
  stored: unknown,
  legacyEnabled: unknown,
): AutoSaveMode {
  if (isAutoSaveMode(stored)) return stored;
  if (legacyEnabled === true) return "afterDelay";
  if (legacyEnabled === false) return "off";
  return AUTO_SAVE_MODE_DEFAULT;
}
