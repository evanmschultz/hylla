/**
 * Who what the person writes goes to (DL-554), and how far it has got with
 * each of them (DL-439 item 7). Pure, so every rule is tested without a
 * screen.
 *
 * Names come from the desktop's board read: the declared default
 * recipients, the card's writers and the person. None is written here, so
 * nothing about who an agent is lives in the screen's code.
 */

import type {
  KanbanCard,
  KanbanFreeCard,
  KanbanReceipt,
} from "@/lib/hylla/types";
import { isBoardCard } from "./board";

type AnyCard = KanbanCard | KanbanFreeCard;

/** What an item carries about where it went. */
export interface Sent {
  to?: string[];
  sent_at?: string | null;
  receipts?: KanbanReceipt[];
}

/** How far an item has got with one recipient. */
export type Delivery = "pending" | "delivered" | "received";

/** The words each state is said in. */
export const DELIVERY_WORDS: Readonly<Record<Delivery, string>> = {
  pending: "Not delivered yet",
  delivered: "Delivered, not yet received",
  received: "Received",
};

/**
 * Each state's words on an item's one line, ahead of whom it is about:
 * "Received by orchestrator". Short, so the line reads in a narrow pane; the
 * full words are said per name with the times.
 */
export const DELIVERY_LINE: Readonly<Record<Delivery, string>> = {
  pending: "Not delivered to",
  delivered: "Delivered to",
  received: "Received by",
};

/** The board filter's words for cards still waiting on a receipt. */
export const NOT_YET_RECEIVED = "Not yet received";

/** `names` once each, in the order first seen, leaving out `person`. */
function onceEach(names: Iterable<string>, person: string | null): string[] {
  const out: string[] = [];
  for (const name of names) {
    if (name !== person && !out.includes(name)) out.push(name);
  }
  return out;
}

/**
 * Who a new card or comment goes to when the person picks no one else: the
 * declared default recipients.
 */
export function defaultRecipients(
  defaults: readonly string[],
  person: string | null,
): string[] {
  return onceEach(defaults, person);
}

/**
 * Who a reply goes to when the person picks no one else: whoever asked, then
 * the declared default recipients, who receive everything (DL-554 item 1).
 */
export function replyRecipients(
  asker: string,
  defaults: readonly string[],
  person: string | null,
): string[] {
  return onceEach([asker, ...defaults], person);
}

/**
 * Who the person may pick on a card: the default recipients and everyone who
 * has written on it, the same names the desktop checks a write against.
 */
export function pickableRecipients(
  defaults: readonly string[],
  writers: readonly string[],
  person: string | null,
): string[] {
  return onceEach([...defaults, ...writers], person);
}

/** Respond: exactly the entry's author (DL-555 item 3). */
export function respondTo(author: string): string[] {
  return [author];
}

/**
 * Respond all: everyone who has written on the card but the person, and no
 * one else (DL-555 item 3).
 */
export function respondAllTo(
  writers: readonly string[],
  person: string | null,
): string[] {
  return onceEach(writers, person);
}

/**
 * Whether "Respond all" says anything "Respond" does not: someone other than
 * the entry's author and the person has written on the card.
 */
export function respondAllDiffers(
  writers: readonly string[],
  author: string,
  person: string | null,
): boolean {
  return respondAllTo(writers, person).some((name) => name !== author);
}

/** How far `item` has got with `name`. */
export function deliveryOf(item: Sent, name: string): Delivery {
  const stages = (item.receipts ?? [])
    .filter((r) => r.to === name)
    .map((r) => r.stage);
  if (stages.includes("received")) return "received";
  if (stages.includes("delivered")) return "delivered";
  return "pending";
}

/** When `name` reached `stage` for `item`, or `null` when it has not. */
export function receiptAt(
  item: Sent,
  name: string,
  stage: KanbanReceipt["stage"],
): string | null {
  return (
    (item.receipts ?? []).find((r) => r.to === name && r.stage === stage)?.at ??
    null
  );
}

/**
 * An item's recipients grouped by how far it has got with them, each group in
 * the order its first name was picked: one line each, so two states are never
 * run together in one sentence.
 */
export function deliveryGroups(
  item: Sent,
): { state: Delivery; names: string[] }[] {
  const groups: { state: Delivery; names: string[] }[] = [];
  for (const name of item.to ?? []) {
    const state = deliveryOf(item, name);
    const group = groups.find((g) => g.state === state);
    if (group === undefined) groups.push({ state, names: [name] });
    else group.names.push(name);
  }
  return groups;
}

/** Whether `item` went to someone who has not said they received it. */
export function unreceived(item: Sent): boolean {
  return (item.to ?? []).some((name) => deliveryOf(item, name) !== "received");
}

/**
 * Whether anything on `card` (the card itself, a comment, a question or a
 * reply) is still waiting on a recipient's receipt.
 */
export function cardUnreceived(card: AnyCard): boolean {
  const items: Sent[] = [
    // A run's step card is made by its run and sent to no one.
    ...(isBoardCard(card) ? [card] : []),
    ...card.comments,
    ...card.questions.flatMap((q) => [q, ...q.answers]),
  ];
  return items.some(unreceived);
}
