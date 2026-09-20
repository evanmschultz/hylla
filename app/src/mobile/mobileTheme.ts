import {
  type FastThemeMode,
  paintStoredTheme,
  resolveFastMode,
} from "@/modules/theme/fastPath";

/** Absent a phone setting and before the desktop's pick arrives. */
const FIRST_RUN_MODE = "dark";

export function resolveMobileMode(
  stored: FastThemeMode,
  systemDark: boolean,
): "dark" | "light" {
  return resolveFastMode(stored, systemDark);
}

/**
 * Paints the phone's own theme before React: xterm reads its palette from these
 * tokens once, at construction, so a late switch leaves the grid wrong. The
 * phone's setting is what it settled on last session — the desktop's pick when
 * nothing else has been chosen, since the theme authority is the desktop's.
 */
export function applyMobileTheme(root: HTMLElement): void {
  paintStoredTheme(root, FIRST_RUN_MODE);
}
