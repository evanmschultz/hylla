/**
 * Which open questions this reader has already seen, so a card can wear a
 * bubble while it asks something nobody here has looked at, as a mail app
 * marks an unread message. Opening a card sees what it asks; a question asked
 * on it later brings the bubble back.
 *
 * Kept in this device's `localStorage`, as typed answers are
 * (`lib/fieldDraft.ts`), so a relaunch does not bring cleared bubbles back.
 * It belongs to this device: a card opened on the phone still wears its
 * bubble on the desktop.
 */

import type { KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { useSyncExternalStore } from "react";
import { toast } from "sonner";

type DetailCard = KanbanCard | KanbanFreeCard;

const KEY = "hylla:board-seen";
const NOT_KEPT_ID = "board-seen-not-kept";
const NOT_READ_ID = "board-seen-not-read";

const NONE: ReadonlySet<string> = new Set();

/** The last value read, so an unchanged store hands back the same set. */
let last: { raw: string | null; ids: ReadonlySet<string> } | null = null;
/** What this session has seen when the store refused to keep it. */
let held: ReadonlySet<string> | null = null;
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
    throw new Error("it is not a list of question ids");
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

/** The questions seen, the same set until it changes. */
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

/** Marks these questions seen. */
export function markSeen(ids: readonly string[]): void {
  const was = seenQuestions();
  if (ids.every((id) => was.has(id))) return;
  save(new Set([...was, ...ids]));
}

/**
 * Forgets every seen question that is no longer open, so the store holds only
 * what can still wear a bubble and never grows with the board's history.
 */
export function forgetClosed(open: ReadonlySet<string>): void {
  const was = seenQuestions();
  const kept = [...was].filter((id) => open.has(id));
  if (kept.length === was.size) return;
  save(new Set(kept));
}

/** The ids of a card's questions still waiting for an answer. */
export function openOn(card: DetailCard): string[] {
  return card.questions.filter((q) => q.answers.length === 0).map((q) => q.id);
}

/** Whether a card asks something this reader has not seen yet. */
export function unseenOn(card: DetailCard, seen: ReadonlySet<string>): boolean {
  return card.questions.some((q) => q.answers.length === 0 && !seen.has(q.id));
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The questions seen, re-rendering when that changes. */
export function useSeenQuestions(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, seenQuestions);
}
