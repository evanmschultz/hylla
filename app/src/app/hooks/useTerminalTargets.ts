import { questionRequestedThisLaunch } from "@/lib/questionLink";
import { onLinkStatus } from "@/lib/remote/linkStatus";
import { pendingTerminal } from "@/lib/terminalLink";
import { activateTerminal } from "@/modules/notices/open";
import {
  desktopSession,
  listDesktopSessions,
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

/**
 * The phone opens on the desktop's newest terminal once `enabled` first
 * holds; its own shell is a navigation away, never what launch hands it. A
 * tab already mirroring a live desktop terminal, or a tapped push waiting to
 * open its own, leaves launch alone. So does a question tapped this launch,
 * even one the board already opened: the person came to read that card.
 *
 * Each time the link comes back the desktop may have restarted, so tabs for
 * terminals it no longer has go to `drop` rather than being reattached to
 * whatever shell now carries their number. The phone's own shells take their
 * output back by themselves (`useTerminalSession`), which also finds the ones
 * the desktop no longer has. A new `attach` or `drop` is a new render, not a
 * new launch.
 */
export function usePhoneLaunchMirror(
  enabled: boolean,
  tabsRef: RefObject<Tab[]>,
  attach: (remote: RemoteTarget) => void,
  drop: (gone: DesktopTab) => void,
): void {
  const attachRef = useRef(attach);
  attachRef.current = attach;
  const dropRef = useRef(drop);
  dropRef.current = drop;
  const syncing = useRef(false);
  useEffect(() => {
    if (!enabled) return;
    const sync = () => {
      // One at a time: two listings racing would each mirror the newest.
      if (syncing.current) return;
      syncing.current = true;
      syncDesktopTabs({
        list: listDesktopSessions,
        tabs: () => desktopTabsOf(tabsRef.current),
        mayMirrorNewest: () =>
          pendingTerminal() === null && !questionRequestedThisLaunch(),
        attach: (s) =>
          attachRef.current({
            ...desktopSession(thisDevice()),
            sessionId: s.id,
            shellPid: s.shell_pid,
          }),
        drop: (gone) => dropRef.current(gone),
      })
        .catch((e: unknown) => {
          console.error("[hylla] could not read the desktop's terminals:", e);
        })
        .finally(() => {
          syncing.current = false;
        });
    };
    sync();
    return onLinkStatus((status) => {
      if (status === "live") sync();
    });
  }, [enabled, tabsRef]);
}
