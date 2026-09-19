import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";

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

/** Shown instead of a settings window on the phone; the in-app sheet is not built yet. */
export const PHONE_SETTINGS_NOTE = "Settings on the phone come next";

/**
 * Opens the desktop settings window. On the phone build every invoke crosses
 * the link, so `open_settings_window` would pop a window on the DESKTOP the
 * phone user cannot see; show a visible note instead of a silent no-op.
 */
export async function openSettingsWindow(tab?: SettingsTab): Promise<void> {
  if (import.meta.env.MODE === "mobile") {
    toast(PHONE_SETTINGS_NOTE);
    return;
  }
  await invoke("open_settings_window", { tab: tab ?? null });
}
