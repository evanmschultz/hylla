import { Button } from "@/components/ui/button";
import { PhoneLinkSection } from "@/lib/remote/PhoneLinkSection";
import { useChatStore } from "@/modules/ai";
import {
  AiOpenButton,
  AiStatusBarControls,
} from "@/modules/ai/components/AiStatusBarControls";
import { LspStatusPill } from "@/modules/lsp";
import { DiagnosticsBadge } from "@/modules/statusbar/DiagnosticsBadge";
import { WorkspaceEnvSelector } from "@/modules/statusbar/WorkspaceEnvSelector";
import type { WorkspaceEnv } from "@/modules/workspace";
import CommandIcon from "@hugeicons/core-free-icons/CommandIcon";
import Settings01Icon from "@hugeicons/core-free-icons/Settings01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ReactNode } from "react";

type Props = {
  filePath: string | null;
  onWorkspaceChange: (env: WorkspaceEnv) => void;
  hasComposer: boolean;
  onOpenCommandPalette: () => void;
  onOpenSettings: () => void;
  /** The bell: the notices the desktop keeps, the same list it shows. */
  bell?: ReactNode;
};

/**
 * The foot of the phone's sidebar: what the phone's top bar and status strip
 * held, at the level the reader is at (DL-556 item 3, DL-559 item 2).
 *
 * - Status: the workspace, the language server, errors and AI. Each piece
 *   draws nothing while it has nothing to say, and with all of them quiet the
 *   row takes no room.
 * - The link to the desktop (DL-578 item 2): nothing is shown over the screen
 *   while it is up, so here is where its state, its key, Pause and Forget are.
 * - Notifications, Commands and Settings, in words.
 */
export function PhoneDrawerFoot({
  filePath,
  onWorkspaceChange,
  hasComposer,
  onOpenCommandPalette,
  onOpenSettings,
  bell,
}: Props) {
  const panelOpen = useChatStore((s) => s.panelOpen);
  const openPanel = useChatStore((s) => s.openPanel);
  return (
    <div data-testid="phone-drawer-foot" className="border-t border-border/60">
      <section
        aria-label="Status"
        data-testid="phone-drawer-status"
        className="flex flex-wrap items-center gap-2 px-4 py-2 text-body empty:hidden"
      >
        <WorkspaceEnvSelector onSelect={onWorkspaceChange} />
        <LspStatusPill filePath={filePath} />
        <DiagnosticsBadge filePath={filePath} />
        {panelOpen && hasComposer ? (
          <AiStatusBarControls />
        ) : (
          <AiOpenButton onOpen={openPanel} />
        )}
      </section>
      {/* Wraps rather than squeezes: at a big text size the buttons drop
          under the link's line. */}
      <div className="flex flex-wrap items-center gap-x-1 px-2.5 py-1">
        <PhoneLinkSection />
        {bell}
        <Button
          variant="ghost"
          size="touch"
          className="text-label text-muted-foreground"
          onClick={onOpenCommandPalette}
        >
          <HugeiconsIcon icon={CommandIcon} size={16} strokeWidth={1.75} />
          Commands
        </Button>
        <Button
          variant="ghost"
          size="touch"
          className="text-label text-muted-foreground"
          onClick={onOpenSettings}
        >
          <HugeiconsIcon icon={Settings01Icon} size={16} strokeWidth={1.75} />
          Settings
        </Button>
      </div>
    </div>
  );
}
