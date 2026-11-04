import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";

/**
 * Terminal tabs that TerminalStack mounts. A tab not yet shown still starts
 * its shell, so every paired phone lists it and the tab carries its full name
 * from the start (DL-656). A tab mirroring a desktop terminal is the
 * exception: that terminal already runs and is listed, so a cold one waits to
 * attach until it is shown.
 */
export function selectLiveTerminals(tabs: Tab[]): TerminalTab[] {
  return tabs.filter(
    (t): t is TerminalTab =>
      t.kind === "terminal" && (!t.cold || t.remote === undefined),
  );
}
