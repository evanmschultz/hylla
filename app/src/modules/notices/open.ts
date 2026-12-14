import { sharedBoardReader } from "@/lib/boardReader";
import type { KanbanBoard } from "@/lib/hylla/types";
import { requestQuestion } from "@/lib/questionLink";
import { type OpenTerminalDeps, openLinkedTerminal } from "@/lib/terminalLink";
import {
  DesktopSessionsMalformed,
  SESSIONS_UNREADABLE,
} from "@/modules/sidebar/lib/desktopSession";
import type { Tab } from "@/modules/tabs";
import { hasLeaf, leafIdForPty, type PaneNode } from "@/modules/terminal";
import { toast } from "sonner";

export const TERMINAL_GONE = "That terminal is closed.";
export const TERMINAL_RESTARTED =
  "That terminal closed when Hylla restarted on your computer.";
export const NOTICE_FROM_EARLIER =
  "That notice is from before Hylla restarted, so it cannot open anything.";
export const NOTICE_TOO_OLD = "That notice is too old to open anything.";
export const STAYED = "You are still where you were.";

/**
 * The board as notices read it: through the app's shared reader, so a board
 * already read for the board page is not read again, and an unchanged board
 * costs only its mark.
 */
export const loadNoticeBoard = (): Promise<KanbanBoard> =>
  sharedBoardReader().read("notice");

/** Whether the terminal a notice names is still open. */
export function terminalOpen(tabs: Tab[], tabId: number, leafId: number) {
  const tab = tabs.find((t) => t.id === tabId);
  return tab?.kind === "terminal" && hasLeaf(tab.paneTree, leafId);
}

/**
 * Goes to the terminal a notice names, or says plainly it is gone and stays
 * put. True when it went.
 */
export function openTerminal(
  tabs: Tab[],
  tabId: number,
  leafId: number,
  activate: (tabId: number, leafId: number) => void,
): boolean {
  if (!terminalOpen(tabs, tabId, leafId)) {
    toast.error(TERMINAL_GONE, { description: STAYED });
    return false;
  }
  activate(tabId, leafId);
  return true;
}

/** How the workbench moves to a terminal. */
export type TerminalNav = {
  activeSpace: () => string | null;
  setSpace: (spaceId: string) => void;
  setActiveId: (tabId: number) => void;
  focusPane: (tabId: number, leafId: number) => void;
};

/**
 * Moves the workbench to a terminal a bell row, toast or shortcut names: its
 * space first, so the header and tab strip show the same space as the focused
 * pane. A terminal closed since says so and the person stays put.
 */
export function activateTerminal(
  tabs: Tab[],
  tabId: number,
  leafId: number,
  nav: TerminalNav,
): boolean {
  return openTerminal(tabs, tabId, leafId, () => {
    const space = tabs.find((t) => t.id === tabId)?.spaceId;
    if (space && space !== nav.activeSpace()) nav.setSpace(space);
    nav.setActiveId(tabId);
    nav.focusPane(tabId, leafId);
  });
}

/**
 * The way back after a notice moved the person. Held until closed: it is the
 * only way back, and a timed one would leave someone who reads slowly with
 * none (WCAG 2.2.1). One at a time.
 */
export function offerWayBack(back: () => void): void {
  toast("Opened from a notice.", {
    id: "notice-back",
    action: { label: "Back", onClick: back },
    duration: Number.POSITIVE_INFINITY,
    closeButton: true,
  });
}

/**
 * Where a clicked notice's terminal is on this page. The session is looked up
 * first: tab and pane ids restart when the page reloads, so after one they can
 * name a different terminal, while the session survives. A notice that names
 * no session falls back to its ids.
 */
export function noticeTerminal(
  tabs: Tab[],
  target: { tabId: number; leafId: number; session: number | null },
): { tabId: number; leafId: number } | null {
  if (target.session === null) {
    return terminalOpen(tabs, target.tabId, target.leafId)
      ? { tabId: target.tabId, leafId: target.leafId }
      : null;
  }
  const leafId = leafIdForPty(target.session);
  if (leafId === null) return null;
  const tab = tabs.find(
    (t) => t.kind === "terminal" && hasLeaf(t.paneTree, leafId),
  );
  return tab ? { tabId: tab.id, leafId } : null;
}

/** The leaf in `tree` still holding restored terminal `pty`, if any. */
function leafHolding(tree: PaneNode, pty: number): number | null {
  if (tree.kind === "leaf") return tree.pty === pty ? tree.id : null;
  for (const child of tree.children) {
    const found = leafHolding(child, pty);
    if (found !== null) return found;
  }
  return null;
}

/**
 * Where desktop terminal `session` is on this page: the pane bound to it, a
 * restored pane not yet drawn that still holds it, or a tab mirroring it.
 */
function terminalBySession(
  tabs: Tab[],
  session: number,
): { tabId: number; leafId: number } | null {
  const bound = noticeTerminal(tabs, { tabId: 0, leafId: 0, session });
  if (bound) return bound;
  for (const t of tabs) {
    if (t.kind !== "terminal") continue;
    const leafId = leafHolding(t.paneTree, session);
    if (leafId !== null) return { tabId: t.id, leafId };
    if (t.remote?.sessionId === session) {
      return { tabId: t.id, leafId: t.activeLeafId };
    }
  }
  return null;
}

/**
 * On the desktop: opens the terminal a bell notice another page kept names,
 * by the desktop's terminal number, which never repeats. One the desktop no
 * longer has, or a notice that names none, says so and the person stays put.
 */
export function openNoticeTerminal(
  tabs: Tab[],
  session: number | null,
  go: (tabId: number, leafId: number) => void,
): void {
  if (session === null) {
    toast.error(NOTICE_FROM_EARLIER, { description: STAYED });
    return;
  }
  const found = terminalBySession(tabs, session);
  if (!found) {
    toast.error(TERMINAL_GONE, { description: STAYED });
    return;
  }
  go(found.tabId, found.leafId);
}

/**
 * On the phone: opens the desktop terminal a bell notice names with `open`,
 * which checks the shell it ran is still the one there. A notice that names
 * no terminal, or no shell, says it cannot and the person stays put.
 */
export function openNoticeOnPhone(
  session: number | null,
  shellPid: number | null,
  open: (session: number, shellPid: number) => Promise<void>,
): void {
  if (session === null) {
    toast.error(NOTICE_FROM_EARLIER, { description: STAYED });
    return;
  }
  if (shellPid === null) {
    toast.error(TERMINAL_GONE, { description: STAYED });
    return;
  }
  void open(session, shellPid);
}

/**
 * On the phone: opens the desktop terminal a tapped push names, and offers
 * the way back to where the person was. One the desktop closed or restarted
 * since says so and the person stays put.
 */
export async function openTappedTerminal(
  id: number,
  pid: number,
  deps: OpenTerminalDeps & { back: () => void },
): Promise<void> {
  try {
    const result = await openLinkedTerminal(id, pid, deps);
    if (result === "gone" || result === "stale") {
      toast.error(result === "gone" ? TERMINAL_GONE : TERMINAL_RESTARTED, {
        description: STAYED,
      });
      return;
    }
    offerWayBack(deps.back);
  } catch (e) {
    if (e instanceof DesktopSessionsMalformed) {
      console.error(e);
      toast.error(SESSIONS_UNREADABLE, { description: STAYED });
      return;
    }
    const why = e instanceof Error ? e.message : String(e);
    toast.error("Could not reach your computer.", {
      description: `${why} ${STAYED}`,
    });
  }
}

/**
 * Opens the board on the question a notice names. The board reads itself
 * fresh for it, and says so there when the question is gone.
 */
export function openQuestion(questionId: string): void {
  requestQuestion(questionId);
}
