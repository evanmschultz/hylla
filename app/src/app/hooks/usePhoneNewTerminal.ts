import { linkStatus } from "@/lib/remote/linkStatus";
import { sayNothingStarted } from "@/modules/terminal/lib/startOnDesktop";
import { subscribeNothingStarted } from "@/modules/terminal/lib/useTerminalSession";
import { useCallback, useEffect, useRef } from "react";

/**
 * New on the phone. A terminal only ever starts on the computer (DL-645 item
 * 1), so while the link is away New makes no tab: a tab there would be a row
 * for a terminal that does not exist, its words blurred under the not-live
 * cover. It says why where the link is said instead. A leaf whose start the
 * computer refused or never answered after its tab was made is dropped by
 * `drop`, its reason said in the same place.
 */
export function usePhoneNewTerminal(
  enabled: boolean,
  open: () => void,
  drop: (leafId: number) => void,
): () => void {
  const dropRef = useRef(drop);
  dropRef.current = drop;
  useEffect(() => {
    if (!enabled) return;
    return subscribeNothingStarted((leafId) => dropRef.current(leafId));
  }, [enabled]);
  return useCallback(() => {
    if (enabled && linkStatus() !== "live") {
      sayNothingStarted();
      return;
    }
    open();
  }, [enabled, open]);
}
