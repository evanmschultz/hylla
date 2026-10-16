import {
  desktopSession,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import {
  type OpenedElsewhere,
  takeOpenedElsewhere,
} from "@/modules/terminal/lib/openedElsewhere";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { refreshTerminalNames } from "@/modules/terminal/lib/terminalNames";
import { subscribeStartedOnDesktop } from "@/modules/terminal/lib/useTerminalSession";
import { useEffect, useRef } from "react";

/**
 * On the desktop, once its tabs are restored: a tab for every terminal that
 * opens with no window asking, as one a phone starts, at once (DL-653 item
 * 1). `adopt` adds it without taking the screen.
 */
export function useTerminalsOpenedElsewhere(
  enabled: boolean,
  adopt: (pty: number) => void,
): void {
  const adoptRef = useRef(adopt);
  adoptRef.current = adopt;
  useEffect(() => {
    if (!enabled) return;
    return takeOpenedElsewhere((opened: OpenedElsewhere) => {
      adoptRef.current(opened.id);
      // Its name is the service's, the same the phone shows.
      void refreshTerminalNames();
    });
  }, [enabled]);
}

/**
 * On the phone: a leaf whose new shell started on the computer becomes the
 * mirror of that terminal, in its tab's place (DL-645 item 1).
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
