import type { KanbanBoard, KanbanQuestion } from "@/lib/hylla/types";
import { useWindowFocus } from "@/modules/agents/lib/useWindowFocus";
import { plainWords } from "@/modules/markdown/plainWords";
import type { Tab } from "@/modules/tabs";
import {
  type FinishedCommand,
  hasLeaf,
  onCommandFinished,
  ptyIdForLeaf,
} from "@/modules/terminal";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import { toast } from "sonner";
import {
  type LostReason,
  NOTICE_LOST_EVENT,
  NOTICE_OPEN_EVENT,
  NOTICES_CHANGED_EVENT,
  type NoticeTarget,
  noticesGet,
} from "./api";
import { dropAnsweredQuestions } from "./bell";
import { lookingAt } from "./looking";
import {
  NOTICE_FROM_EARLIER,
  NOTICE_TOO_OLD,
  noticeTerminal,
  offerWayBack,
  openQuestion,
  openTerminal,
  STAYED,
  TERMINAL_GONE,
} from "./open";
import { sendNotice } from "./send";
import {
  ADDED_HEADING,
  type BoardAdd,
  type BoardComment,
  COMMENT_HEADING,
  commandNotice,
  developerAdds,
  knownAfter,
  newItems,
  onPrivateCards,
  openQuestions,
  othersComments,
  privateNotice,
  SHIPPED_QUESTION_POLL_MS,
} from "./text";

type Ctx = {
  tabs: Tab[];
  activeId: number;
  activeSpaceId: string;
  focused: boolean;
  onActivate: (tabId: number, leafId: number) => void;
  onShowTab: (tabId: number) => void;
  loadBoard: () => Promise<KanbanBoard>;
};

function terminalTab(tabs: Tab[], leafId: number): Tab | null {
  for (const t of tabs) {
    if (t.kind === "terminal" && hasLeaf(t.paneTree, leafId)) return t;
  }
  return null;
}

/** Whether the window shows a board tab in the space the person is in. */
function lookingAtBoard(ctx: Ctx): boolean {
  const board = ctx.tabs.find((t) => t.id === ctx.activeId);
  return board?.kind === "kanban" && lookingAt(ctx, board.id);
}

function onCommand(c: FinishedCommand, ref: { current: Ctx }): void {
  const ctx = ref.current;
  const tab = terminalTab(ctx.tabs, c.leafId);
  // A leaf outside every terminal tab is not one the person can be sent to.
  if (tab?.kind !== "terminal") return;
  const isPrivate = tab.private === true;
  const text = commandNotice(c, tab.title);
  const out = isPrivate ? privateNotice("long_command") : text;
  void sendNotice(
    {
      kind: "long_command",
      title: out.title,
      body: out.body,
      durationMs: c.durationMs,
      target: {
        kind: "terminal",
        tabId: tab.id,
        leafId: c.leafId,
        session: ptyIdForLeaf(c.leafId),
      },
      windowFocused: ctx.focused,
      looking: lookingAt(ctx, tab.id, c.leafId),
      private: isPrivate,
      idle: false,
    },
    {
      agent: "shell",
      label: text.label,
      text: { title: text.title, body: text.body },
      failed: text.failed,
      onOpen: () =>
        openTerminal(
          ref.current.tabs,
          tab.id,
          c.leafId,
          ref.current.onActivate,
        ),
    },
  );
}

function onQuestion(q: KanbanQuestion, ref: { current: Ctx }): void {
  const ctx = ref.current;
  // A notice cannot render Markdown: a link is said by its label.
  const said = q.title === null ? "" : plainWords(q.title);
  const title = said === "" ? "A new question" : said;
  void sendNotice(
    {
      kind: "question",
      title: "Hylla has a question",
      body: title,
      durationMs: null,
      target: { kind: "question", questionId: q.id },
      windowFocused: ctx.focused,
      looking: lookingAtBoard(ctx),
      private: false,
      idle: false,
    },
    {
      agent: q.author,
      label: title,
      onOpen: () => openQuestion(q.id),
    },
  );
}

/**
 * A comment someone else wrote goes out as a question does: the same kind, so
 * the same choice governs it, and the board has already told the phone.
 */
function onComment(c: BoardComment, ref: { current: Ctx }): void {
  const ctx = ref.current;
  void sendNotice(
    {
      kind: "question",
      title: COMMENT_HEADING,
      body: c.card,
      durationMs: null,
      target: { kind: "question", questionId: c.id },
      windowFocused: ctx.focused,
      looking: lookingAtBoard(ctx),
      private: false,
      idle: false,
    },
    {
      agent: c.author,
      label: c.card,
      bellKind: "comment",
      onOpen: () => openQuestion(c.id),
    },
  );
}

/**
 * Someone else added the developer to a card: the card arriving, said in its
 * own words and opened as the card itself, never as a comment.
 */
function onAdded(a: BoardAdd, ref: { current: Ctx }): void {
  const ctx = ref.current;
  void sendNotice(
    {
      kind: "question",
      title: ADDED_HEADING,
      body: a.card,
      durationMs: null,
      target: { kind: "question", questionId: a.cardId },
      windowFocused: ctx.focused,
      looking: lookingAtBoard(ctx),
      private: false,
      idle: false,
    },
    {
      agent: a.author,
      label: a.card,
      // The bell keeps board notices as questions or comments only; a row
      // that opens a card says it was an add (`NotificationBell.tsx`).
      bellKind: "comment",
      onOpen: () => openQuestion(a.cardId),
    },
  );
}

/**
 * Opens what a clicked desktop notice names and offers the way back to where
 * the person was. A terminal that was closed or a question that is gone says
 * so and leaves the person where they are.
 */
async function onOpen(
  target: NoticeTarget,
  ref: { current: Ctx },
): Promise<void> {
  const back = ref.current.activeId;
  let opened: boolean;
  if (target.kind === "terminal") {
    const { tabs, onActivate } = ref.current;
    const at = noticeTerminal(tabs, target);
    opened = at !== null && openTerminal(tabs, at.tabId, at.leafId, onActivate);
    if (at === null) toast.error(TERMINAL_GONE, { description: STAYED });
  } else {
    openQuestion(target.questionId);
    opened = true;
  }
  if (opened) offerWayBack(() => ref.current.onShowTab(back));
}

/** A click on a notice this run can no longer open says why, and stays put. */
function onLost(reason: LostReason): void {
  toast.error(reason === "too_old" ? NOTICE_TOO_OLD : NOTICE_FROM_EARLIER, {
    description: STAYED,
  });
}

function listenFor<T>(event: string, handle: (payload: T) => void) {
  let alive = true;
  let unlisten: (() => void) | undefined;
  listen<T>(event, (e) => handle(e.payload))
    .then((u) => {
      if (alive) unlisten = u;
      else u();
    })
    .catch((e: unknown) =>
      console.error(`[hylla] notices: listening for ${event} failed:`, e),
    );
  return () => {
    alive = false;
    unlisten?.();
  };
}

/**
 * The desktop's notices: long commands, board questions, comments and adds
 * of the developer to a card, and clicks on a notice. Terminal attention goes through the agents bridge, which already
 * hears it.
 */
export function NoticesBridge({
  tabs,
  activeId,
  activeSpaceId,
  onActivate,
  onShowTab,
  loadBoard,
}: {
  tabs: Tab[];
  activeId: number;
  activeSpaceId: string;
  onActivate: (tabId: number, leafId: number) => void;
  onShowTab: (tabId: number) => void;
  loadBoard: () => Promise<KanbanBoard>;
}) {
  const focused = useWindowFocus();
  const ctxRef = useRef<Ctx>({
    tabs,
    activeId,
    activeSpaceId,
    focused,
    onActivate,
    onShowTab,
    loadBoard,
  });
  ctxRef.current = {
    tabs,
    activeId,
    activeSpaceId,
    focused,
    onActivate,
    onShowTab,
    loadBoard,
  };

  useEffect(() => onCommandFinished((c) => onCommand(c, ctxRef)), []);

  useEffect(
    () =>
      listenFor<NoticeTarget>(
        NOTICE_OPEN_EVENT,
        (target) => void onOpen(target, ctxRef),
      ),
    [],
  );
  useEffect(() => listenFor<LostReason>(NOTICE_LOST_EVENT, onLost), []);

  useEffect(() => {
    let alive = true;
    let busy = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let known: Set<string> | null = null;
    let knownComments: Set<string> | null = null;
    let knownAdds: Set<string> | null = null;
    let failedBeforeBaseline = false;
    // The cadence a failed read of the setting retries at, so the loop never
    // ends on one: the last one declared, or the shipped one before any read.
    let lastWait = SHIPPED_QUESTION_POLL_MS;
    const tick = async (): Promise<void> => {
      if (busy) return;
      busy = true;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      try {
        await look();
      } finally {
        busy = false;
      }
    };
    const look = async (): Promise<void> => {
      let wait: number;
      try {
        wait = (await noticesGet()).notices?.question_poll_ms ?? 0;
        if (wait > 0) lastWait = wait;
      } catch (e) {
        console.error(
          "[hylla] notices: reading the Notices setting failed:",
          e,
        );
        wait = lastWait;
      }
      // No declared cadence: nothing to schedule until the setting is saved,
      // which says so on its page and wakes this loop.
      if (!alive || wait <= 0) return;
      try {
        const board = await ctxRef.current.loadBoard();
        dropAnsweredQuestions(board);
        // Known all the same, so a draft sent later raises nothing for what
        // was written on it before.
        const drafted = onPrivateCards(board);
        const open = openQuestions(board);
        for (const q of newItems(open, known, failedBeforeBaseline)) {
          if (!drafted.has(q.id)) onQuestion(q, ctxRef);
        }
        // What went stays known a while, so a card archived and restored
        // raises nothing for what it held.
        known = knownAfter(known, open);
        // The first read that lands is the baseline even after a failed one:
        // the board holds every comment ever written on it, and calling them
        // all new would bury the person in notices. The card's bubble still
        // marks one written meanwhile.
        const comments = othersComments(board);
        for (const c of newItems(comments, knownComments, false)) {
          if (!drafted.has(c.id)) onComment(c, ctxRef);
        }
        knownComments = knownAfter(knownComments, comments);
        // Each add is its own news, by its line: a later add to the same card
        // is news again.
        const adds = developerAdds(board);
        for (const a of newItems(adds, knownAdds, false)) {
          if (!drafted.has(a.id)) onAdded(a, ctxRef);
        }
        knownAdds = knownAfter(knownAdds, adds);
      } catch (e) {
        if (known === null) failedBeforeBaseline = true;
        console.error("[hylla] notices: reading the board failed:", e);
      }
      if (alive) timer = setTimeout(() => void tick(), wait);
    };
    void tick();
    const changed = listen(NOTICES_CHANGED_EVENT, () => void tick());
    return () => {
      alive = false;
      if (timer !== undefined) clearTimeout(timer);
      void changed.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  return null;
}
