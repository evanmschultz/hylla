import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { PhoneLinkDot } from "@/lib/remote/PhoneLinkDot";
import { PhoneLinkFault } from "@/lib/remote/PhoneLinkFault";
import { PhoneWaiting } from "@/lib/remote/PhoneWaiting";
import { LspStatusPill } from "@/modules/lsp";
import { openSettingsWindow } from "@/modules/settings/openSettingsWindow";
import {
  setTerminalKeysSlot,
  setTerminalOwnerSlot,
} from "@/modules/terminal/lib/keysSlot";
import type { WorkspaceEnv } from "@/modules/workspace";
import { FloppyDiskIcon, IncognitoIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { CwdBreadcrumb } from "./CwdBreadcrumb";
import { DiagnosticsBadge } from "./DiagnosticsBadge";
import { WorkspaceEnvSelector } from "./WorkspaceEnvSelector";

type Props = {
  cwd: string | null;
  filePath?: string | null;
  home: string | null;
  onCd: (path: string) => void;
  /** Named in the breadcrumb's place while the active tab has no cwd. */
  fallbackLabel?: string | null;
  /**
   * False for a tab that has no folder, such as Welcome: a folder line there
   * would only say it has none.
   */
  showsFolder?: boolean;
  onWorkspaceChange: (env: WorkspaceEnv) => void;
  privateActive: boolean;
  /**
   * The phone: no status strip (DL-559 item 2). What stays is the terminal's
   * own row, who holds it and its keys, and an editor's Save; the status the
   * strip held is in the sidebar (`PhoneDrawerStatus`).
   */
  compact?: boolean;
  /** Active editor has unsaved edits; the phone shows a Save button. */
  saveDirty?: boolean;
  onSave?: () => void;
};

// What a private tab really does: it is never saved, so it never comes back.
const PRIVATE_LABEL = "Private: not saved";
const PRIVATE_DETAIL =
  "This tab is not saved. It won't come back after a restart.";

// A button that took focus would drop the soft keyboard mid-edit.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

export function StatusBar({
  cwd,
  filePath,
  home,
  onCd,
  fallbackLabel,
  showsFolder = true,
  onWorkspaceChange,
  privateActive,
  compact = false,
  saveDirty = false,
  onSave,
}: Props) {
  // Shared chrome, like the tab strip: the window's base, whichever view is
  // open, on the phone as on the desktop.
  if (compact) {
    return (
      <footer
        data-phone-status
        data-testid="phone-status-strip"
        // Padding on every side: a button drawn edge to edge reads as part of
        // the strip's border, and the strip is as tall as its buttons need.
        className="@container flex shrink-0 items-center gap-1 border-t border-border/60 bg-card/60 py-1 pr-1 pl-3 text-small"
      >
        {/* A strip too narrow for the name and who holds it side by side, as
            under a big text size, stacks them: both stay words on the glass. */}
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden @max-[22rem]:flex-col @max-[22rem]:items-start @max-[22rem]:justify-center @max-[22rem]:gap-0 @max-[22rem]:leading-tight">
          {/* Who holds the terminal named beside it: over the terminal, the
              mark covered the first line of its output. */}
          <div
            ref={setTerminalOwnerSlot}
            className="flex shrink-0 items-center empty:hidden"
          />
          {privateActive ? (
            <span
              role="img"
              aria-label={PRIVATE_LABEL}
              className="flex shrink-0 text-amber-700 dark:text-amber-400"
            >
              <HugeiconsIcon
                icon={IncognitoIcon}
                size={13}
                strokeWidth={2}
                aria-hidden
              />
            </span>
          ) : null}
        </div>
        {saveDirty && onSave ? (
          <Button
            variant="ghost"
            size="touch"
            className="text-label"
            aria-label="Save file"
            data-testid="status-save"
            onMouseDown={keepFocus}
            onClick={onSave}
          >
            <HugeiconsIcon icon={FloppyDiskIcon} size={16} strokeWidth={1.75} />
            Save
          </Button>
        ) : null}
        {/* The terminal puts its keys button here: the strip has width to
            spare, and a row of its own would cost the terminal two rows.
            A full 1rem off the edge: a thumb reaching the last key there
            meets the glass's curve. */}
        <div
          ref={setTerminalKeysSlot}
          data-keys-slot
          className="mr-3 flex shrink-0 items-center"
        />
      </footer>
    );
  }

  return (
    <footer className="flex h-8 shrink-0 items-center justify-between gap-3 border-t border-border/60 bg-card/60 pl-3 pr-4 text-small">
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <WorkspaceEnvSelector onSelect={onWorkspaceChange} />
        {showsFolder ? (
          <CwdBreadcrumb
            cwd={cwd}
            filePath={filePath}
            home={home}
            onCd={onCd}
            fallbackLabel={fallbackLabel}
          />
        ) : null}
        <LspStatusPill filePath={filePath ?? null} />
        <DiagnosticsBadge filePath={filePath ?? null} />
        {privateActive ? (
          // A toggletip, not a hover tooltip: pressing it is how anyone, on a
          // keyboard or a screen reader too, asks for the detail.
          <Popover>
            <PopoverTrigger asChild>
              <button
                type="button"
                className="flex shrink-0 cursor-pointer items-center gap-1 rounded-sm bg-amber-500/15 px-2 py-0.5 text-small text-amber-700 outline-none focus-visible:ring-3 focus-visible:ring-ring/30 dark:text-amber-400"
              >
                <HugeiconsIcon
                  icon={IncognitoIcon}
                  size={11}
                  strokeWidth={2}
                  aria-hidden
                />
                <span>{PRIVATE_LABEL}</span>
              </button>
            </PopoverTrigger>
            <PopoverContent
              side="top"
              align="start"
              className="w-auto max-w-64 rounded-lg p-2 text-body leading-relaxed"
            >
              {PRIVATE_DETAIL}
            </PopoverContent>
          </Popover>
        ) : null}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        {/* Desktop width only: the compact bar is also what the phone build
            renders, and the phone shows its own link dot in its shell. */}
        <PhoneLinkFault
          onOpenSettings={() => void openSettingsWindow("pairing")}
        />
        <PhoneWaiting onOpen={() => void openSettingsWindow("pairing")} />
        <PhoneLinkDot />
      </div>
    </footer>
  );
}
