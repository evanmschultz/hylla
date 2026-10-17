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

/** Older names, each mapped to the current name it means. */
export type Aliases = Readonly<Record<string, string>>;

const NO_ALIASES: Aliases = {};

/**
 * Who the board knows, from its read (DL-438 item 5, DL-619): the declared
 * defaults, everyone the person may address on any card, and the older names
 * that still lead to someone.
 */
export interface BoardNames {
  defaults: readonly string[];
  participants: readonly string[];
  aliases: Aliases;
}

/** The names a board read carries; a field it lacks is none. */
export function boardNamesOf(
  board: {
    recipients_default?: readonly string[];
    participants?: readonly string[];
    aliases?: Aliases;
  } | null,
): BoardNames {
  return {
    defaults: board?.recipients_default ?? [],
    participants: board?.participants ?? [],
    aliases: board?.aliases ?? NO_ALIASES,
  };
}

/** The one name `name` goes by now: what it is an alias of, else itself. */
export function currentName(name: string, names: { aliases: Aliases }): string {
  // Own keys only: a name such as "constructor" is no alias.
  const to: unknown = Object.getOwnPropertyDescriptor(
    names.aliases,
    name,
  )?.value;
  return typeof to === "string" ? to : name;
}

/**
 * `names` by their current names, once each, in the order first seen,
 * leaving out `person`.
 */
function onceEach(
  names: Iterable<string>,
  person: string | null,
  aliases: Aliases,
): string[] {
  const me = person === null ? null : currentName(person, { aliases });
  const out: string[] = [];
  for (const name of names) {
    const current = currentName(name, { aliases });
    // A blank name is no one: a line saying it went to "" names nobody.
    if (current.trim() === "") continue;
    if (current !== me && !out.includes(current)) out.push(current);
  }
  return out;
}

/**
 * Who a new card or comment goes to when the person picks no one else: the
 * declared default recipients.
 */
export function defaultRecipients(
  names: BoardNames,
  person: string | null,
): string[] {
  return onceEach(names.defaults, person, names.aliases);
}

/**
 * Who the next comment goes to once one is sent to `sent`: the defaults
 * again, in the order the person put them in, so a send never shuffles the
 * names under them. Defaults they had left off follow, in their own order.
 * `null` where that is the defaults' own order, so the next starts from them.
 * Both sides come in by their current names, as the comment box holds them.
 */
export function nextAfterSend(
  defaults: readonly string[],
  sent: readonly string[],
): string[] | null {
  const ours = onceEach(defaults, null, NO_ALIASES);
  const theirs = onceEach(sent, null, NO_ALIASES);
  const next = [
    ...theirs.filter((n) => ours.includes(n)),
    ...ours.filter((n) => !theirs.includes(n)),
  ];
  return next.every((n, i) => n === ours[i]) ? null : next;
}

/**
 * Who a reply goes to when the person picks no one else: whoever asked, then
 * the declared default recipients, who receive everything (DL-554 item 1).
 */
export function replyRecipients(
  asker: string,
  names: BoardNames,
  person: string | null,
): string[] {
  return onceEach([asker, ...names.defaults], person, names.aliases);
}

/**
 * Everyone the person may pick, the one list every picker shows (new card,
 * comment, reply, question): the defaults, every session and person the
 * board knows, and whoever has written on this card (none on a new one). The
 * same names the desktop accepts.
 */
export function recipientChoices(
  names: BoardNames,
  writers: readonly string[],
  person: string | null,
): string[] {
  return onceEach(
    [...names.defaults, ...names.participants, ...writers],
    person,
    names.aliases,
  );
}

/** Respond: exactly the entry's author (DL-555 item 3). */
export function respondTo(
  author: string,
  names: { aliases: Aliases },
): string[] {
  return [currentName(author, names)];
}

/**
 * Respond all: everyone who has written on the card but the person, and no
 * one else (DL-555 item 3).
 */
export function respondAllTo(
  writers: readonly string[],
  person: string | null,
  names: { aliases: Aliases },
): string[] {
  return onceEach(writers, person, names.aliases);
}

/**
 * Whether "Respond all" says anything "Respond" does not: someone other than
 * the entry's author and the person has written on the card.
 */
export function respondAllDiffers(
  writers: readonly string[],
  author: string,
  person: string | null,
  names: { aliases: Aliases },
): boolean {
  const one = currentName(author, names);
  return respondAllTo(writers, person, names).some((name) => name !== one);
}

/** Whether a receipt to `to` is one from `name`'s session. */
function sameSession(to: string, name: string, aliases: Aliases): boolean {
  return currentName(to, { aliases }) === currentName(name, { aliases });
}

/** How far `item` has got with `name`. */
export function deliveryOf(
  item: Sent,
  name: string,
  aliases: Aliases = NO_ALIASES,
): Delivery {
  const stages = (item.receipts ?? [])
    .filter((r) => sameSession(r.to, name, aliases))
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
  aliases: Aliases = NO_ALIASES,
): string | null {
  return (
    (item.receipts ?? []).find(
      (r) => sameSession(r.to, name, aliases) && r.stage === stage,
    )?.at ?? null
  );
}

/** An item's recipients by their current names, once each. */
export function sentTo(item: Sent, aliases: Aliases = NO_ALIASES): string[] {
  return onceEach(item.to ?? [], null, aliases);
}

/**
 * An item's recipients grouped by how far it has got with them, each group in
 * the order its first name was picked: one line each, so two states are never
 * run together in one sentence. An older name is shown by its current name.
 */
export function deliveryGroups(
  item: Sent,
  aliases: Aliases = NO_ALIASES,
): { state: Delivery; names: string[] }[] {
  const groups: { state: Delivery; names: string[] }[] = [];
  for (const name of sentTo(item, aliases)) {
    const state = deliveryOf(item, name, aliases);
    const group = groups.find((g) => g.state === state);
    if (group === undefined) groups.push({ state, names: [name] });
    else group.names.push(name);
  }
  return groups;
}

/** Whether `item` went to someone who has not said they received it. */
export function unreceived(item: Sent, aliases: Aliases = NO_ALIASES): boolean {
  return sentTo(item, aliases).some(
    (name) => deliveryOf(item, name, aliases) !== "received",
  );
}

/**
 * Whether `name` is on `card` (DL-643, C5.1): its maker, anyone who wrote on
 * it, or anyone any of it was sent to, each by the name they go by now.
 */
export function onCard(
  card: AnyCard,
  aliases: Aliases = NO_ALIASES,
): (name: string) => boolean {
  const items: { author: string; to?: string[] }[] = [
    card,
    ...card.comments,
    ...card.outcomes,
    ...card.questions.flatMap((q) => [q, ...q.answers]),
  ];
  const names = new Set(
    onceEach(
      items.flatMap((i) => [i.author, ...(i.to ?? [])]),
      null,
      aliases,
    ),
  );
  return (name) => names.has(currentName(name, { aliases }));
}

/**
 * Whether anything on `card` (the card itself, a comment, a question or a
 * reply) is still waiting on a recipient's receipt.
 */
export function cardUnreceived(
  card: AnyCard,
  aliases: Aliases = NO_ALIASES,
): boolean {
  const items: Sent[] = [
    // A run's step card is made by its run and sent to no one.
    ...(isBoardCard(card) ? [card] : []),
    ...card.comments,
    ...card.questions.flatMap((q) => [q, ...q.answers]),
  ];
  return items.some((item) => unreceived(item, aliases));
}
