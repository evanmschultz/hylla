import { personMoved, setTerminalOnScreen } from "@/lib/remote/linkStatus";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { knownShownName } from "@/modules/tabs/lib/sessionName";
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
  // each is read again when it does. A phone's tab knows the computer's
  // terminal it mirrors before its pane is bound to it.
  const pty = React.useSyncExternalStore(subscribeAnyPtyId, () =>
    activeTab?.kind === "terminal"
      ? (activeTab.remote?.sessionId ?? firstPty(leafIds(activeTab.paneTree)))
      : null,
  );
  const names = useTerminalNames((s) => s.names);
  // Null until the computer has named the terminal: a number first would be
  // a second name for it (DL-685 item 4). A tab New just made has no shell
  // yet, and its stand-in title is no name the computer gives either; only
  // the reader's own name, or one the computer gave the tab, stands.
  const name =
    activeTab === undefined
      ? null
      : activeTab.kind === "terminal" && pty === null
        ? activeTab.customTitle || activeTab.sessionTitle || null
        : knownShownName(
            activeTab,
            activeTab.kind === "terminal" ? pty : null,
            names,
          );
  React.useEffect(() => {
    if (isPhoneBuild()) setTerminalOnScreen(activeId, name);
  }, [activeId, name]);
  usePersonMoves();
  return name;
}

/**
 * On the phone, a tap or a keystroke anywhere is the person moving on, which
 * takes a close line down (DL-686 item 2). Heard first, in the capture phase:
 * whatever the same tap or key goes on to do, a line it causes is said after.
 */
function usePersonMoves(): void {
  React.useEffect(() => {
    if (!isPhoneBuild()) return;
    const moved = () => personMoved();
    document.addEventListener("pointerdown", moved, true);
    document.addEventListener("keydown", moved, true);
    return () => {
      document.removeEventListener("pointerdown", moved, true);
      document.removeEventListener("keydown", moved, true);
    };
  }, []);
}

/**
 * The phone's terminal screen names its terminal at the top, so the reader
 * knows which one they are typing into: the phone has no tab strip, and the
 * list that picked it is closed. Until the computer has said the name, the
 * place is kept, so nothing moves when it comes, and a screen reader hears
 * why it is empty.
 */
export function PhoneTerminalName({
  name,
}: {
  name: string | null;
}): React.ReactElement {
  const known = name !== null && name !== "";
  return (
    <h1
      data-testid="phone-terminal-name"
      aria-busy={known ? undefined : "true"}
      className="min-h-[2.25rem] shrink-0 truncate border-b border-border/60 bg-card/60 px-3 py-1.5 text-label text-foreground"
    >
      {known ? (
        name
      ) : (
        <span className="sr-only">Reading the terminal's name</span>
      )}
    </h1>
  );
}
