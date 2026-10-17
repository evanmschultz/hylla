/**
 * What a card, comment, question, reply or move says about itself on
 * request: who wrote it, exactly when, its id, and, when it named
 * recipients, whom and how far it got with each. Plain rows, so each can be read and copied on its own.
 * Pure, so every rule is tested without a screen.
 */

import type { KanbanEntryKind, KanbanReceipt } from "@/lib/hylla/types";
import { plainWords } from "@/modules/markdown/plainWords";
import {
  type Aliases,
  DELIVERY_WORDS,
  deliveryOf,
  receiptAt,
  sentTo,
} from "./recipients";

/** What an item carries that its details show. */
export interface Detailed {
  id: string;
  author: string;
  sent_at?: string | null;
  to?: string[];
  receipts?: KanbanReceipt[];
}

/**
 * One line of the details: what it is, the value as plain text, and whether
 * it has its own Copy button. Every value selects as text; the button is for
 * the values a person pastes elsewhere, without a mouse.
 */
export interface DetailRow {
  label: string;
  value: string;
  copy: boolean;
}

/**
 * A recorded time in full, to the second, in the reader's own zone. A time
 * that does not parse is shown as recorded rather than guessed at.
 */
export function exactTime(at: string): string {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return at;
  return date.toLocaleString(undefined, {
    dateStyle: "full",
    timeStyle: "long",
  });
}

/** How far `item` has got with `name`, with the time of each step. */
function deliveryWords(item: Detailed, name: string, aliases: Aliases): string {
  const state = deliveryOf(item, name, aliases);
  if (state === "pending") return DELIVERY_WORDS.pending;
  const delivered = receiptAt(item, name, "delivered", aliases);
  const received = receiptAt(item, name, "received", aliases);
  return [
    state === "received" ? "Received" : DELIVERY_WORDS.delivered,
    ...(delivered === null ? [] : [`delivered ${exactTime(delivered)}`]),
    ...(received === null ? [] : [`received ${exactTime(received)}`]),
  ].join(" · ");
}

/**
 * The rows an item's details show, in reading order. An older name it was
 * sent to is said by the current name it means (`aliases`).
 */
export function detailRows(item: Detailed, aliases: Aliases = {}): DetailRow[] {
  const to = sentTo(item, aliases);
  return [
    { label: "Written by", value: item.author, copy: true },
    {
      label: "Written at",
      value: item.sent_at == null ? "Time not kept" : exactTime(item.sent_at),
      copy: false,
    },
    ...(item.sent_at == null
      ? []
      : [{ label: "Exact time (UTC)", value: item.sent_at, copy: true }]),
    { label: "ID", value: item.id, copy: true },
    // An item that names no recipient may still have reached someone through
    // the board tool, which this screen cannot see. So nothing is claimed, as
    // the delivery line under the entry claims nothing.
    ...(to.length === 0
      ? []
      : [{ label: "Sent to", value: to.join(", "), copy: true }]),
    ...to.map((name) => ({
      label: `Delivery to ${name}`,
      value: deliveryWords(item, name, aliases),
      copy: false,
    })),
  ];
}

/** What an item is, in the words its details are named by. */
const KIND_WORDS: Readonly<Record<KanbanEntryKind | "card", string>> = {
  card: "card",
  comment: "comment",
  escalation: "escalation",
  board_change: "board change",
  outcome: "outcome",
  answer: "reply",
  question: "question",
};

/** A recorded time short enough for a button's name, still to the second. */
function nameTime(at: string): string {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return at;
  return date.toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "medium",
  });
}

/** How many of an item's first words its name carries. */
const GIST_WORDS = 6;

/** An item's first words as plain text on one line, or "" when it has none. */
function gist(text: string): string {
  const words = plainWords(text)
    .split(" ")
    .filter((w) => w.length > 0);
  const said = words.slice(0, GIST_WORDS).join(" ");
  return words.length > GIST_WORDS ? `${said}…` : said;
}

/**
 * "comment by planner: Built the first part": what an item is, who wrote it,
 * and its first words, or, with no words, when it was written. A thread
 * holds many entries by one writer, often sent in the same second, and a
 * screen reader's list of buttons tells them apart only by their names. A
 * card or question is known by its title. A board change that moved the card
 * is a move. `fallback` names an item whose desktop sent no kind.
 */
export function detailsWhat(
  item: {
    kind?: KanbanEntryKind | "card";
    change?: { action: string } | null;
    author: string;
    sent_at?: string | null;
    title?: string | null;
    body?: string;
  },
  fallback = "comment",
): string {
  const kind =
    item.kind === "board_change" && item.change?.action === "moved"
      ? "move"
      : item.kind === undefined
        ? fallback
        : KIND_WORDS[item.kind];
  const words = gist(item.title ?? item.body ?? "");
  const tail =
    words !== ""
      ? `: ${words}`
      : item.sent_at == null
        ? ""
        : `, ${nameTime(item.sent_at)}`;
  return `${kind} by ${item.author}${tail}`;
}
