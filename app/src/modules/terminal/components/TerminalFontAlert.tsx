import { useSyncExternalStore } from "react";
import { terminalFontField } from "@/modules/settings/fontSettings";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  dismissTerminalFontRefusal,
  subscribeTerminalFontRefusal,
  terminalFontRefusal,
} from "../lib/terminalFace";
import { TerminalAlert } from "./TerminalAlert";

/** The label of each box that can set the terminal's font, as Settings shows it. */
const BOX = { terminal: "Terminal font", code: "Code font" } as const;

/**
 * The terminal's font could not be loaded, so it draws with a fallback. Said
 * here because the wrong font is otherwise easy to miss and hard to explain,
 * with the box that sets it, so the fix is one step.
 */
export function TerminalFontAlert() {
  const refusal = useSyncExternalStore(
    subscribeTerminalFontRefusal,
    terminalFontRefusal,
    () => null,
  );
  const box = BOX[usePreferencesStore(terminalFontField)];
  if (refusal === null) return null;
  return (
    <TerminalAlert
      testId="terminal-font-alert"
      title="Terminal font not loaded."
      what={`The terminal can't draw "${refusal.font}", so it uses a fallback font. Change it in Settings, General, ${box}.`}
      reason={refusal.reason}
      onDismiss={dismissTerminalFontRefusal}
    />
  );
}
