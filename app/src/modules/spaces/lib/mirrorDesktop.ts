import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import { shownName } from "@/modules/tabs/lib/sessionName";
import type { Tab } from "@/modules/tabs/lib/useTabs";

/*
 * The phone opens on what the desktop is already doing. Starting another
 * terminal is the person's choice, never what launch does, because a phone
 * that opens a second shell on the same Mac mirrors nothing.
 */

/**
 * Ids are handed out in order, so the highest is the session opened last. A
 * kept tab has no shell to mirror, so it is never the one launch opens.
 */
export function newestDesktopSession(
  sessions: DesktopSessionInfo[],
): DesktopSessionInfo | null {
  let newest: DesktopSessionInfo | null = null;
  for (const s of sessions) {
    if (s.kept !== undefined) continue;
    if (newest === null || s.id > newest.id) newest = s;
  }
  return newest;
}

/** A phone tab showing a desktop terminal, as the desktop would know it. */
export type DesktopTab = {
  tabId: number;
  sessionId: number;
  /**
   * The shell the tab was opened on; absent for a tab saved before it was
   * kept, 0 for one opened on a kept tab, which has no shell.
   */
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
            name: shownName(t, t.remote.sessionId),
          },
        ]
      : [],
  );
}

/**
 * Tabs the desktop no longer has: their number is not listed, or is listed
 * for another shell. The desktop numbers its terminals afresh each launch, so
 * a number alone would reattach a saved tab to a stranger's shell. A number
 * the desktop keeps as an ended tab is that tab: its shell is gone, but the
 * tab is not (DL-661), and a number is never handed out again.
 */
export function goneDesktopTabs(
  tabs: DesktopTab[],
  sessions: DesktopSessionInfo[],
): DesktopTab[] {
  return tabs.filter((t) => {
    const listed = sessions.find((s) => s.id === t.sessionId);
    if (listed?.kept !== undefined) return false;
    return (
      listed === undefined ||
      (t.shellPid !== undefined &&
        t.shellPid !== 0 &&
        listed.shell_pid !== t.shellPid)
    );
  });
}

/** The running terminal started in the place of the kept tab `tab` shows. */
function startedInPlaceOf(
  tab: DesktopTab,
  sessions: DesktopSessionInfo[],
): DesktopSessionInfo | null {
  return (
    sessions.find(
      (s) => s.kept === undefined && s.replaces === tab.sessionId,
    ) ?? null
  );
}

export type DesktopSync = {
  list: () => Promise<DesktopSessionInfo[]>;
  tabs: () => DesktopTab[];
  attach: (session: DesktopSessionInfo) => void;
  /** Closes a tab the desktop no longer has, and says so. */
  drop: (tab: DesktopTab) => void;
  /**
   * Turns a tab whose kept terminal a new shell took the place of into that
   * shell's mirror. Absent, such a tab is dropped.
   */
  follow?: (tab: DesktopTab, to: DesktopSessionInfo) => void;
  /**
   * False while something else is about to open a desktop terminal, such as
   * a tapped push, which mirroring the newest too would bury. Absent = true.
   */
  mayMirrorNewest?: () => boolean;
  /**
   * True at launch, false when a link comes back. Only launch opens the
   * newest terminal on a phone showing none: afterwards the phone stays where
   * the person left it. Absent = true.
   */
  launch?: boolean;
};

/**
 * Brings the phone's desktop tabs in line with what the desktop lists now:
 * dead tabs go. At launch a phone with none mirrors the newest session, and a
 * phone whose every tab died mirrors it too, attached first so closing the
 * last dead tab always has somewhere to land. Returns the session attached,
 * if any.
 */
export async function syncDesktopTabs(
  sync: DesktopSync,
): Promise<number | null> {
  const sessions = await sync.list();
  // Read after the listing: a tab may have come or gone while it was in flight.
  const tabs = sync.tabs();
  const gone: DesktopTab[] = [];
  const follow = sync.follow;
  for (const t of goneDesktopTabs(tabs, sessions)) {
    const to = follow === undefined ? null : startedInPlaceOf(t, sessions);
    if (to !== null && follow !== undefined) follow(t, to);
    else gone.push(t);
  }
  let attached: number | null = null;
  const landing =
    tabs.length === 0 ? (sync.launch ?? true) : gone.length === tabs.length;
  if (landing && (sync.mayMirrorNewest?.() ?? true)) {
    const newest = newestDesktopSession(sessions);
    if (newest !== null) {
      sync.attach(newest);
      attached = newest.id;
    }
  }
  for (const t of gone) sync.drop(t);
  return attached;
}
