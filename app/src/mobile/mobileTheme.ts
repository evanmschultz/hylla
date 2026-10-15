import {
  type FastThemeMode,
  paintStoredTheme,
  resolveFastMode,
} from "@/modules/theme/fastPath";
import { withoutTransitions } from "@/modules/theme/withoutTransitions";
import * as React from "react";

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

/**
 * Repaints `root` whenever the device switches between light and dark, for as
 * long as `active` holds. The pair and lock screens draw before the app, so
 * nothing else follows the switch for them: painted once, a lock screen stays
 * dark under a light status bar, whose black clock then sits on black.
 * Off while the app is up, whose theme follows the switch itself.
 */
export function useFollowSystemTheme(
  active: boolean,
  root: HTMLElement = document.documentElement,
): void {
  React.useEffect(() => {
    if (!active) return;
    let mq: MediaQueryList;
    try {
      mq = window.matchMedia("(prefers-color-scheme: dark)");
    } catch {
      // A webview that refuses the query never reports a switch either.
      return;
    }
    // In one step, as the app's own theme swaps: a fade would show every
    // control half in the old mode, washed out, for its whole length.
    const repaint = () => {
      withoutTransitions(() => {
        paintStoredTheme(root);
      });
    };
    // A switch while the app held the theme was the app's to follow; the
    // screen that takes over paints what the device asks for now.
    repaint();
    mq.addEventListener("change", repaint);
    return () => mq.removeEventListener("change", repaint);
  }, [active, root]);
}
