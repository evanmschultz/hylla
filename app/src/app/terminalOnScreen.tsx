import { setTerminalOnScreen } from "@/lib/remote/linkStatus";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { shownName } from "@/modules/tabs/lib/sessionName";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { leafIds } from "@/modules/terminal/lib/panes";
import { useTerminalNames } from "@/modules/terminal/lib/terminalNames";
import {
  desktopPtyForLeaf,
  subscribeAnyPtyId,
} from "@/modules/terminal/lib/useTerminalSession";
import * as React from "react";

/** The desktop terminal a tab's first pane shows, or null. */
export function firstPty(leaves: readonly number[]): number | null {
  const first = leaves[0];
  return first === undefined ? null : desktopPtyForLeaf(first);
}

/**
 * The tab on screen and the name it is shown by, which every line about a
 * terminal goes by: a line about one terminal goes when the person moves to
 * another (DL-685 item 5), and a close line names the tab it lands on. The
 * phone says both to its notices; the name is returned for the screen's own
 * title, so the title and the notices can never name the tab two ways.
 */
export function useTerminalOnScreen(
  activeId: number,
  activeTab: Tab | undefined,
): string | null {
  // The pane's terminal and the service's names both arrive after the tab:
  // each is read again when it does.
  const pty = React.useSyncExternalStore(subscribeAnyPtyId, () =>
    activeTab?.kind === "terminal"
      ? firstPty(leafIds(activeTab.paneTree))
      : null,
  );
  useTerminalNames((s) => s.names);
  const name =
    activeTab === undefined
      ? null
      : shownName(activeTab, activeTab.kind === "terminal" ? pty : null);
  React.useEffect(() => {
    if (isPhoneBuild()) setTerminalOnScreen(activeId, name);
  }, [activeId, name]);
  return name;
}

/**
 * The phone's terminal screen names its terminal at the top, so the reader
 * knows which one they are typing into: the phone has no tab strip, and the
 * list that picked it is closed.
 */
export function PhoneTerminalName({
  name,
}: {
  name: string | null;
}): React.ReactElement | null {
  if (name === null || name === "") return null;
  return (
    <h1
      data-testid="phone-terminal-name"
      className="shrink-0 truncate border-b border-border/60 bg-card/60 px-3 py-1.5 text-label font-medium text-foreground"
    >
      {name}
    </h1>
  );
}
