import { useSyncExternalStore } from "react";
import {
  dismissTerminalFontRefusal,
  subscribeTerminalFontRefusal,
  terminalFontRefusal,
} from "../lib/terminalFace";
import { TerminalAlert } from "./TerminalAlert";

/**
 * The terminal's font could not be loaded, so it draws with a fallback. Said
 * here because the wrong font is otherwise easy to miss and hard to explain.
 */
export function TerminalFontAlert() {
  const refusal = useSyncExternalStore(
    subscribeTerminalFontRefusal,
    terminalFontRefusal,
    () => null,
  );
  if (refusal === null) return null;
  return (
    <TerminalAlert
      testId="terminal-font-alert"
      title="Terminal font not loaded."
      what={`The terminal can't draw "${refusal.font}", so it uses a fallback font. Change it in Settings, General, Terminal.`}
      reason={refusal.reason}
      onDismiss={dismissTerminalFontRefusal}
    />
  );
}
