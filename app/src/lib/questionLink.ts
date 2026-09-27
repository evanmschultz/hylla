/**
 * The question a tapped push asked the app to open, held until the board opens
 * it. The phone shell writes it (`app/src/mobile/QuestionLinks.tsx`); the App
 * opens the board on it and the board lands on the question. One slot: a newer
 * tap replaces an older one nobody opened yet.
 */

import * as React from "react";

export type LinkedQuestion = {
  /** Work-graph node id of the question. */
  id: string;
  /** Distinguishes two taps on the same question, so the second still lands. */
  seq: number;
};

let pending: LinkedQuestion | null = null;
let seq = 0;
const listeners = new Set<() => void>();

function changed(): void {
  for (const l of listeners) l();
}

/** Asks the app to open question `id` on the board. */
export function requestQuestion(id: string): void {
  seq += 1;
  pending = { id, seq };
  changed();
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
 * Brings the board to the front while a tapped question waits for it. Another
 * tab taking the front before the board has read — the phone attaching the
 * desktop's session on connect — brings it back, until the board settles the
 * question or the person dismisses it.
 */
export function useOpenBoardOnLinkedQuestion(
  openBoard: () => void,
  boardShown: boolean,
): void {
  const linked = useLinkedQuestion();
  const open = React.useRef(openBoard);
  open.current = openBoard;
  React.useEffect(() => {
    if (linked !== null && !boardShown) open.current();
  }, [linked, boardShown]);
}
