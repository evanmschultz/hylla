import { mirrorTabs, skipLaunchMirror } from "@/lib/terminalLink";
import { activateTerminal } from "@/modules/notices/open";
import {
  desktopSession,
  listDesktopSessions,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import { mirrorDesktopSession } from "@/modules/spaces/lib/mirrorDesktop";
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
 * The phone opens on the desktop's newest terminal, once, when `enabled`
 * first holds. Its own shell is a navigation away, never what launch hands
 * it. A tab already mirroring a desktop terminal, or a tapped push waiting to
 * open its own, leaves launch alone.
 */
export function usePhoneLaunchMirror(
  enabled: boolean,
  tabsRef: RefObject<Tab[]>,
  attach: (remote: RemoteTarget) => void,
): void {
  const mirrored = useRef(false);
  useEffect(() => {
    if (!enabled || mirrored.current) return;
    mirrored.current = true;
    void mirrorDesktopSession({
      list: listDesktopSessions,
      mirrors: () => skipLaunchMirror(mirrorTabs(tabsRef.current)),
      attach: (sessionId) =>
        attach({ ...desktopSession(thisDevice()), sessionId }),
    }).catch((e: unknown) => {
      console.error("[hylla] could not mirror a desktop session:", e);
    });
  }, [enabled, tabsRef, attach]);
}
