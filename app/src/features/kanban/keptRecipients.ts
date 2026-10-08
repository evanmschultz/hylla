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

/** Where a comment's recipients are kept, by its card. */
export function commentToKey(cardId: string): string {
  return fieldDraftKey("board-comment-to", cardId);
}

/** Where a reply's recipients are kept, by its card and question. */
export function answerToKey(cardId: string, questionId: string): string {
  return fieldDraftKey("board-answer-to", cardId, questionId);
}

/**
 * The names kept under `key`, or `null` when none are: nothing was picked, or
 * what is kept is not a list of names, which this code never writes.
 */
export function readKeptRecipients(key: string): string[] | null {
  const kept = readFieldDraft(key);
  if (kept === "") return null;
  try {
    const names: unknown = JSON.parse(kept);
    return Array.isArray(names) && names.every((n) => typeof n === "string")
      ? names
      : null;
  } catch {
    return null;
  }
}

/**
 * Keeps `names` under `key`; `null` keeps nothing, as once the text is sent.
 * An empty list is kept: the person took everyone off, and Send waits.
 */
export function keepRecipients(
  key: string,
  names: readonly string[] | null,
): void {
  try {
    writeFieldDraft(key, names === null ? "" : JSON.stringify(names));
  } catch (e) {
    warnNotKept(e);
  }
}
