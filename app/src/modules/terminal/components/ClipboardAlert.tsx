import { Button } from "@/components/ui/button";
import { useSyncExternalStore } from "react";
import {
  type ClipboardFailure,
  clipboardFailure,
  dismissClipboardFailure,
  subscribeClipboardFailure,
} from "../lib/terminalClipboard";

const WORDING: Record<ClipboardFailure["action"], [string, string]> = {
  paste: ["Paste failed.", "Hylla could not paste into the terminal."],
  copy: ["Copy failed.", "Hylla could not write to the clipboard."],
  drop: ["Drop failed.", "Hylla could not type the file's path."],
};

/**
 * A terminal copy, paste or file drop that did not land. Drawn over the
 * terminal so the grid keeps its size; it stays until dismissed or until the
 * next action of the same kind works.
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
    <div
      role="alert"
      data-tone="error"
      data-testid="terminal-clipboard-alert"
      className="absolute inset-x-2 bottom-2 z-20 flex items-start gap-2 rounded-md border border-destructive/50 bg-background px-3 py-2 text-sm shadow-md"
    >
      <div className="min-w-0 flex-1">
        <p className="font-medium text-destructive">{title}</p>
        <p>{what}</p>
        <p className="break-words text-muted-foreground">
          Reason: {failure.reason}
        </p>
      </div>
      <Button
        variant="ghost"
        size="sm"
        onMouseDown={(e) => e.preventDefault()}
        onClick={dismissClipboardFailure}
      >
        Dismiss
      </Button>
    </div>
  );
}
