import type { Tab, TerminalTab } from "./useTabs";

/** A desktop shell as the desktop lists it: its session number and process. */
export type DesktopShell = { sessionId: number; shellPid?: number };

/**
 * Whether `tab` mirrors `shell`. The number alone is not the shell: the
 * desktop numbers its terminals afresh each launch, so two known processes
 * that differ are two shells. A side that never learned the process is taken
 * on its number, since refusing it would open the same shell twice.
 */
export function mirrorsShell(
  tab: Tab,
  shell: DesktopShell,
): tab is TerminalTab {
  if (tab.kind !== "terminal" || tab.remote === undefined) return false;
  if (tab.remote.sessionId !== shell.sessionId) return false;
  const pid = tab.remote.shellPid;
  return (
    pid === undefined || shell.shellPid === undefined || pid === shell.shellPid
  );
}

/** The tab already mirroring `shell`, so one shell is opened once. */
export function tabMirroring(
  tabs: readonly Tab[],
  shell: DesktopShell,
): TerminalTab | null {
  for (const t of tabs) if (mirrorsShell(t, shell)) return t;
  return null;
}
