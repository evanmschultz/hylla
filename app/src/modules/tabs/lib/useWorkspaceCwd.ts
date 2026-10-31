import { findLeafCwd } from "@/modules/terminal/lib/panes";
import { useCallback, useEffect, useMemo, useRef } from "react";
import type { Tab, TerminalTab } from "./useTabs";

type Result = {
  explorerRoot: string | null;
  inheritedCwdForNewTab: () => string | undefined;
};

/**
 * The folder each terminal's shell is in, as the terminal service reports it.
 * A phone's tab mirrors a desktop terminal and carries no folder of its own:
 * the link passes on no shell's folder reports. Without this, a phone working
 * in a project would be said to work in the desktop's home.
 */
export type ShellFolders = {
  /** The folder the tab's shell is in now, as best known. */
  folderOf: (tab: TerminalTab) => string | null;
  /** The folder of the terminal that last printed anything, if any. */
  latest: string | null;
};

const OWN_FOLDERS: ShellFolders = {
  folderOf: (tab) => tab.cwd ?? null,
  latest: null,
};

/**
 * The folder a terminal tab is in, as its footer names it: its active pane's
 * own report first, else the tab's, else what the terminal service reports
 * for its shell. A tab given a running shell hears no report of its own until
 * the shell's next prompt, and is in that folder all the same.
 */
export function terminalTabCwd(
  tab: TerminalTab,
  shells: ShellFolders,
): string | null {
  return (
    findLeafCwd(tab.paneTree, tab.activeLeafId) ??
    tab.cwd ??
    shells.folderOf(tab)
  );
}

export function useWorkspaceCwd(
  activeTab: Tab | undefined,
  tabs: Tab[],
  home: string | null,
  shells: ShellFolders = OWN_FOLDERS,
): Result {
  const lastTerminalCwd = useRef<string | null>(null);
  // The tab itself, not its folder then: a mirrored tab's folder arrives
  // after it is shown, and follows its shell from then on.
  const lastTerminalId = useRef<number | null>(null);

  const { folderOf, latest } = shells;
  // Kept as `folderOf` says it, never as the tab carries it: a phone's tab
  // carries the folder it was opened with, which its shell has since left.
  useEffect(() => {
    if (activeTab?.kind !== "terminal") return;
    lastTerminalId.current = activeTab.id;
    const folder = folderOf(activeTab);
    if (folder) lastTerminalCwd.current = folder;
  }, [activeTab, folderOf]);

  const explorerRoot = useMemo<string | null>(() => {
    if (activeTab?.kind === "terminal") {
      const own = folderOf(activeTab);
      if (own) return own;
    }
    const last = tabs.find(
      (t): t is TerminalTab =>
        t.kind === "terminal" && t.id === lastTerminalId.current,
    );
    const lastFolder = last === undefined ? null : folderOf(last);
    if (lastFolder) return lastFolder;
    if (lastTerminalCwd.current) return lastTerminalCwd.current;
    for (const t of tabs) {
      if (t.kind !== "terminal") continue;
      const folder = folderOf(t);
      if (folder) return folder;
    }
    // A phone showing none of the desktop's terminals still works where the
    // desktop does; the desktop's home is no project.
    return latest ?? home;
  }, [activeTab, tabs, home, folderOf, latest]);

  const inheritedCwdForNewTab = useCallback((): string | undefined => {
    if (activeTab?.kind === "terminal" && activeTab.cwd) return activeTab.cwd;
    // Editor tabs inherit the last terminal's cwd (or workspace home), not
    // the file's folder — opening a new terminal from a file shouldn't
    // hijack the user's working directory context.
    return lastTerminalCwd.current ?? home ?? undefined;
  }, [activeTab, home]);

  return { explorerRoot, inheritedCwdForNewTab };
}
