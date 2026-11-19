/**
 * Who a box's text goes to, kept on the device beside the text itself
 * (`fieldDraft.ts`) until it is sent. A kept text goes to whom the person
 * picked, never quietly back to the defaults: not after a relaunch, not after
 * the board is drawn afresh, as moving it between a sidebar and the main area
 * can.
 */

import {
  fieldDraftKey,
  readFieldDraft,
  warnNotKept,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import { keepOrHold, type PickKind, useKeptPick } from "./keptPick";

/** Where a comment's recipients are kept, by its card. */
export function commentToKey(cardId: string): string {
  return fieldDraftKey("board-comment-to", cardId);
}

/** Where a reply's recipients are kept, by its card and question. */
export function answerToKey(cardId: string, questionId: string): string {
  return fieldDraftKey("board-answer-to", cardId, questionId);
}

/**
 * A kept pick on a card's box: the names, and the newest recipients change
 * the card had when they were picked (`null` for none). A change after it
 * is one the person never saw, so a name it took off the card does not come
 * back from the kept list (DL-694 item 1); one before it they picked past.
 */
export interface KeptRecipients {
  names: string[];
  seen: string | null;
}

function isNames(names: unknown): names is string[] {
  return Array.isArray(names) && names.every((n) => typeof n === "string");
}

/**
 * The pick kept under `key`, or `null` when none is: nothing was picked, or
 * what is kept is not one this code writes. A bare list, as a build that kept
 * no `seen` wrote it, holds every change on the card as unseen.
 */
export function readKept(key: string): KeptRecipients | null {
  return parseKept(readFieldDraft(key));
}

function parseKept(text: string): KeptRecipients | null {
  try {
    // Nothing kept is "", which JSON.parse refuses as it refuses any text
    // this code never writes.
    const value: unknown = JSON.parse(text);
    if (isNames(value)) return { names: value, seen: null };
    const { names, seen } = (value ?? {}) as Record<string, unknown>;
    if (!isNames(names)) return null;
    return { names, seen: typeof seen === "string" ? seen : null };
  } catch {
    return null;
  }
}

/** The names kept under `key`, or `null` when none are. */
export function readKeptRecipients(key: string): string[] | null {
  return readKept(key)?.names ?? null;
}

/**
 * Keeps `names` under `key`; `null` keeps nothing, as once the text is sent.
 * An empty list is kept: the person took everyone off, and Send waits.
 * `seen` is the newest recipients change on the card as they picked; a box
 * on no card leaves it out.
 */
export function keepRecipients(
  key: string,
  names: readonly string[] | null,
  seen: string | null = null,
): void {
  try {
    writeFieldDraft(key, names === null ? "" : JSON.stringify({ names, seen }));
  } catch (e) {
    warnNotKept(e);
  }
}

/** A pick of whom a box goes to: a newer one replaces the one kept before. */
const KEPT_TO: PickKind<KeptRecipients> = {
  parse: parseKept,
  text: (to) =>
    to === null ? "" : JSON.stringify({ names: to.names, seen: to.seen }),
  over: (_kept, held) => held,
};

/**
 * Keeps `kept` under `key` as `keepRecipients` does, or holds it until its
 * box can take it (`keepOrHold`); `typed: false` is the page's.
 */
export function keepTo(
  key: string,
  kept: KeptRecipients | null,
  typed: boolean,
): void {
  keepOrHold(key, KEPT_TO, kept, typed);
}

/**
 * The pick kept under `key`, its setter and `sent`, as `useKeptPick` gives
 * them: `undefined` while the box is shut and nothing was picked here, when
 * the caller shows its default and keeps none.
 */
export function useKeptTo(key: string) {
  return useKeptPick(key, KEPT_TO);
}
