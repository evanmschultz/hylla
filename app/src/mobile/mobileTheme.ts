import {
  type FastThemeMode,
  paintStoredTheme,
  resolveFastMode,
} from "@/modules/theme/fastPath";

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
 *
 * The first-run fallback is deliberately NOT named here: the pair and lock
 * screens paint from this call and the terminal paints from `ThemeProvider`,
 * so a second answer in this file is a phone that changes mode mid-launch.
 */
export function applyMobileTheme(root: HTMLElement): void {
  paintStoredTheme(root);
}
