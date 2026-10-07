import { useSyncExternalStore } from "react";
import {
  type ClipboardFailure,
  clipboardFailure,
  dismissClipboardFailure,
  subscribeClipboardFailure,
} from "../lib/terminalClipboard";
import { TerminalAlert } from "./TerminalAlert";

const WORDING: Record<ClipboardFailure["action"], [string, string]> = {
  paste: ["Paste failed.", "Hylla could not paste into the terminal."],
  copy: ["Copy failed.", "Hylla could not write to the clipboard."],
  drop: ["Drop failed.", "Hylla could not type the file's path."],
};

/**
 * A terminal copy, paste or file drop that did not land. It stays until
 * dismissed or until the next action of the same kind works.
 */
export function ClipboardAlert() {
  const failure = useSyncExternalStore(
    subscribeClipboardFailure,
    clipboardFailure,
    () => null,
  );
  if (failure === null) return null;
  const [title, what] = WORDING[failure.action];
  return (
    <TerminalAlert
      testId="terminal-clipboard-alert"
      title={title}
      what={what}
      reason={failure.reason}
      onDismiss={dismissClipboardFailure}
    />
  );
}
