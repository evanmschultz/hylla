/**
 * The question a tapped push asked the app to open, held until the board opens
 * it. The phone shell writes it (`app/src/mobile/QuestionLinks.tsx`); the App
 * opens the board on it and the board lands on the question. One slot: a newer
 * tap replaces an older one nobody opened yet.
 */

import * as React from "react";

/** What a tap or a link asked to open, in the words the reader is told. */
export type LinkedWhat = "card" | "comment" | "question" | "reply" | "outcome";

export type LinkedQuestion = {
  /** Work-graph node id of the question. */
  id: string;
  /** Distinguishes two taps on the same question, so the second still lands. */
  seq: number;
  /**
   * What `id` is, for the words said while it opens or when it is not on
   * the board. A push names a question; a link in a card may name any item.
   */
  what: LinkedWhat;
};

let pending: LinkedQuestion | null = null;
let seq = 0;
const listeners = new Set<() => void>();

function changed(): void {
  for (const l of listeners) l();
}

/**
 * A board item's id, `hylla.work@main/<kind>/<key>`, read for its kind, as
 * `WorkNodeKind::of_id` reads it on the desktop: a push carries the id alone.
 */
const ITEM_ID =
  /^hylla\.work@main\/(card|comment|question|answer|outcome)\/[^/]+$/;

/**
 * What `id` names, in the board's word. An id naming no board item reads as
 * a question, the one thing a push names when it is not a comment.
 */
export function linkedWhatOf(id: string): LinkedWhat {
  const kind = ITEM_ID.exec(id)?.[1];
  if (kind === undefined) return "question";
  return kind === "answer" ? "reply" : (kind as LinkedWhat);
}

/** Asks the app to open `id`, a `what`, on the board. */
export function requestQuestion(
  id: string,
  what: LinkedWhat = linkedWhatOf(id),
): void {
  seq += 1;
  pending = { id, seq, what };
  changed();
}

/**
 * Whether a question was asked for since this page loaded, settled or not.
 * The board settles a tap as soon as it opens the card, but the phone's
 * launch mirror can finish listing the desktop's terminals after that, and
 * must not then put a terminal over the card the person tapped to read.
 */
export function questionRequestedThisLaunch(): boolean {
  return seq > 0;
}

/** The board opened it, or the person dismissed it. */
export function settleQuestion(which: LinkedQuestion): void {
  if (pending?.seq !== which.seq) return;
  pending = null;
  changed();
}

export function pendingQuestion(): LinkedQuestion | null {
  return pending;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The question waiting to be opened, re-rendering on every change. */
export function useLinkedQuestion(): LinkedQuestion | null {
  return React.useSyncExternalStore(subscribe, pendingQuestion);
}

/**
 * Where leaving the question a tap opened goes: the screen the reader was on
 * when the tap brought the board forward. None when the board was already on
 * screen, so a reader who came from the board stays on it.
 */
let returnFor: { seq: number; back: (() => void) | null } | null = null;

/**
 * The reader closed the question a tap opened: back to the screen before it.
 * Once, so a later close of some other card never jumps screens.
 */
export function leaveLinkedQuestion(): void {
  const back = returnFor?.back ?? null;
  returnFor = null;
  back?.();
}

/**
 * The reader went somewhere else on their own, as the board's home: the
 * screen a tap took them from is no longer where closing a card goes.
 */
export function forgetLinkedReturn(): void {
  returnFor = null;
}

/**
 * Brings the board to the front while a tapped question waits for it. Another
 * tab taking the front before the board has read — the phone attaching the
 * desktop's session on connect — brings it back, until the board settles the
 * question or the person dismisses it.
 *
 * `leaving` is asked once per tap, before the board comes forward, for how to
 * return to the screen on the front now.
 *
 * Nothing moves until `restored`: putting the saved tabs back sets the saved
 * front tab, which would replace a board opened before it.
 */
export function useOpenBoardOnLinkedQuestion(
  openBoard: () => void,
  boardShown: boolean,
  leaving: (() => () => void) | undefined,
  restored: boolean,
): void {
  const linked = useLinkedQuestion();
  const open = React.useRef(openBoard);
  open.current = openBoard;
  const leave = React.useRef(leaving);
  leave.current = leaving;
  React.useEffect(() => {
    if (linked === null || !restored) return;
    // The first screen this tap found is the one it took the reader from; a
    // tab that pushed in front of the board afterwards was never theirs.
    // A tap landing on a board an earlier tap brought forward keeps that
    // tap's way back: the reader still came from the screen before it.
    if (returnFor?.seq !== linked.seq) {
      returnFor = {
        seq: linked.seq,
        back: boardShown
          ? (returnFor?.back ?? null)
          : (leave.current?.() ?? null),
      };
    }
    if (!boardShown) open.current();
  }, [linked, boardShown, restored]);
}
