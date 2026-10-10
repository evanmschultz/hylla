import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { create } from "zustand";
import {
  isSettingsPart,
  SETTINGS_PARTS,
  type SettingsPlace,
  type SettingsTab,
} from "./openSettingsWindow";

export const ALL_SETTINGS_TABS: readonly SettingsTab[] = [
  "general",
  "editor",
  "terminals",
  "sidebar",
  "board",
  "themes",
  "shortcuts",
  "models",
  "agents",
  "harness",
  "prompts",
  "pairing",
  "trust",
  "about",
];

/**
 * Desktop-only on the phone: pairing pairs a phone to THIS machine, the AI
 * tabs manage keys the link refuses to carry (`secrets_*` is not allowlisted),
 * and trust revoke is not on the link's allowlist.
 */
const PHONE_HIDDEN_TABS: ReadonlySet<SettingsTab> = new Set([
  "pairing",
  "models",
  "agents",
  "trust",
]);

/**
 * The one switch for phone chrome. Window width never decides it: a narrow
 * desktop window is still the desktop app.
 */
export function isPhoneBuild(): boolean {
  return import.meta.env.MODE === "mobile";
}

export function visibleSettingsTabs(): SettingsTab[] {
  // Agents holds only the in-app chat's personas and snippets.
  const tabs = AI_CHAT_ON_THIS_BUILD
    ? ALL_SETTINGS_TABS
    : ALL_SETTINGS_TABS.filter((t) => t !== "agents");
  if (!isPhoneBuild()) return [...tabs];
  return tabs.filter((t) => !PHONE_HIDDEN_TABS.has(t));
}

type SettingsSheetState = {
  open: boolean;
  /** A tab, or a part of one (`SETTINGS_PARTS`); the sheet resolves it. */
  tab: SettingsPlace;
  show: (place?: SettingsPlace) => void;
  close: () => void;
};

export const useSettingsSheet = create<SettingsSheetState>((set) => ({
  open: false,
  tab: "general",
  show: (place) => {
    const wanted = place ?? "general";
    // A part opens when its tab shows on this build.
    const tab = isSettingsPart(wanted) ? SETTINGS_PARTS[wanted].tab : wanted;
    set({
      open: true,
      tab: visibleSettingsTabs().includes(tab) ? wanted : "general",
    });
  },
  close: () => set({ open: false }),
}));
