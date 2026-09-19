import { invoke } from "@tauri-apps/api/core";
import { isCompactViewport, useSettingsSheet } from "./settingsSheet";

export type SettingsTab =
  | "general"
  | "editor"
  | "themes"
  | "shortcuts"
  | "models"
  | "agents"
  | "harness"
  | "prompts"
  | "pairing"
  | "about";

/**
 * Compact and phone open settings in-app. On the phone every invoke crosses
 * the link, so `open_settings_window` would pop a window on the DESKTOP the
 * phone user cannot see.
 */
export async function openSettingsWindow(tab?: SettingsTab): Promise<void> {
  if (isCompactViewport()) {
    useSettingsSheet.getState().show(tab);
    return;
  }
  await invoke("open_settings_window", { tab: tab ?? null });
}
