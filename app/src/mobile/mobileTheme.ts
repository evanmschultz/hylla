import { applyTheme } from "@/modules/theme/applyTheme";
import { getDefaultTheme } from "@/modules/theme/themes";

/**
 * The phone wears the desktop's default theme in dark mode through the same
 * engine, before first paint: xterm reads its palette from these tokens once,
 * at construction, so a late switch would leave the grid in the wrong colours.
 */
export function applyMobileTheme(root: HTMLElement): void {
  root.classList.remove("light");
  root.classList.add("dark");
  root.style.colorScheme = "dark";
  applyTheme(getDefaultTheme(), "dark");
}
