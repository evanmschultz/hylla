import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import type { Tab } from "@/modules/tabs/lib/useTabs";

/*
 * The phone opens on what the desktop is already doing. Its own shell stays
 * one navigation away rather than being what launch hands it, because a phone
 * that opens a second shell on the same Mac mirrors nothing.
 */

/** Ids are handed out in order, so the highest is the session opened last. */
export function newestDesktopSession(
  sessions: DesktopSessionInfo[],
): DesktopSessionInfo | null {
  let newest: DesktopSessionInfo | null = null;
  for (const s of sessions) if (newest === null || s.id > newest.id) newest = s;
  return newest;
}

/** A phone tab showing a desktop terminal, as the desktop would know it. */
export type DesktopTab = {
  tabId: number;
  sessionId: number;
  /** The shell the tab was opened on; absent for a tab saved before it was kept. */
  shellPid?: number;
  name: string;
};

/** The phone's tabs that show a desktop terminal. */
export function desktopTabsOf(tabs: Tab[]): DesktopTab[] {
  return tabs.flatMap((t) =>
    t.kind === "terminal" && t.remote !== undefined
      ? [
          {
            tabId: t.id,
            sessionId: t.remote.sessionId,
            shellPid: t.remote.shellPid,
            name: t.customTitle ?? t.title,
          },
        ]
      : [],
  );
}

/**
 * Tabs the desktop no longer has: their number is not listed, or is listed
 * for another shell. The desktop numbers its terminals afresh each launch, so
 * a number alone would reattach a saved tab to a stranger's shell.
 */
export function goneDesktopTabs(
  tabs: DesktopTab[],
  sessions: DesktopSessionInfo[],
): DesktopTab[] {
  return tabs.filter((t) => {
    const live = sessions.find((s) => s.id === t.sessionId);
    return (
      live === undefined ||
      (t.shellPid !== undefined && live.shell_pid !== t.shellPid)
    );
  });
}

export type DesktopSync = {
  list: () => Promise<DesktopSessionInfo[]>;
  tabs: () => DesktopTab[];
  attach: (session: DesktopSessionInfo) => void;
  /** Closes a tab the desktop no longer has, and says so. */
  drop: (tab: DesktopTab) => void;
  /**
   * False while something else is about to open a desktop terminal, such as
   * a tapped push, which mirroring the newest too would bury. Absent = true.
   */
  mayMirrorNewest?: () => boolean;
};

/**
 * Brings the phone's desktop tabs in line with what the desktop lists now:
 * dead tabs go, and a phone left with none mirrors the newest session, as it
 * does on launch. The newest is attached first, so closing the last dead tab
 * always has somewhere to land. Returns the session attached, if any.
 */
export async function syncDesktopTabs(
  sync: DesktopSync,
): Promise<number | null> {
  const sessions = await sync.list();
  // Read after the listing: a tab may have come or gone while it was in flight.
  const tabs = sync.tabs();
  const gone = goneDesktopTabs(tabs, sessions);
  let attached: number | null = null;
  if (gone.length === tabs.length && (sync.mayMirrorNewest?.() ?? true)) {
    const newest = newestDesktopSession(sessions);
    if (newest !== null) {
      sync.attach(newest);
      attached = newest.id;
    }
  }
  for (const t of gone) sync.drop(t);
  return attached;
}
