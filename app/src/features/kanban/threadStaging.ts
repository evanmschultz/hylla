/**
 * A long thread draws the comments near the screen first, and the rest in
 * pieces after the page has painted, one piece a frame, nearest first. A card
 * opens on its last comment, so the rows at the end are the ones on the
 * screen; each row costs style and layout before its frame can paint. A
 * moment later the whole thread is in the page, so find-in-page works as it
 * always did; a link to a comment not drawn yet draws the whole thread at once.
 */

import {
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";

/** A thread this long or shorter is drawn whole at once. */
export const THREAD_FIRST = 30;

/** Rows added a frame: in WebKit 20 take about 35 ms and 30 about 50, so 20 keeps a frame under 50 ms. */
export const THREAD_PIECE = 20;

/**
 * The id of the first comment drawn as the card opens: `null` draws the
 * whole thread. A linked comment must be in the page at once.
 */
export function stageFrom(
  comments: readonly { id: string }[],
  linked: string | null,
): string | null {
  if (comments.length <= THREAD_FIRST) return null;
  if (linked !== null && comments.some((c) => c.id === linked)) return null;
  return comments[comments.length - THREAD_FIRST].id;
}

/**
 * The comments drawn from `from` on. A comment that comes later is at the
 * end, so it is drawn too. With `from` gone, the whole thread.
 */
export function drawnFrom<T extends { id: string }>(
  comments: readonly T[],
  from: string | null,
): readonly T[] {
  if (from === null) return comments;
  const at = comments.findIndex((c) => c.id === from);
  return at <= 0 ? comments : comments.slice(at);
}

/**
 * The first comment drawn once the next piece is in: the piece just above
 * `from`. `null` when that piece reaches the first comment, or `from` is gone.
 */
export function earlierFrom(
  comments: readonly { id: string }[],
  from: string,
): string | null {
  const at = comments.findIndex((c) => c.id === from);
  return at <= THREAD_PIECE ? null : comments[at - THREAD_PIECE].id;
}

type Stage = { cardId: string; from: string | null };

/** Where the body was just before the rest was drawn. */
type Before = { top: number; height: number; keep: boolean };

/**
 * The comments to draw now on the open card, and the list they are drawn in.
 * Decided once per card shown, when its thread is first in hand; closed and
 * opened again, decided afresh.
 *
 * Each piece is added above what the reader sees, so the body scrolls by what
 * it grew, in the same commit, through `scrollInCard`: the scroll is the
 * card's own, never taken for the reader's. A reader looking above the thread
 * sees nothing move. A reader at the top of what is drawn gets the next piece
 * on the next frame. Another card, or none, stops the pieces still to come.
 *
 * @param card the open card; its comments count once its thread is here
 * @param linked the entry a link or push named
 * @param scrollInCard scrolls the body as the card's own scroll
 */
export function useStagedThread<T extends { id: string }>(
  card: { id: string; comments: readonly T[]; thread_held?: boolean } | null,
  linked: string | null,
  body: HTMLElement | null,
  scrollInCard: (body: HTMLElement, change: () => void) => void,
): { drawn: readonly T[]; list: RefObject<HTMLUListElement | null> } {
  const cardId = card?.id ?? null;
  const comments =
    card === null || card.thread_held === false ? null : card.comments;
  const [stage, setStage] = useState<Stage | null>(null);
  let now = stage;
  if (cardId === null || (stage?.cardId !== cardId && comments === null))
    now = null;
  else if (stage?.cardId !== cardId && comments !== null)
    now = { cardId, from: stageFrom(comments, linked) };
  else if (stage?.from != null && comments !== null) {
    // A link to an earlier comment, while only the end is drawn.
    if (stageFrom(comments, linked) === null) now = { cardId, from: null };
  }
  if (now !== stage) setStage(now);

  const list = useRef<HTMLUListElement | null>(null);
  const before = useRef<Before | null>(null);
  // The thread as last drawn: a comment may come while a piece waits.
  const latest = useRef(comments);
  useLayoutEffect(() => {
    latest.current = comments;
  });
  const from = now?.from ?? null;
  useEffect(() => {
    if (from === null || cardId === null || body === null) return;
    let task = 0;
    // The frame after the last paint, then the task after that one's paint:
    // one piece a frame, each one after the reader has seen the last.
    const frame = requestAnimationFrame(() => {
      task = window.setTimeout(() => {
        const first = list.current?.firstElementChild;
        before.current = {
          top: body.scrollTop,
          height: body.scrollHeight,
          keep:
            first != null &&
            first.getBoundingClientRect().top <=
              body.getBoundingClientRect().top,
        };
        // Chromium's scroll anchoring would move the view too, and a move the
        // card did not make is taken for the reader's. Off for this one piece
        // only; WebKit has none.
        const anchor = body.style.overflowAnchor;
        body.style.overflowAnchor = "none";
        try {
          // Drawn and kept in place in one go: a scroll between could not be
          // told from the rows coming.
          flushSync(() =>
            setStage((was) =>
              was?.cardId === cardId && was.from !== null
                ? {
                    cardId,
                    from: earlierFrom(latest.current ?? [], was.from),
                  }
                : was,
            ),
          );
        } finally {
          body.style.overflowAnchor = anchor;
          before.current = null;
        }
      }, 0);
    });
    return () => {
      cancelAnimationFrame(frame);
      window.clearTimeout(task);
    };
  }, [from, cardId, body]);
  useLayoutEffect(() => {
    const was = before.current;
    if (was === null || body === null) return;
    before.current = null;
    const grew = body.scrollHeight - was.height;
    scrollInCard(body, () => {
      body.scrollTop = was.top + (was.keep ? grew : 0);
    });
  });

  return {
    drawn: comments === null ? [] : drawnFrom(comments, now?.from ?? null),
    list,
  };
}
