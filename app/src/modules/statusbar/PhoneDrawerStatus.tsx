import { useChatStore } from "@/modules/ai";
import {
  AiOpenButton,
  AiStatusBarControls,
} from "@/modules/ai/components/AiStatusBarControls";
import { LspStatusPill } from "@/modules/lsp";
import type { WorkspaceEnv } from "@/modules/workspace";
import { DiagnosticsBadge } from "./DiagnosticsBadge";
import { WorkspaceEnvSelector } from "./WorkspaceEnvSelector";

/**
 * What the phone's status strip held behind its one icon, now in the sidebar
 * at the level the reader is at (DL-559 item 2): the workspace, the language
 * server, errors and AI. Each piece draws nothing while it has nothing to
 * say, and with all of them quiet the section takes no room at all.
 */
export function PhoneDrawerStatus({
  filePath,
  onWorkspaceChange,
  hasComposer,
}: {
  filePath: string | null;
  onWorkspaceChange: (env: WorkspaceEnv) => void;
  hasComposer: boolean;
}) {
  const panelOpen = useChatStore((s) => s.panelOpen);
  const openPanel = useChatStore((s) => s.openPanel);
  return (
    <section
      aria-label="Status"
      data-testid="phone-drawer-status"
      className="flex flex-wrap items-center gap-2 border-t border-border/60 px-4 py-2 text-[0.8125rem] empty:hidden"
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
  );
}
