import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { type ReactElement, useState } from "react";
import { focusSlot, getSlotForLeaf } from "../lib/rendererPool";
import {
  readTerminalClipboard,
  writeTerminalClipboard,
} from "../lib/terminalClipboard";

const ITEM = "gap-2 rounded-sm px-2.5 py-1.5 text-[0.8125rem]";

/** Pastes into the terminal on screen for `leafId`; an empty read still pastes. */
export async function pasteIntoLeaf(leafId: number): Promise<void> {
  const text = await readTerminalClipboard();
  if (text !== null) getSlotForLeaf(leafId)?.term.paste(text);
}

/**
 * The terminal's own Copy and Paste on a right-click. The page guard keeps
 * WebKit's page menu (Reload and browser items) off the whole window, so the
 * terminal answers the click itself, through the same clipboard as Cmd+C and
 * Cmd+V. The phone has no right-click; its long-press selects a word instead.
 */
export function TerminalClipboardMenu({
  leafId,
  children,
}: {
  leafId: number;
  children: ReactElement;
}) {
  const [selection, setSelection] = useState("");
  return (
    <ContextMenu
      onOpenChange={(open) => {
        if (open)
          setSelection(getSlotForLeaf(leafId)?.term.getSelection() ?? "");
      }}
    >
      <ContextMenuTrigger
        asChild
        disabled={isPhoneBuild()}
        data-testid="terminal-clipboard-trigger"
      >
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent
        className="min-w-32 p-1"
        data-testid="terminal-clipboard-menu"
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          focusSlot(leafId);
        }}
      >
        <ContextMenuItem
          className={ITEM}
          disabled={selection === ""}
          onSelect={() => void writeTerminalClipboard(selection)}
        >
          Copy
        </ContextMenuItem>
        <ContextMenuItem
          className={ITEM}
          onSelect={() => void pasteIntoLeaf(leafId)}
        >
          Paste
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
