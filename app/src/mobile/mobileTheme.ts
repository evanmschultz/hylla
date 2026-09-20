import { applyTheme } from "@/modules/theme/applyTheme";
import { readFastMode, readFastThemeId } from "@/modules/theme/ThemeProvider";
import { getBuiltinTheme, getDefaultTheme } from "@/modules/theme/themes";

/** Absent a phone setting and before the desktop's pick arrives. */
const FIRST_RUN_MODE = "dark";

export function resolveMobileMode(
  stored: "system" | "light" | "dark",
  systemDark: boolean,
): "dark" | "light" {
  if (stored !== "system") return stored;
  return systemDark ? "dark" : "light";
}

/**
 * Paints the phone's own theme before React: xterm reads its palette from these
 * tokens once, at construction, so a late switch leaves the grid wrong. The
 * phone's setting is what it settled on last session — the desktop's pick when
 * nothing else has been chosen, since the theme authority is the desktop's.
 * Only built-in ids resolve here; a custom theme lands with the authority.
 */
export function applyMobileTheme(root: HTMLElement): void {
  const mode = resolveMobileMode(
    readFastMode(FIRST_RUN_MODE),
    typeof window === "undefined" ||
      window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  root.classList.remove("light", "dark");
  root.classList.add(mode);
  root.style.colorScheme = mode;
  applyTheme(getBuiltinTheme(readFastThemeId()) ?? getDefaultTheme(), mode);
}
