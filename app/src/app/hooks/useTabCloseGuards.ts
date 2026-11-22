import { clearDraft } from "@/modules/editor/lib/drafts";
import { nextActiveInSpace, type Tab } from "@/modules/tabs";
import { leafHasForegroundProcess, leafIds } from "@/modules/terminal";
import {
  captureExplicitClose,
  type ExplicitCloseIdentity,
  endSessionExplicitly,
  isExplicitCloseCurrent,
} from "@/modules/terminal/lib/useTerminalSession";
import { useCallback, useRef, useState } from "react";

type TerminalTab = Extract<Tab, { kind: "terminal" }>;
type TerminalClose = {
  tab: TerminalTab;
  shells: ExplicitCloseIdentity[];
} & ({ leaves: number[]; pane?: never } | { pane: number });

type Params = {
  tabs: Tab[];
  disposeTab: (id: number) => void;
  disposePane?: (leafId: number) => void;
};

/**
 * Guards tab closing: dirty editors and terminals with a live foreground
 * process route through a confirmation dialog instead of closing immediately.
 * Owns the three pending-close states the dialogs render from.
 */
export function useTabCloseGuards({ tabs, disposeTab, disposePane }: Params) {
  const [terminalCloseError, setTerminalCloseError] = useState<string | null>(
    null,
  );
  const pendingTerminal = useRef<TerminalClose | null>(null);
  const ending = useRef(false);
  const currentTabs = useRef(tabs);
  currentTabs.current = tabs;
  const isCurrent = useCallback((target: TerminalClose) => {
    const tab = currentTabs.current.find((t) => t.id === target.tab.id);
    if (tab?.kind !== "terminal") return false;
    if (
      tab.remote?.sessionId !== target.tab.remote?.sessionId ||
      tab.remote?.connection !== target.tab.remote?.connection
    )
      return false;
    if (
      !target.shells.every((shell) => isExplicitCloseCurrent(shell, tab.remote))
    )
      return false;
    const leaves = leafIds(tab.paneTree);
    if (target.pane !== undefined) {
      return leaves.length > 1 && leaves.includes(target.pane);
    }
    return (
      nextActiveInSpace(currentTabs.current, tab.id) !== null &&
      leaves.length === target.leaves.length &&
      target.leaves.every((leaf) => leaves.includes(leaf))
    );
  }, []);

  const endTerminal = useCallback(
    async (target: TerminalClose) => {
      if (ending.current || !isCurrent(target)) return;
      ending.current = true;
      setTerminalCloseError(null);
      try {
        for (const shell of target.shells) {
          if (!isCurrent(target)) return;
          await endSessionExplicitly(shell.leafId, target.tab.remote, shell);
        }
        if (!isCurrent(target)) return;
        if (target.pane !== undefined) {
          if (!disposePane) throw new Error("pane close is not available");
          disposePane(target.pane);
        } else disposeTab(target.tab.id);
      } catch (e) {
        setTerminalCloseError(
          `Could not close terminal: ${e instanceof Error ? e.message : String(e)}`,
        );
      } finally {
        ending.current = false;
      }
    },
    [disposeTab, disposePane, isCurrent],
  );
  const [pendingCloseTab, setPendingCloseTab] = useState<number | null>(null);
  const [pendingTerminalCloseTab, setPendingTerminalCloseTab] = useState<
    number | null
  >(null);
  const [pendingDeleteTabs, setPendingDeleteTabs] = useState<number[] | null>(
    null,
  );

  const handleClose = useCallback(
    async (id: number) => {
      // Last tab in its space can't be closed (closeTab refuses). Skip the
      // dialog entirely so confirming it doesn't appear to silently fail.
      if (nextActiveInSpace(tabs, id) === null) return;
      const t = tabs.find((x) => x.id === id);
      if (t?.kind === "editor" && t.dirty) {
        setPendingCloseTab(id);
        return;
      }
      if (t?.kind === "terminal") {
        const leaves = leafIds(t.paneTree);
        const shells = leaves.map((leaf) =>
          captureExplicitClose(leaf, t.remote),
        );
        const target = { tab: t, leaves, shells };
        if (!isCurrent(target)) return;
        const checks = await Promise.all(
          shells.map((shell) =>
            leafHasForegroundProcess(shell.leafId, t.remote, shell),
          ),
        );
        if (!isCurrent(target)) return;
        if (checks.some(Boolean)) {
          pendingTerminal.current = target;
          setPendingTerminalCloseTab(id);
          return;
        }
        await endTerminal(target);
        return;
      }
      disposeTab(id);
    },
    [tabs, disposeTab, endTerminal, isCurrent],
  );

  const handleClosePane = useCallback(
    async (leafId: number) => {
      const tab = tabs.find(
        (t) => t.kind === "terminal" && leafIds(t.paneTree).includes(leafId),
      );
      if (tab?.kind !== "terminal") return;
      if (leafIds(tab.paneTree).length === 1) return handleClose(tab.id);
      const shell = captureExplicitClose(leafId, tab.remote);
      const target = { tab, shells: [shell], pane: leafId };
      if (!isCurrent(target)) return;
      const busy = await leafHasForegroundProcess(leafId, tab.remote, shell);
      if (!isCurrent(target)) return;
      if (busy) {
        pendingTerminal.current = target;
        setPendingTerminalCloseTab(tab.id);
      } else {
        await endTerminal(target);
      }
    },
    [tabs, handleClose, endTerminal, isCurrent],
  );

  // A file closed on purpose, saved, reverted or gone from disk, keeps no
  // recovery copy: its pane unmounts before its own editor could drop it, and
  // a copy left behind would come back as unsaved changes when the path
  // opens again.
  const dropRecoveryCopy = useCallback((id: number) => {
    const closing = currentTabs.current.find((t) => t.id === id);
    if (closing?.kind === "editor") clearDraft(closing.path);
  }, []);

  const confirmClose = useCallback(() => {
    if (pendingCloseTab !== null) {
      dropRecoveryCopy(pendingCloseTab);
      disposeTab(pendingCloseTab);
      setPendingCloseTab(null);
    }
  }, [pendingCloseTab, disposeTab, dropRecoveryCopy]);

  const cancelClose = useCallback(() => {
    setPendingCloseTab(null);
  }, []);

  const confirmTerminalClose = useCallback(async () => {
    const target = pendingTerminal.current;
    pendingTerminal.current = null;
    setPendingTerminalCloseTab(null);
    if (target !== null) await endTerminal(target);
  }, [endTerminal]);

  const cancelTerminalClose = useCallback(() => {
    pendingTerminal.current = null;
    setPendingTerminalCloseTab(null);
  }, []);

  const confirmDeleteClose = useCallback(() => {
    if (pendingDeleteTabs !== null) {
      for (const id of pendingDeleteTabs) {
        dropRecoveryCopy(id);
        disposeTab(id);
      }
      setPendingDeleteTabs(null);
    }
  }, [pendingDeleteTabs, disposeTab, dropRecoveryCopy]);

  const cancelDeleteClose = useCallback(() => {
    setPendingDeleteTabs(null);
  }, []);

  const handlePathDeleted = useCallback(
    (path: string) => {
      const dirty: number[] = [];
      for (const t of tabs) {
        if (t.kind !== "editor") continue;
        if (t.path !== path && !t.path.startsWith(`${path}/`)) continue;
        if (t.dirty) {
          dirty.push(t.id);
        } else {
          disposeTab(t.id);
        }
      }
      if (dirty.length > 0) setPendingDeleteTabs(dirty);
    },
    [tabs, disposeTab],
  );

  return {
    terminalCloseError,
    handleClosePane,
    pendingCloseTab,
    pendingTerminalCloseTab,
    pendingDeleteTabs,
    handleClose,
    confirmClose,
    cancelClose,
    confirmTerminalClose,
    cancelTerminalClose,
    confirmDeleteClose,
    cancelDeleteClose,
    handlePathDeleted,
  };
}
