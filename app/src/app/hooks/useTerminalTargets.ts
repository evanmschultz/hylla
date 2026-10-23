import { questionRequestedThisLaunch } from "@/lib/questionLink";
import {
  clearLinkNotice,
  onLinkStatus,
  sayLinkNotice,
} from "@/lib/remote/linkStatus";
import { pendingTerminal } from "@/lib/terminalLink";
import { activateTerminal } from "@/modules/notices/open";
import {
  DesktopSessionsMalformed,
  desktopSession,
  SESSIONS_UNREADABLE,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import {
  type DesktopTab,
  desktopTabsOf,
  syncDesktopTabs,
} from "@/modules/spaces/lib/mirrorDesktop";
import { useSpaces } from "@/modules/spaces/lib/useSpaces";
import type { Tab } from "@/modules/tabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import {
  refreshTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import { readDesktopListing } from "@/modules/terminal/lib/useTerminalSession";
import { type RefObject, useCallback, useEffect, useRef } from "react";

/**
 * The one way a bell row, a toast, a notice click or the attention shortcut
 * moves the workbench to a terminal. It reads the live tabs, so a terminal
 * closed since the notice was raised says so and the person stays put.
 */
export function useActivateTerminalTarget(
  tabsRef: RefObject<Tab[]>,
  setActiveId: (tabId: number) => void,
  focusPane: (tabId: number, leafId: number) => void,
): (tabId: number, leafId: number) => boolean {
  return useCallback(
    (tabId: number, leafId: number) =>
      activateTerminal(tabsRef.current, tabId, leafId, {
        activeSpace: () => useSpaces.getState().activeId,
        setSpace: (space) => useSpaces.getState().setActive(space),
        setActiveId,
        focusPane,
      }),
    [tabsRef, setActiveId, focusPane],
  );
}

/** One line in the link's notice band, however many listings fail to read. */
const UNREADABLE_LIST = "terminal-list-unreadable";

/**
 * The phone opens on the desktop's newest terminal once `enabled` first
 * holds; starting another is the person's choice, never what launch does. A
 * tab already mirroring a live desktop terminal, or a tapped push waiting to
 * open its own, leaves launch alone. So does a question tapped this launch,
 * even one the board already opened: the person came to read that card.
 *
 * Each time the link comes back the desktop may have restarted, so tabs for
 * terminals it no longer has go to `drop` rather than being reattached to
 * whatever shell now carries their number. A phone showing no desktop
 * terminal then stays where the person left it. A new `attach` or `drop` is a
 * new render, not a new launch.
 *
 * A tab on a kept terminal whose place a new shell took, from either device,
 * goes to `mirror` with its pane and that shell, so the same tab shows it.
 */
export function usePhoneLaunchMirror(
  enabled: boolean,
  tabsRef: RefObject<Tab[]>,
  attach: (remote: RemoteTarget) => void,
  drop: (gone: DesktopTab) => void,
  mirror: (leafId: number, to: RemoteTarget) => void,
): void {
  const attachRef = useRef(attach);
  attachRef.current = attach;
  const dropRef = useRef(drop);
  dropRef.current = drop;
  const mirrorRef = useRef(mirror);
  mirrorRef.current = mirror;
  const followedRef = useRef(new Set<string>());
  const syncing = useRef(false);
  useEffect(() => {
    if (!enabled) return;
    let launch = true;
    let again = false;
    let stopped = false;
    const sync = () => {
      // One at a time: two listings racing would each mirror the newest. A
      // change heard meanwhile is read once more after, so none is missed.
      if (syncing.current) {
        again = true;
        return;
      }
      syncing.current = true;
      again = false;
      syncDesktopTabs({
        // Each listing also tells the open tabs which terminals the desktop
        // keeps with their shell ended, so they say so as its tabs do.
        list: readDesktopListing,
        tabs: () => desktopTabsOf(tabsRef.current),
        launch,
        mayMirrorNewest: () =>
          pendingTerminal() === null && !questionRequestedThisLaunch(),
        attach: (s) =>
          attachRef.current({
            ...desktopSession(thisDevice()),
            sessionId: s.id,
            shellPid: s.shell_pid,
          }),
        drop: (gone) => dropRef.current(gone),
        // A new shell in a kept tab's place, from either device: the tab
        // shows it, as when this phone starts it.
        follow: (followed, to) => {
          const tab = tabsRef.current.find((t) => t.id === followed.tabId);
          if (tab?.kind !== "terminal") return;
          // Once per tab and shell: the names read below change the list,
          // which lists again, and a tab still on the old terminal (one of
          // several panes gets a tab of its own) would follow it forever.
          const key = `${followed.tabId}:${to.id}`;
          if (followedRef.current.has(key)) return;
          followedRef.current.add(key);
          mirrorRef.current(tab.activeLeafId, {
            ...desktopSession(thisDevice()),
            sessionId: to.id,
            shellPid: to.shell_pid,
          });
          void refreshTerminalNames();
        },
      })
        .then(() => {
          // Launch is the first listing read, not the first one tried: a
          // link not up yet at launch still gets the launch's mirror.
          launch = false;
          clearLinkNotice(UNREADABLE_LIST);
        })
        .catch((e: unknown) => {
          console.error("[hylla] could not read the desktop's terminals:", e);
          // The computer answered, so the link band says nothing of it; left
          // to the console, the phone would just sit on no terminal.
          if (e instanceof DesktopSessionsMalformed) {
            sayLinkNotice(UNREADABLE_LIST, SESSIONS_UNREADABLE);
          }
        })
        .finally(() => {
          syncing.current = false;
          if (again && !stopped) sync();
        });
    };
    sync();
    const offLink = onLinkStatus((status) => {
      if (status === "live") sync();
    });
    // The desktop says a terminal opened, ended or closed: one closed from
    // any device goes from here at once (DL-660 item 2).
    const offList = useTerminalNames.subscribe((now, before) => {
      if (now.sessions !== before.sessions) sync();
    });
    return () => {
      stopped = true;
      offLink();
      offList();
    };
  }, [enabled, tabsRef]);
}
