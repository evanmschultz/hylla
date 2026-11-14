/**
 * Which open questions and which comments this reader has already seen, so a
 * card can wear a bubble while it holds news nobody here has looked at, as a
 * mail app marks an unread message. Opening a card sees what it holds; a
 * question asked or a comment written on it later brings the bubble back, as
 * does someone else adding the developer to its recipients. The developer's
 * own comments and changes are never news to him.
 *
 * Kept in this device's `localStorage`, as typed answers are
 * (`lib/fieldDraft.ts`), so a relaunch does not bring cleared bubbles back.
 * It belongs to this device: a card opened on the phone still wears its
 * bubble on the desktop.
 */

import type { KanbanBoard, KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { sayPairingEndLeft } from "@/lib/pairingEndLeft";
import { onPairingEnd } from "@/lib/remote/linkStatus";
import {
  addsDeveloper,
  DEVELOPER_AUTHOR,
  keepRecentGone,
} from "@/modules/notices/text";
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
/**
 * Set once this device has counted the adds of the developer already on the
 * board as seen. Apart from the comments' flag: a device that counted its
 * comments before cards listed their adds would otherwise mark every card
 * the developer was ever added to.
 */
const ADDS_COUNTED_KEY = "hylla:board-seen-adds-counted";
const NOT_KEPT_ID = "board-seen-not-kept";
const NOT_READ_ID = "board-seen-not-read";

const NONE: ReadonlySet<string> = new Set();

/** The last value read, so an unchanged store hands back the same set. */
let last: { raw: string | null; ids: ReadonlySet<string> } | null = null;
/** What this session has seen when the store refused to keep it. */
let held: ReadonlySet<string> | null = null;
/** This session counted the board's comments when the store could not say so. */
let countedHere = false;
/** This session counted the board's adds when the store could not say so. */
let addsCountedHere = false;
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

/** Marks these questions and comments seen. */
export function markSeen(ids: readonly string[]): void {
  const was = seenQuestions();
  if (ids.every((id) => was.has(id))) return;
  save(new Set([...was, ...ids]));
}

/**
 * Forgets the oldest seen ids that can no longer wear a bubble, beyond
 * `GONE_KEPT`, so the store never grows with the board's history. An
 * archived card is absent from `open` as a deleted one is; its ids stay, so a
 * restore shows nothing seen before as new.
 */
export function forgetClosed(open: ReadonlySet<string>): void {
  const was = seenQuestions();
  const kept = keepRecentGone(was, open);
  if (kept.length === was.size) return;
  save(new Set(kept));
}

/** The ids of a card's comments written by someone other than the developer. */
export function othersCommentsOn(card: DetailCard): string[] {
  return card.comments
    .filter((c) => c.author !== DEVELOPER_AUTHOR)
    .map((c) => c.id);
}

/**
 * The ids of a card's history lines in which someone else added the
 * developer: the card arriving for him, news as a comment is.
 */
export function addsOfDeveloperOn(card: DetailCard): string[] {
  return (card.history ?? []).filter(addsDeveloper).map((e) => e.id);
}

/**
 * The ids on a card that can wear a bubble: its questions still waiting for an
 * answer, the comments others wrote on it, and each add of the developer to
 * it by someone else.
 */
export function openOn(card: DetailCard): string[] {
  return [
    ...card.questions.filter((q) => q.answers.length === 0).map((q) => q.id),
    ...othersCommentsOn(card),
    ...addsOfDeveloperOn(card),
  ];
}

/** Whether a card holds a question or a comment this reader has not seen. */
export function unseenOn(card: DetailCard, seen: ReadonlySet<string>): boolean {
  return openOn(card).some((id) => !seen.has(id));
}

/**
 * The first time this device reads a board, the comments and adds already on
 * it count as seen: they were written before this device could show them.
 *
 * @param matched the board was read from the desktop now, not a saved copy:
 *   a saved copy may hold no adds at all, so its adds count as seen but the
 *   count is done only on the first read that matched the desktop
 */
export function countCommentsOnce(board: KanbanBoard, matched = true): void {
  const cards = [...board.cards, ...board.free_cards];
  if (!flagged(COMMENTS_COUNTED_KEY, countedHere)) {
    markSeen(cards.flatMap(othersCommentsOn));
    if (!flag(COMMENTS_COUNTED_KEY)) countedHere = true;
  }
  if (!flagged(ADDS_COUNTED_KEY, addsCountedHere)) {
    markSeen(cards.flatMap(addsOfDeveloperOn));
    if (matched && !flag(ADDS_COUNTED_KEY)) addsCountedHere = true;
  }
}

/**
 * Sets `key`; false when the store refused, so the caller holds it for this
 * session, as the seen ids are held (`save` has said so if there were any).
 */
function flag(key: string): boolean {
  try {
    const store = storage();
    if (store === null) throw new Error("this device has no local storage");
    store.setItem(key, "1");
    return true;
  } catch {
    return false;
  }
}

function flagged(key: string, here: boolean): boolean {
  if (here) return true;
  try {
    return (storage()?.getItem(key) ?? null) !== null;
  } catch {
    return false;
  }
}

/**
 * The ids seen were the paired computer's board's, so they go with that
 * pairing: the next one reads its board as on a first start. Only the phone
 * ends a pairing. Exported for the phone's entry, which signs out before the
 * board may have loaded this module.
 */
export function forgetAllSeen(): void {
  last = null;
  held = null;
  countedHere = false;
  addsCountedHere = false;
  let stays: string | null = null;
  try {
    const store = storage();
    store?.removeItem(KEY);
    store?.removeItem(COMMENTS_COUNTED_KEY);
    store?.removeItem(ADDS_COUNTED_KEY);
  } catch (e) {
    // Hidden for this session; the old ids stay on the device.
    held = NONE;
    stays = `They stay on this device. ${why(e)}`;
  }
  // Said on the screen a sign-out lands on, where no toast draws.
  sayPairingEndLeft("seen", stays);
  for (const l of listeners) l();
}
onPairingEnd(forgetAllSeen);

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The questions and comments seen, re-rendering when that changes. */
export function useSeenQuestions(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, seenQuestions);
}
