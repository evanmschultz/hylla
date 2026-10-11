import type { NotificationKind } from "@/modules/agents/lib/types";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { toast } from "sonner";
import { type NoticeOutcome, type NoticeRequest, noticePost } from "./api";

/** How the notice shows inside the app. */
export type InApp = {
  /** The agent it is about, or the kind of thing for a non-agent notice. */
  agent: string;
  /** What the bell row says, for a notice that is not about one agent. */
  label?: string;
  /**
   * What the in-app toast says when it differs from what leaves the app: a
   * private tab's notice carries fixed words, but this screen is the person's
   * own, so it still names the command and the tab.
   */
  text?: { title: string; body: string };
  /** The command ended with a failing status: the bell says failed. */
  failed?: boolean;
  /**
   * What the bell lists it as, when that differs from the kind the desktop
   * routes it by: a comment travels as a question but is listed as itself.
   */
  bellKind?: NotificationKind;
  onOpen: () => void;
  /** Shows its own toast instead of the plain one. */
  showToast?: () => void;
};

/** What the person reads when a wait was pushed without checking the board. */
export const BOARD_UNCHECKED =
  "Couldn't check the board, so your device was told anyway.";

const BELL_KIND: Record<NoticeRequest["kind"], NotificationKind> = {
  attention: "attention",
  long_command: "command",
  question: "question",
};

/**
 * Hands one event to the desktop, which decides where it goes, then shows the
 * in-app half: every notice that is a notice at all lands in the bell, so one
 * the desktop kept quiet is still there to find.
 */
export async function sendNotice(
  request: NoticeRequest,
  inApp: InApp,
  post: (r: NoticeRequest) => Promise<NoticeOutcome> = noticePost,
): Promise<NoticeOutcome | null> {
  let outcome: NoticeOutcome;
  try {
    outcome = await post(request);
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    console.error("[hylla] notice failed:", why);
    toast.error("A notice could not be sent.", { description: why });
    return null;
  }
  if (outcome.desktop === "short" && outcome.phone === "short") return outcome;

  const target = request.target;
  useAgentStore.getState().pushNotification({
    source: "terminal",
    agent: inApp.agent,
    kind: inApp.failed ? "error" : (inApp.bellKind ?? BELL_KIND[request.kind]),
    tabId: target.kind === "terminal" ? target.tabId : 0,
    leafId: target.kind === "terminal" ? target.leafId : 0,
    session: target.kind === "terminal" ? target.session : null,
    title: inApp.label,
    questionId: target.kind === "question" ? target.questionId : undefined,
    read: outcome.desktop === "seen",
  });

  if (outcome.desktop === "in_app" && inApp.showToast) {
    inApp.showToast();
  } else if (outcome.desktop === "in_app") {
    const shown = inApp.text ?? request;
    toast(shown.title, {
      description: shown.body || undefined,
      action: { label: "Open", onClick: inApp.onOpen },
      duration: 6000,
    });
  }
  if (outcome.desktopError) {
    toast.error("This computer's notice did not show.", {
      description: outcome.desktopError,
    });
  }
  if (outcome.phone === "failed") {
    toast.error("Your device was not told.", {
      description: outcome.phoneError ?? undefined,
    });
  } else if (outcome.phone === "sent" && outcome.boardUnchecked) {
    // The reason is technical and already in the desktop's log.
    toast(BOARD_UNCHECKED);
  }
  return outcome;
}
