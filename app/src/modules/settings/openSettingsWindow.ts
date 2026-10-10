import { invoke } from "@tauri-apps/api/core";
import { isPhoneBuild, useSettingsSheet } from "./settingsSheet";

export type SettingsTab =
  | "general"
  | "editor"
  | "sidebar"
  | "board"
  | "themes"
  | "shortcuts"
  | "terminals"
  | "models"
  | "agents"
  | "harness"
  | "prompts"
  | "pairing"
  | "trust"
  | "about";

/**
 * The phone opens settings in-app: every invoke there crosses the link, so
 * `open_settings_window` would pop a window on the DESKTOP the phone user
 * cannot see.
 */
export async function openSettingsWindow(tab?: SettingsTab): Promise<void> {
  if (isPhoneBuild()) {
    useSettingsSheet.getState().show(tab);
    return;
  }
  await invoke("open_settings_window", { tab: tab ?? null });
}
