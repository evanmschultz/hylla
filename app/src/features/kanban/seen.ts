/**
 * Which open questions and which comments this reader has already seen, so a
 * card can wear a bubble while it holds news nobody here has looked at, as a
 * mail app marks an unread message. Opening a card sees what it holds; a
 * question asked or a comment written on it later brings the bubble back. The
 * developer's own comments are never news to him.
 *
 * Kept in this device's `localStorage`, as typed answers are
 * (`lib/fieldDraft.ts`), so a relaunch does not bring cleared bubbles back.
 * It belongs to this device: a card opened on the phone still wears its
 * bubble on the desktop.
 */

import type { KanbanBoard, KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { DEVELOPER_AUTHOR } from "@/modules/notices/text";
import { useSyncExternalStore } from "react";
import { toast } from "sonner";

type DetailCard = KanbanCard | KanbanFreeCard;

const KEY = "hylla:board-seen";
/**
 * Set once this device has counted the comments already on the board as
 * seen, so the comments written before bubbles covered them do not light up
 * every card at once.
 */
const COMMENTS_COUNTED_KEY = "hylla:board-seen-comments-counted";
const NOT_KEPT_ID = "board-seen-not-kept";
const NOT_READ_ID = "board-seen-not-read";

const NONE: ReadonlySet<string> = new Set();

/** The last value read, so an unchanged store hands back the same set. */
let last: { raw: string | null; ids: ReadonlySet<string> } | null = null;
/** What this session has seen when the store refused to keep it. */
let held: ReadonlySet<string> | null = null;
/** This session counted the board's comments when the store could not say so. */
let countedHere = false;
const listeners = new Set<() => void>();

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

function why(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A value that is not a list of ids is said once and read as nothing seen. */
function parse(raw: string | null): ReadonlySet<string> {
  if (raw === null) return NONE;
  try {
    const value: unknown = JSON.parse(raw);
    if (Array.isArray(value) && value.every((id) => typeof id === "string")) {
      return new Set(value);
    }
    throw new Error("it is not a list of ids");
  } catch (e) {
    // Read while a component renders; the toast is told after it.
    queueMicrotask(() =>
      toast.error("Hylla could not read which cards you opened", {
        id: NOT_READ_ID,
        description: `Cards may show as new again. ${why(e)}`,
      }),
    );
    return NONE;
  }
}

/** The questions and comments seen, the same set until it changes. */
export function seenQuestions(): ReadonlySet<string> {
  if (held !== null) return held;
  let raw: string | null;
  try {
    raw = storage()?.getItem(KEY) ?? null;
  } catch {
    raw = null;
  }
  if (last === null || last.raw !== raw) last = { raw, ids: parse(raw) };
  return last.ids;
}

function save(next: ReadonlySet<string>): void {
  try {
    const store = storage();
    if (store === null) throw new Error("this device has no local storage");
    if (next.size === 0) store.removeItem(KEY);
    else store.setItem(KEY, JSON.stringify([...next]));
    held = null;
  } catch (e) {
    // Still cleared for this session; only a relaunch brings the bubbles back.
    held = next;
    toast.error("Opened cards are not being remembered", {
      id: NOT_KEPT_ID,
      description: `Their bubbles come back when Hylla restarts. ${why(e)}`,
    });
  }
  for (const l of listeners) l();
}

type WatermarkKind = "card-shown" | "card-comment-baseline";

function watermark(card: DetailCard, kind: WatermarkKind, seq: number): string {
  return `${kind}:${encodeURIComponent(card.id)}:${seq}`;
}

function readWatermark(id: string) {
  const match = /^(card-shown|card-comment-baseline):([^:]+):(\d+)$/.exec(id);
  if (match === null) return null;
  const seq = Number(match[3]);
  if (!Number.isSafeInteger(seq)) return null;
  return { key: `${match[1]}:${match[2]}`, card: match[2], seq };
}

const watermarkIndexes = new WeakMap<
  ReadonlySet<string>,
  Map<string, number>
>();
function watermarkIndex(seen: ReadonlySet<string>): Map<string, number> {
  let index = watermarkIndexes.get(seen);
  if (index !== undefined) return index;
  index = new Map();
  for (const id of seen) {
    const mark = readWatermark(id);
    if (mark !== null)
      index.set(mark.key, Math.max(index.get(mark.key) ?? -1, mark.seq));
  }
  watermarkIndexes.set(seen, index);
  return index;
}

/** Local watermarks never replace the real entry ids used by delivery. */
export function markSeen(ids: readonly string[]): void {
  const was = seenQuestions();
  const next = new Set(was);
  const maxima = new Map(watermarkIndex(was));
  for (const id of ids) {
    const mark = readWatermark(id);
    if (mark === null) next.add(id);
    else maxima.set(mark.key, Math.max(maxima.get(mark.key) ?? -1, mark.seq));
  }
  for (const id of next) {
    const mark = readWatermark(id);
    if (mark !== null && mark.seq !== maxima.get(mark.key)) next.delete(id);
  }
  for (const [key, seq] of maxima) next.add(`${key}:${seq}`);
  if (next.size === was.size && [...next].every((id) => was.has(id))) return;
  save(next);
}

/** Full board membership bounds the device's local watermarks. */
export function forgetClosed(cards: readonly DetailCard[]): void {
  const was = seenQuestions();
  const current = new Set(cards.map((card) => encodeURIComponent(card.id)));
  const open = new Set(cards.flatMap(openOn));
  const kept = [...was].filter((id) => {
    const mark = readWatermark(id);
    if (mark !== null) return current.has(mark.card);
    // General activity is not evidence that a relevant entry was shown.
    if (id.startsWith("card-seq:")) return false;
    // Header-only cards cannot tell which compatibility entry ids remain open.
    return open.has(id);
  });
  if (kept.length === was.size) return;
  save(new Set(kept));
}

/** The ids of a card's comments written by someone other than the developer. */
export function othersCommentsOn(card: DetailCard): string[] {
  return card.comments
    .filter((c) => c.author !== DEVELOPER_AUTHOR)
    .map((c) => c.id);
}

/** Relevant maxima are evidence only for the matching, fully loaded detail. */
function shownSeq(card: DetailCard): number | null {
  const h = card.header;
  if (
    h === undefined ||
    card.header_only ||
    card.thread_held === false ||
    card.thread_stale === true ||
    card.touched_seq !== h.touched_seq ||
    ("version" in card && card.version !== h.version)
  )
    return null;
  const other = h.last_other_comment_seq ?? -1;
  const question =
    h.open_question_count > 0 ? (h.last_open_question_seq ?? -1) : -1;
  const seq = Math.max(other, question);
  return seq < 0 ? null : seq;
}

export function cardWatermark(card: DetailCard): string {
  return watermark(card, "card-shown", shownSeq(card) ?? -1);
}

/** Local seen tokens, never item ids for the delivery viewed API. */
export function openOn(card: DetailCard): string[] {
  if (
    card.header_only ||
    (card.header !== undefined && card.thread_held === false)
  )
    return [];
  const seq = shownSeq(card);
  return [
    ...(seq === null ? [] : [watermark(card, "card-shown", seq)]),
    ...card.questions.filter((q) => q.answers.length === 0).map((q) => q.id),
    ...othersCommentsOn(card),
  ];
}

/** Relevant news tokens also let the Board dot ignore unrelated activity. */
export function unseenIdsOn(
  card: DetailCard,
  seen: ReadonlySet<string>,
): string[] {
  const h = card.header;
  if (h === undefined) return openOn(card).filter((id) => !seen.has(id));
  const key = encodeURIComponent(card.id);
  const index = watermarkIndex(seen);
  const shown = index.get(`card-shown:${key}`) ?? -1;
  const baseline = index.get(`card-comment-baseline:${key}`) ?? -1;
  const ids: string[] = [];
  if (
    h.last_other_comment_seq != null &&
    h.last_other_comment_seq > Math.max(shown, baseline)
  )
    ids.push(`card-other-comment:${key}:${h.last_other_comment_seq}`);
  if (
    h.open_question_count > 0 &&
    h.last_open_question_seq != null &&
    h.last_open_question_seq > shown
  )
    ids.push(`card-open-question:${key}:${h.last_open_question_seq}`);
  // A linked entry attached below an existing maximum needs its own coverage;
  // card board-seen-watermark-linked-entry-hole-2026-11-08 tracks that rare hole.
  return ids;
}

/** Whether a card holds a question or a comment this reader has not seen. */
export function unseenOn(card: DetailCard, seen: ReadonlySet<string>): boolean {
  return unseenIdsOn(card, seen).length > 0;
}

/**
 * The first time this device reads a board, the comments already on it count
 * as seen: they were written before a comment could wear a bubble.
 */
export function countCommentsOnce(board: KanbanBoard): void {
  if (counted()) return;
  markSeen(
    [...board.cards, ...board.free_cards].flatMap((card) => {
      const seq = card.header?.last_other_comment_seq;
      return [
        ...othersCommentsOn(card),
        ...(seq == null ? [] : [watermark(card, "card-comment-baseline", seq)]),
      ];
    }),
  );
  try {
    const store = storage();
    if (store === null) throw new Error("this device has no local storage");
    store.setItem(COMMENTS_COUNTED_KEY, "1");
  } catch {
    // Held for this session, as the seen ids are when the store refuses
    // them; `save` has said so if there were any.
    countedHere = true;
  }
}

function counted(): boolean {
  if (countedHere) return true;
  try {
    return (storage()?.getItem(COMMENTS_COUNTED_KEY) ?? null) !== null;
  } catch {
    return false;
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The questions and comments seen, re-rendering when that changes. */
export function useSeenQuestions(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, seenQuestions);
}
