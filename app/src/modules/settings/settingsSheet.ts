import { create } from "zustand";
import type { SettingsTab } from "./openSettingsWindow";

export const ALL_SETTINGS_TABS: readonly SettingsTab[] = [
  "general",
  "editor",
  "themes",
  "shortcuts",
  "models",
  "agents",
  "harness",
  "prompts",
  "pairing",
  "about",
];

/** Below the desktop layout's 768 px breakpoint. */
export const COMPACT_QUERY = "(max-width: 767px)";

/**
 * Desktop-only on the phone: pairing pairs a phone to THIS machine, and the
 * AI tabs manage keys the link refuses to carry (`secrets_*` is not allowlisted).
 */
const PHONE_HIDDEN_TABS: ReadonlySet<SettingsTab> = new Set([
  "pairing",
  "models",
  "agents",
]);

export function isPhoneBuild(): boolean {
  return import.meta.env.MODE === "mobile";
}

/** Read per call: a desktop window crossing the breakpoint changes the answer. */
export function isCompactViewport(): boolean {
  if (isPhoneBuild()) return true;
  if (typeof window === "undefined" || !window.matchMedia) return false;
  return window.matchMedia(COMPACT_QUERY).matches;
}

export function visibleSettingsTabs(): SettingsTab[] {
  if (!isPhoneBuild()) return [...ALL_SETTINGS_TABS];
  return ALL_SETTINGS_TABS.filter((t) => !PHONE_HIDDEN_TABS.has(t));
}

type SettingsSheetState = {
  open: boolean;
  tab: SettingsTab;
  show: (tab?: SettingsTab) => void;
  close: () => void;
};

export const useSettingsSheet = create<SettingsSheetState>((set) => ({
  open: false,
  tab: "general",
  show: (tab) => {
    const wanted = tab ?? "general";
    set({
      open: true,
      tab: visibleSettingsTabs().includes(wanted) ? wanted : "general",
    });
  },
  close: () => set({ open: false }),
}));
