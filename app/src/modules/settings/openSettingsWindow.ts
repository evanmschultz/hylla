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
 * A part of a tab that Settings can open at: the tab, and the row it lands
 * on, by the title its row carries (`data-setting-title`). A part below the
 * tab's first rows is out of sight when the tab opens at its top.
 */
export const SETTINGS_PARTS = {
  "terminal-sessions": { tab: "terminals", title: "Terminal sessions" },
} as const satisfies Record<string, { tab: SettingsTab; title: string }>;

export type SettingsPart = keyof typeof SETTINGS_PARTS;

/** Where Settings opens: a tab at its top, or a part of one. */
export type SettingsPlace = SettingsTab | SettingsPart;

export function isSettingsPart(place: string): place is SettingsPart {
  return Object.keys(SETTINGS_PARTS).includes(place);
}

/**
 * The phone opens settings in-app: every invoke there crosses the link, so
 * `open_settings_window` would pop a window on the DESKTOP the phone user
 * cannot see.
 */
export async function openSettingsWindow(place?: SettingsPlace): Promise<void> {
  if (isPhoneBuild()) {
    useSettingsSheet.getState().show(place);
    return;
  }
  await invoke("open_settings_window", { tab: place ?? null });
}
