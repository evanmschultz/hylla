import type { Tab, TerminalTab } from "@/modules/tabs";
import { givenTitle, sessionName } from "@/modules/tabs/lib/sessionName";
import {
  refreshTerminalNames,
  renameTerminal,
  resetTerminalModes,
  startTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import {
  ptyIdForLeaf,
  subscribeAnyPtyId,
} from "@/modules/terminal/lib/useTerminalSession";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/** The terminal a tab shows: its active pane's, or the desktop's it mirrors. */
export function sessionOfTab(tab: TerminalTab): number | null {
  return tab.remote?.sessionId ?? ptyIdForLeaf(tab.activeLeafId);
}

/**
 * Keeps every terminal tab named as the terminal service names its terminal,
 * the same name the phone shows. A name this tab held on its own from before
 * names were kept with the terminal is handed to the service once, so it is
 * kept and shared from then on.
 */
export function useTerminalNameSync(
  tabs: Tab[],
  setSessionTitles: (titleOf: (tab: TerminalTab) => string | undefined) => void,
  updateTab: (id: number, patch: { customTitle: string }) => void,
): void {
  const names = useTerminalNames((s) => s.names);
  const sessions = useTerminalNames((s) => s.sessions);
  const [bound, setBound] = useState(0);

  useEffect(() => {
    startTerminalNames();
    // A pane got its shell, or lost it: the list changed.
    return subscribeAnyPtyId(() => {
      setBound((n) => n + 1);
      void refreshTerminalNames();
    });
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `bound` re-reads which shell each pane runs
  useEffect(() => {
    setSessionTitles((t) => {
      const id = sessionOfTab(t);
      return id === null ? undefined : names.get(id);
    });
  }, [names, tabs, bound, setSessionTitles]);

  const handed = useRef(new Set<number>());
  useEffect(() => {
    for (const t of tabs) {
      if (t.kind !== "terminal") continue;
      const id = sessionOfTab(t);
      if (id === null || handed.current.has(id)) continue;
      const own = givenTitle(t.customTitle, id);
      if (own === undefined) continue;
      const session = sessions.find((s) => s.id === id);
      if (session === undefined || session.name !== null) continue;
      handed.current.add(id);
      renameTerminal(id, own)
        .then(() => updateTab(t.id, { customTitle: "" }))
        .catch((e: unknown) => {
          // The tab keeps its name; the person hears why the terminal
          // could not, as a name past the declared limit is.
          console.error(`[hylla] keeping the name of terminal ${id}:`, e);
          toast.error("Could not keep this tab's name with its terminal", {
            description: String(e),
          });
        });
    }
  }, [tabs, sessions, updateTab]);
}

/**
 * Renames the terminal a tab shows, kept by the terminal service so the phone
 * shows it too. A tab with no terminal yet keeps the name on itself.
 */
export function useRenameTerminalTab(
  tabsRef: { current: Tab[] },
  updateTab: (id: number, patch: { customTitle: string }) => void,
): (id: number, title: string) => void {
  return useCallback(
    (id: number, title: string) => {
      const tab = tabsRef.current.find((t) => t.id === id);
      const session = tab?.kind === "terminal" ? sessionOfTab(tab) : null;
      if (session === null) {
        updateTab(id, { customTitle: title.trim() });
        return;
      }
      renameTerminal(session, title)
        .then(() => updateTab(id, { customTitle: "" }))
        .catch((e: unknown) => {
          toast.error("Could not rename the terminal", {
            description: String(e),
          });
        });
    },
    [tabsRef, updateTab],
  );
}

/** Resets the modes the terminal `tab` shows, and says what happened. */
export function resetTabTerminal(tab: Tab | null): void {
  const session = tab?.kind === "terminal" ? sessionOfTab(tab) : null;
  if (session === null) {
    toast.error("There is no terminal here to reset");
    return;
  }
  resetTerminalModes(session)
    .then(() =>
      toast.success(`Reset “${sessionName(session)}”`, {
        description:
          "Mouse reporting and the full-screen mode are off. The cursor shows.",
      }),
    )
    .catch((e: unknown) =>
      toast.error("Could not reset the terminal", { description: String(e) }),
    );
}
