import { sharedBoardReader } from "@/lib/boardReader";
import type { KanbanBoard } from "@/lib/hylla/types";
import { requestQuestion } from "@/lib/questionLink";
import { type OpenTerminalDeps, openLinkedTerminal } from "@/lib/terminalLink";
import type { Tab } from "@/modules/tabs";
import { hasLeaf, leafIdForPty } from "@/modules/terminal";
import { toast } from "sonner";

export const TERMINAL_GONE = "That terminal is closed.";
export const TERMINAL_RESTARTED =
  "That terminal closed when Hylla restarted on your computer.";
export const QUESTION_GONE = "That question is no longer on the board.";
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
  sharedBoardReader().read();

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
    const why = e instanceof Error ? e.message : String(e);
    toast.error("Could not reach your computer.", {
      description: `${why} ${STAYED}`,
    });
  }
}

/**
 * Opens the board on the question a notice names, after a fresh read shows it
 * is still there; otherwise says so and stays put. True when it opened.
 */
export async function openQuestion(
  questionId: string,
  loadBoard: () => Promise<KanbanBoard>,
): Promise<boolean> {
  let board: KanbanBoard;
  try {
    board = await loadBoard();
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    toast.error("Could not read the board.", {
      description: `${why} ${STAYED}`,
    });
    return false;
  }
  const there = [...board.cards, ...board.free_cards].some((card) =>
    card.questions.some((q) => q.id === questionId),
  );
  if (!there) {
    toast.error(QUESTION_GONE, { description: STAYED });
    return false;
  }
  requestQuestion(questionId);
  return true;
}
