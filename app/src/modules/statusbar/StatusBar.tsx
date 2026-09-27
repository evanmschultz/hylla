import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useChatStore } from "@/modules/ai";
import { AgentStatusPill } from "@/modules/ai/components/AgentStatusPill";
import {
  AiOpenButton,
  AiStatusBarControls,
} from "@/modules/ai/components/AiStatusBarControls";
import { PhoneLinkDot } from "@/lib/remote/PhoneLinkDot";
import { PhoneLinkFault } from "@/lib/remote/PhoneLinkFault";
import { PhoneWaiting } from "@/lib/remote/PhoneWaiting";
import { openSettingsWindow } from "@/modules/settings/openSettingsWindow";
import { LspStatusPill } from "@/modules/lsp";
import type { WorkspaceEnv } from "@/modules/workspace";
import {
  FloppyDiskIcon,
  IncognitoIcon,
  MoreHorizontalIcon,
} from "@hugeicons/core-free-icons";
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
  onWorkspaceChange: (env: WorkspaceEnv) => void;
  onOpenMini: () => void;
  /** Only rendered when the AI panel is open and a key is loaded. */
  hasComposer: boolean;
  privateActive: boolean;
  /** Phone width: breadcrumb only, everything else behind one overflow. */
  compact?: boolean;
  /** Active editor has unsaved edits; phone width shows a Save button. */
  saveDirty?: boolean;
  onSave?: () => void;
};

/**
 * The trigger sits in the bottom-right corner, so every edge but the top is a
 * collision; `sticky: "always"` keeps the menu on screen even when the trigger
 * is scrolled or zoomed partly out of the visual viewport.
 */
export const COMPACT_MENU_POSITION = {
  side: "top",
  align: "end",
  avoidCollisions: true,
  collisionPadding: 8,
  sticky: "always",
} as const;

// A button that took focus would drop the soft keyboard mid-edit.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

export function StatusBar({
  cwd,
  filePath,
  home,
  onCd,
  fallbackLabel,
  onWorkspaceChange,
  onOpenMini,
  hasComposer,
  privateActive,
  compact = false,
  saveDirty = false,
  onSave,
}: Props) {
  const panelOpen = useChatStore((s) => s.panelOpen);
  const openPanel = useChatStore((s) => s.openPanel);

  if (compact) {
    return (
      <footer className="flex h-11 shrink-0 items-center gap-1 border-t border-border/60 bg-card/60 pl-3 text-[11px]">
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          <CwdBreadcrumb
            cwd={cwd}
            filePath={filePath}
            home={home}
            onCd={onCd}
            fallbackLabel={fallbackLabel}
          />
          {privateActive ? (
            <HugeiconsIcon
              icon={IncognitoIcon}
              size={13}
              strokeWidth={2}
              className="shrink-0 text-amber-700 dark:text-amber-400"
              aria-label="Private: hidden from AI"
            />
          ) : null}
        </div>
        {saveDirty && onSave ? (
          <Button
            variant="ghost"
            size="sm"
            className="h-11 shrink-0 gap-1.5 px-3 text-[13px]"
            aria-label="Save file"
            onMouseDown={keepFocus}
            onClick={onSave}
          >
            <HugeiconsIcon icon={FloppyDiskIcon} size={16} strokeWidth={1.75} />
            Save
          </Button>
        ) : null}
        <Popover>
          <PopoverTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              className="size-11 shrink-0 text-muted-foreground"
              aria-label="More status"
            >
              <HugeiconsIcon
                icon={MoreHorizontalIcon}
                size={16}
                strokeWidth={1.75}
              />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            {...COMPACT_MENU_POSITION}
            className="flex max-h-(--radix-popover-content-available-height) w-auto max-w-(--radix-popover-content-available-width) flex-col items-start gap-2 overflow-y-auto p-2 text-[11px]"
          >
            <WorkspaceEnvSelector onSelect={onWorkspaceChange} />
            <LspStatusPill filePath={filePath ?? null} />
            <DiagnosticsBadge filePath={filePath ?? null} />
            <AgentStatusPill onClick={onOpenMini} />
            {panelOpen && hasComposer ? (
              <AiStatusBarControls />
            ) : (
              <AiOpenButton onOpen={openPanel} />
            )}
            {/* Every pill above renders nothing when idle, and on the phone
                several never render; without this the menu opens blank. */}
            <p className="hidden px-1 text-muted-foreground only:block">
              No status to report
            </p>
          </PopoverContent>
        </Popover>
      </footer>
    );
  }

  return (
    <footer className="flex h-8 shrink-0 items-center justify-between gap-3 border-t border-border/60 bg-card/60 pl-3 pr-4 text-[11px]">
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <WorkspaceEnvSelector onSelect={onWorkspaceChange} />
        <CwdBreadcrumb
          cwd={cwd}
          filePath={filePath}
          home={home}
          onCd={onCd}
          fallbackLabel={fallbackLabel}
        />
        <LspStatusPill filePath={filePath ?? null} />
        <DiagnosticsBadge filePath={filePath ?? null} />
        {privateActive ? (
          <Tooltip>
            <TooltipTrigger asChild>
              <span className="flex shrink-0 cursor-default items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 dark:text-amber-400">
                <HugeiconsIcon icon={IncognitoIcon} size={11} strokeWidth={2} />
                <span>Private: hidden from AI</span>
              </span>
            </TooltipTrigger>
            <TooltipContent
              side="top"
              className="max-w-64 text-[11px] leading-relaxed"
            >
              AI can't see this terminal's output. Use it for secrets, SSH, or
              anything you don't want sent to the model.
            </TooltipContent>
          </Tooltip>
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
        <AgentStatusPill onClick={onOpenMini} />
        {panelOpen && hasComposer ? (
          <AiStatusBarControls />
        ) : (
          <AiOpenButton onOpen={openPanel} />
        )}
      </div>
    </footer>
  );
}
