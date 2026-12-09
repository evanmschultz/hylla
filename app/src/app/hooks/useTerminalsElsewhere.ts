import {
  desktopSession,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import { useSpaces } from "@/modules/spaces/lib/useSpaces";
import type { Tab } from "@/modules/tabs";
import {
  keptLeafFor,
  keptTabsOf,
  savedPtys,
} from "@/modules/terminal/lib/keptTabs";
import {
  type OpenedElsewhere,
  takeOpenedElsewhere,
} from "@/modules/terminal/lib/openedElsewhere";
import { leafIds } from "@/modules/terminal/lib/panes";
import {
  askShellsAgain,
  onShellsAgain,
  READ_AGAIN_EVENT,
  READ_AGAIN_FAILED_EVENT,
  readShellsAgain,
  settleUnreadShells,
  terminalsReadAgain,
  UNREAD_BANNER,
} from "@/modules/terminal/lib/reattach";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import {
  refreshTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import {
  claimEndedShell,
  endedNotice,
  fillKeptLeaf,
  ptyIdForLeaf,
  subscribeEndedNotices,
  subscribeStartedOnDesktop,
} from "@/modules/terminal/lib/useTerminalSession";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { type RefObject, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/**
 * On the desktop, once its tabs are restored: a tab for every terminal that
 * opens with no window asking. `adopt` adds it without taking the screen.
 * A replacement fills the kept tab, so both devices show one tab.
 */
export function useTerminalsOpenedElsewhere(
  enabled: boolean,
  adopt: (pty: number, space?: string) => void,
  tabsRef: RefObject<Tab[]>,
): void {
  const adoptRef = useRef(adopt);
  adoptRef.current = adopt;
  useEffect(() => {
    if (!enabled) return;
    return takeOpenedElsewhere((opened: OpenedElsewhere) => {
      // Its name is the service's, the same the phone shows, read before the
      // tab is made: a tab drawn first by its number and a frame later by its
      // folder and program would be a name that changed. A
      // read that fails, or passes its bound, leaves the number, which the
      // next read replaces, and says so: the tab still comes.
      void refreshTerminalNames().then(() => {
        const failed = useTerminalNames.getState().error;
        if (failed !== null) {
          toast.error("Could not read the terminals' names", {
            id: "terminal-names",
            description: failed,
          });
        }
        const kept =
          opened.replaces === undefined
            ? null
            : keptLeafFor(tabsRef.current, opened.replaces, endedNotice);
        if (kept !== null) {
          fillKeptLeaf(kept, opened.id);
        } else {
          const destination = useSpaces
            .getState()
            .spaces.find((s) => s.id === opened.space);
          adoptRef.current(opened.id, destination?.id);
        }
      });
    });
  }, [enabled, tabsRef]);
}

/**
 * On the desktop: hands the computer every tab whose shell ended with nobody
 * closing it, whenever that changes, so every paired device lists
 * the same tabs, named and marked as they are here.
 */
export function usePublishKeptTabs(enabled: boolean, tabs: Tab[]): void {
  const [changes, setChanges] = useState(0);
  useEffect(() => subscribeEndedNotices(() => setChanges((n) => n + 1)), []);
  const handed = useRef<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `changes` re-reads every pane's notice
  useEffect(() => {
    if (!enabled) return;
    const kept = keptTabsOf(tabs, endedNotice);
    const key = JSON.stringify(kept);
    if (key === handed.current) return;
    handed.current = key;
    invoke("pty_kept_set", { tabs: kept }).catch((e: unknown) => {
      // Handed again at the next change: nothing here may retry on a timer.
      handed.current = null;
      console.error("[hylla] handing the kept tabs to paired devices:", e);
      toast.error(
        "Your paired devices may not list this computer's ended tabs",
        {
          id: "kept-tabs",
          description: String(e),
        },
      );
    });
  }, [enabled, tabs, changes]);
}

/**
 * On the desktop: a pane's "Try again" where the shells could not be read
 * reads them again for every such pane. A live shell is taken
 * back, a closed one's pane goes, another says why it ended, and a live shell
 * no pane names gets a tab, as at a launch. A read that fails again keeps
 * every pane as it is, with the new detail, and says so.
 */
export function useShellsReadAgain(
  enabled: boolean,
  tabsRef: RefObject<Tab[]>,
  closePaneByLeaf: (leafId: number) => void,
  adopt: (pty: number) => void,
): void {
  const closeRef = useRef(closePaneByLeaf);
  closeRef.current = closePaneByLeaf;
  const adoptRef = useRef(adopt);
  adoptRef.current = adopt;
  // A phone's Try again, passed on by the computer, reads as this window's
  // own does; with no pane left unread there is nothing to read.
  useEffect(() => {
    if (!enabled) return;
    const unlisten = listen(READ_AGAIN_EVENT, () => {
      const unread = tabsRef.current.some(
        (t) =>
          t.kind === "terminal" &&
          t.remote === undefined &&
          leafIds(t.paneTree).some(
            (leafId) => endedNotice(leafId)?.kind === "unread",
          ),
      );
      if (unread) void askShellsAgain();
    });
    return () => {
      void unlisten.then((off) => off());
    };
  }, [enabled, tabsRef]);
  useEffect(() => {
    if (!enabled) return;
    return onShellsAgain(async () => {
      const shells = await readShellsAgain();
      const plan = settleUnreadShells(
        tabsRef.current,
        shells,
        (leafId) => endedNotice(leafId)?.kind === "unread",
        ptyIdForLeaf,
      );
      const named = savedPtys(tabsRef.current);
      for (const [leafId, notice] of plan.ended)
        claimEndedShell(leafId, notice, named.get(leafId));
      for (const [leafId, pty] of plan.claims) fillKeptLeaf(leafId, pty);
      for (const leafId of plan.closed) closeRef.current(leafId);
      for (const pty of plan.untabbed) adoptRef.current(pty);
      if (plan.untabbed.length > 0 || plan.claims.size > 0)
        void refreshTerminalNames();
      // Read at last: the standing "could not read" banner is no longer true.
      if (shells.kind === "read") terminalsReadAgain();
      if (shells.kind === "failed") {
        toast.error("Still could not read which terminals are running", {
          id: UNREAD_BANNER,
          description:
            "Every saved tab is kept as it was. Each one shows the detail.",
        });
        // A phone's Try again ends here too: it says so as this window does.
        emit(READ_AGAIN_FAILED_EVENT, { error: shells.error }).catch(
          (e: unknown) =>
            console.error("[hylla] telling paired devices the read failed:", e),
        );
      }
    });
  }, [enabled, tabsRef]);
}

/**
 * On the phone: a leaf whose new shell started on the computer becomes the
 * mirror of that terminal, in its tab's place.
 */
export function usePhoneStartsOnDesktop(
  enabled: boolean,
  mirror: (leafId: number, remote: RemoteTarget) => void,
): void {
  const mirrorRef = useRef(mirror);
  mirrorRef.current = mirror;
  useEffect(() => {
    if (!enabled) return;
    return subscribeStartedOnDesktop((leafId, opened) => {
      mirrorRef.current(leafId, {
        ...desktopSession(thisDevice()),
        sessionId: opened.id,
        shellPid: opened.shellPid,
      });
      void refreshTerminalNames();
    });
  }, [enabled]);
}
