/**
 * Who what the person writes goes to, and how far it has got with
 * each of them. Pure, so every rule is tested without a
 * screen.
 *
 * Names come from the desktop's board read: the declared default
 * recipients, the board's participants and the person. Where the read says
 * who is offered, its participants are the only say: a declared default they
 * do not hold is neither offered nor started with. Where the read does not
 * say, the defaults alone. None is written here, so nothing about who an
 * agent is lives in the screen's code.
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
 * Who the board knows, from its read: the declared
 * defaults, everyone the person may address on any card, and the older names
 * that still lead to someone.
 */
export interface BoardNames {
  defaults: readonly string[];
  participants: readonly string[];
  aliases: Aliases;
}

/**
 * Whether the board read says who is offered. The core's `participants`
 * always holds the person, so an empty list is a desktop that does not say,
 * and the app then leaves no name out on its own.
 */
function offeredKnown(names: BoardNames): boolean {
  return names.participants.length > 0;
}

/**
 * Whether `name`, by its current name, is one the board offers: one its
 * participants hold. Being a declared default does not offer a name, since
 * the core leaves out of the participants a default proven ended. Every name
 * is offered where the read does not say.
 */
function isOffered(names: BoardNames, name: string): boolean {
  if (!offeredKnown(names)) return true;
  const current = currentName(name, names);
  return names.participants.some((n) => currentName(n, names) === current);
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
    // The project can own a card, but it has no session to receive a message.
    if (current.trim() === "" || current === "system") continue;
    if (current !== me && !out.includes(current)) out.push(current);
  }
  return out;
}

/**
 * Whether `card`'s history is here to read. A card listed without its thread
 * carries none, which says nothing about what changed on it.
 */
export function historyHeld(card: AnyCard): boolean {
  return card.thread_held !== false;
}

/**
 * The id of the newest recipients change on `card`, or `null` for none or
 * for a card whose history is not here yet.
 */
export function lastRecipientsChange(
  card: AnyCard | null | undefined,
): string | null {
  if (card === null || card === undefined) return null;
  let last: string | null = null;
  for (const entry of card.history ?? []) {
    if (entry.change?.action === "recipients") last = entry.id;
  }
  return last;
}

/**
 * The defaults taken off `card`, by current name: each a recipients change in
 * its history removed and that it does not go to now. The card's own list
 * wins for it, so its later items start without them. With
 * `after`, only changes later than that entry count; one the card no longer
 * holds counts them all. `null` while the card's history is not here: no one
 * can be said to be on or off it yet.
 */
function takenOff(
  card: AnyCard | null | undefined,
  aliases: Aliases,
  after: string | null = null,
): Set<string> | null {
  const off = new Set<string>();
  if (card === null || card === undefined) return off;
  if (!historyHeld(card)) return null;
  // A run's step card is sent to no one, so has no list of its own.
  const own = "to" in card ? (card.to ?? []) : [];
  const now = new Set(onceEach(own, null, aliases));
  const history = card.history ?? [];
  // No `after`, or one the card no longer holds, finds no entry: from the
  // first.
  const from = history.findIndex((e) => e.id === after) + 1;
  for (const entry of history.slice(from)) {
    if (entry.change?.action !== "recipients") continue;
    const removed: unknown = entry.change.removed;
    if (!Array.isArray(removed)) continue;
    for (const name of removed) {
      if (typeof name !== "string") continue;
      const current = currentName(name, { aliases });
      if (!now.has(current)) off.add(current);
    }
  }
  return off;
}

/**
 * `names.defaults` the board offers, less any taken off `card`; `null`
 * while its history is not here. A default the participants do not hold is
 * left out; every default stays where the read does not say who is offered.
 */
function defaultsFor(
  names: BoardNames,
  card: AnyCard | null | undefined,
): string[] | null {
  const off = takenOff(card, names.aliases);
  if (off === null) return null;
  return names.defaults.filter(
    (name) => !off.has(currentName(name, names)) && isOffered(names, name),
  );
}

/**
 * Who a new card or comment goes to when the person picks no one else: the
 * declared default recipients the board offers, less any taken off `card`,
 * the card it is written on. Every other card still has them. `null` for a
 * card whose history is not here yet: who is off it is not known.
 */
export function defaultRecipients(
  names: BoardNames,
  person: string | null,
): string[];
export function defaultRecipients(
  names: BoardNames,
  person: string | null,
  card: AnyCard | null | undefined,
): string[] | null;
export function defaultRecipients(
  names: BoardNames,
  person: string | null,
  card?: AnyCard | null,
): string[] | null {
  const defaults = defaultsFor(names, card);
  return defaults === null ? null : onceEach(defaults, person, names.aliases);
}

/**
 * Who is involved in `card`, for a comment the reader writes on it: the
 * card's own recipients now, by current names, never the board's defaults and
 * never the reader. A name taken off the card is not on it, so it stays off.
 * Where that leaves no one, the card's author, whom the reader can untick; on
 * the reader's own card, no one (card 98ade94c item 4).
 */
export function cardRecipients(
  card: AnyCard,
  person: string | null,
  aliases: Aliases,
): string[] {
  const own = "to" in card ? (card.to ?? []) : [];
  const named = onceEach(own, person, aliases);
  return named.length > 0 ? named : onceEach([card.author], person, aliases);
}

/**
 * Who a comment on `card` starts addressed to. On a board card, whoever is
 * involved in it (`cardRecipients`) and no default beside them; on the
 * reader's own card that names no one, no one, and the reader picks. Where
 * the card names no one but the reader and the board no longer offers its
 * author, because its agent has ended, the declared defaults the board
 * offers instead, so the comment still reaches someone the board holds. The
 * card's own recipients are its data and start as they are, held or not. A
 * run's step card is sent to no one and has no list of its own, so a comment
 * on it, or with no card, starts from the declared defaults the board
 * offers, less any taken off the card. `null` where the defaults are needed
 * and the card's history is not here yet.
 */
export function commentStartRecipients(
  card: AnyCard | null | undefined,
  names: BoardNames,
  person: string | null,
): string[] | null {
  if (
    card === null ||
    card === undefined ||
    commentStartsFromDefaults(card, names, person)
  )
    return defaultRecipients(names, person, card);
  return cardRecipients(card, person, names.aliases);
}

/**
 * Whether a comment on `card` starts from the declared defaults, as
 * `commentStartRecipients` says: on a run's step card, with no card, or on
 * a board card that names no one but the reader whose author the board no
 * longer offers. Only then is a comment no one picked for the same as one
 * that names no one, which the core sends to the defaults.
 */
export function commentStartsFromDefaults(
  card: AnyCard | null | undefined,
  names: BoardNames,
  person: string | null,
): boolean {
  if (card === null || card === undefined || !isBoardCard(card)) return true;
  const involved = cardRecipients(card, person, names.aliases);
  const own = onceEach(card.to ?? [], person, names.aliases);
  return (
    own.length === 0 &&
    involved.length > 0 &&
    !involved.every((n) => isOffered(names, n))
  );
}

/**
 * A pick kept on `card`'s box, by current names, once each, less any name a
 * recipients change the person had not seen took off the card. A name they
 * ticked back after the change stays: that tick is theirs.
 * `null` while the card's history is not here.
 */
export function keptOnCard(
  kept: { names: readonly string[]; seen: string | null },
  names: { aliases: Aliases },
  card: AnyCard | null | undefined,
): string[] | null {
  const off = takenOff(card, names.aliases, kept.seen);
  if (off === null) return null;
  return onceEach(kept.names, null, names.aliases).filter((n) => !off.has(n));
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
 * Who a reply to a question starts addressed to: whoever asked, and no one
 * else. The declared default recipients the board offers, less any the card
 * took off, where the person asked it themselves, or where the board no
 * longer offers the asker because its agent has ended: the reply still
 * reaches someone the board holds. `null` where the defaults are needed
 * and the card's history is not here yet.
 */
export function replyRecipients(
  asker: string,
  names: BoardNames,
  person: string | null,
): string[];
export function replyRecipients(
  asker: string,
  names: BoardNames,
  person: string | null,
  card: AnyCard | null | undefined,
): string[] | null;
export function replyRecipients(
  asker: string,
  names: BoardNames,
  person: string | null,
  card?: AnyCard | null,
): string[] | null {
  const involved = onceEach([asker], person, names.aliases);
  return involved.length > 0 && involved.every((n) => isOffered(names, n))
    ? involved
    : defaultRecipients(names, person, card);
}

/**
 * Everyone the person may pick, the one list every picker shows (new card,
 * comment, reply, question): the board's participants, who are each session
 * whose lock is held now, the person, and each default not proven ended. The
 * core decides who those are. Each declared default the participants hold
 * comes first, in the declared order, then the other participants, each once.
 * A writer on this card is offered only as one of them, so an ended agent's
 * name is hidden; a name already picked stays shown where it is picked.
 * Where the read does not say who is offered, the defaults alone.
 */
export function recipientChoices(
  names: BoardNames,
  person: string | null,
): string[] {
  return onceEach(
    [
      ...names.defaults.filter((name) => isOffered(names, name)),
      ...names.participants,
    ],
    person,
    names.aliases,
  );
}

/** Respond: exactly the entry's author. */
export function respondTo(
  author: string,
  names: { aliases: Aliases },
): string[] {
  return [currentName(author, names)];
}

/**
 * Respond all: everyone who has written on the card but the person, and no
 * one else.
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
 * Whether `name` is on `card` (C5.1): its maker, anyone who wrote on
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
