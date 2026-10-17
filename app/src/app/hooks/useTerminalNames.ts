import { isLinkFailure } from "@/mobile/ipc/routes";
import type { Tab, TerminalTab } from "@/modules/tabs";
import { givenTitle, sessionName } from "@/modules/tabs/lib/sessionName";
import type { ShellFolders } from "@/modules/tabs/lib/useWorkspaceCwd";
import { leafIds, leafPtys } from "@/modules/terminal/lib/panes";
import {
  refreshTerminalNames,
  renameTerminal,
  resetTerminalModes,
  startTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import {
  claimEndedShell,
  desktopPtyForLeaf,
  endedNotice,
  ptyIdForLeaf,
  stoppedUnder,
  subscribeAnyPtyId,
} from "@/modules/terminal/lib/useTerminalSession";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";

/**
 * The terminal a tab shows: the desktop's it mirrors, or its active pane's,
 * bound or still waiting to be bound to the shell it was given.
 */
export function sessionOfTab(tab: TerminalTab): number | null {
  return (
    tab.remote?.sessionId ??
    ptyIdForLeaf(tab.activeLeafId) ??
    leafPtys(tab.paneTree).get(tab.activeLeafId) ??
    null
  );
}

/**
 * Each terminal tab's folder, as the terminal service reports its shell, and
 * the folder of the live terminal that printed last, for a phone showing none
 * of them.
 *
 * `tabsHearShells` is false on a phone: its tab never hears its shell move,
 * so the folder it carries is only the desktop's launch folder it was opened
 * with, and is never taken for where the person works.
 */
export function useShellFolders(
  shown: unknown,
  tabsHearShells = true,
): ShellFolders {
  const sessions = useTerminalNames((s) => s.sessions);
  useEffect(() => startTerminalNames(), []);
  // Read again whenever the person moves to another tab: a shell that moved
  // folder says so to no screen mirroring it, so the phone would go on
  // naming the folder the shell was in when the list was last read.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `shown` is the trigger.
  useEffect(() => {
    void refreshTerminalNames();
  }, [shown]);
  return useMemo(() => {
    const live = sessions.filter(
      (s) => s.ended === null && s.folder !== null && s.folder !== "",
    );
    const folders = new Map(live.map((s) => [s.id, s.folder as string]));
    let latest: string | null = null;
    let latestAt = Number.NEGATIVE_INFINITY;
    for (const s of live) {
      const at = s.outputMs ?? s.startedMs ?? Number.NEGATIVE_INFINITY;
      if (latest === null || at > latestAt) {
        latest = s.folder;
        latestAt = at;
      }
    }
    return {
      // The service's report first: it reads the shell itself.
      folderOf: (tab: TerminalTab) => {
        const id = sessionOfTab(tab) ?? desktopPtyForLeaf(tab.activeLeafId);
        const reported = id === null ? undefined : folders.get(id);
        return reported ?? (tabsHearShells ? (tab.cwd ?? null) : null);
      },
      latest,
    };
  }, [sessions, tabsHearShells]);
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
          // The phone's link is away: the tab keeps its name, and hands it
          // over again once the link is back and the list is read anew.
          if (isLinkFailure(e)) {
            handed.current.delete(id);
            console.warn(
              `[hylla] the name of terminal ${id} waits for the link:`,
              String(e),
            );
            return;
          }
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
 * Closes every pane whose terminal the service stops listing: it was closed,
 * from this window, another or a phone, and a closed terminal is closed
 * everywhere, shown or not (DL-660 item 2). Only a terminal once listed and
 * then not is closed: one opened since a read began is not in it yet.
 */
export function useCloseUnlistedTerminals(
  enabled: boolean,
  tabsRef: { current: Tab[] },
  closePaneByLeaf: (leafId: number) => void,
): void {
  const closeRef = useRef(closePaneByLeaf);
  closeRef.current = closePaneByLeaf;
  useEffect(() => {
    if (!enabled) return;
    return useTerminalNames.subscribe((now, before) => {
      if (now.sessions === before.sessions || !before.loaded) return;
      const listed = new Set(now.sessions.map((s) => s.id));
      const closed = new Set(
        before.sessions.map((s) => s.id).filter((id) => !listed.has(id)),
      );
      if (closed.size === 0) return;
      for (const t of tabsRef.current) {
        if (t.kind !== "terminal" || t.remote !== undefined) continue;
        for (const [leafId, saved] of leafShells(t)) {
          // Kept with its shell ended: nobody closed it, so it stays, saying
          // why, whatever a new service lists (DL-661).
          if (endedNotice(leafId) !== null) continue;
          const pty = ptyIdForLeaf(leafId) ?? saved;
          if (pty === undefined || !closed.has(pty)) continue;
          // Its service stopped and a new one lists none of the old: the tab
          // is kept ended, as at a launch, never closed.
          if (stoppedUnder(pty))
            claimEndedShell(leafId, { kind: "ended", why: "stopped" }, pty);
          else closeRef.current(leafId);
        }
      }
    });
  }, [enabled, tabsRef]);
}

/** Each leaf of `tab`, with the shell it was restored with, if any. */
function leafShells(tab: TerminalTab): Map<number, number | undefined> {
  const out = new Map<number, number | undefined>();
  const saved = leafPtys(tab.paneTree);
  for (const id of leafIds(tab.paneTree)) out.set(id, saved.get(id));
  return out;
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
            description: refusal(e),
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
    .catch((e: unknown) => {
      if (isLinkFailure(e)) {
        toast.error("Could not reset the terminal", {
          description: refusal(e),
        });
        return;
      }
      // The service's own words can be a code and an OS error chain: they go
      // to the log, and the person reads plain words.
      console.error("[hylla] resetting a terminal:", String(e));
      toast.error("Could not reset the terminal", {
        description:
          "The terminal service refused it. Its reason is in the log.",
      });
    });
}

/**
 * Why something the person asked of the terminal did not happen. A link that
 * is away is said in plain words; its own error is for the log.
 */
function refusal(e: unknown): string {
  if (!isLinkFailure(e)) return String(e);
  console.warn("[hylla] a terminal action waited on the link:", String(e));
  return "Your computer is not connected. Try again once it is.";
}
