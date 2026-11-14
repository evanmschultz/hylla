import { type DeviceDrafts, pausedWhy } from "@/lib/deviceDrafts";
import {
  fieldDraftKey,
  fieldPlace,
  installedDeviceDrafts,
  readPart,
  warnNotKept,
  writeParts,
} from "@/lib/fieldDraft";
import { onPairingEnd } from "@/lib/remote/linkStatus";

/**
 * A card's title-and-text edit, kept on this device as it is typed, in the
 * recovery store with every other draft (`fieldDraft.ts`). Each card has one
 * box: its title, its text, and the card as the person began from it, kept
 * in one change so they never part. A pairing's end deletes it with the rest.
 *
 * Words typed while the box is paused (the store still opening, or not
 * opened) are held in this page's memory, per card, apart from any dialog:
 * the dialog or the card may close before the store answers. They go into
 * the box once, as soon as it can take them, and are read before the box.
 * Cancel, a typed edit that matches the card, and a pairing's end drop them.
 */

/** The card as the person began from it: a save is checked against it. */
export interface Begun {
  version: string;
  title: string;
  body: string;
}

export interface KeptEdit {
  title: string;
  body: string;
  begun: Begun;
}

type Part = "title" | "body" | "begun";

/** The key of one part of a card's kept edit. */
export function cardEditKey(cardId: string, part: Part = "title"): string {
  return fieldDraftKey("board-card-edit", cardId, part);
}

function read(cardId: string, part: Part): string {
  return readPart(fieldPlace(cardEditKey(cardId, part)));
}

/**
 * The card's kept edit, or `null` when none is kept, or the store is still
 * opening or did not open.
 */
export function readCardEdit(cardId: string): KeptEdit | null {
  const held = heldFor(cardId);
  if (held !== null) return held;
  const title = read(cardId, "title");
  const body = read(cardId, "body");
  const begun = read(cardId, "begun");
  if (title === "" && body === "" && begun === "") return null;
  return { title, body, begun: begunOf(begun) };
}

/**
 * The card the edit was typed over. One that cannot be read names no
 * version, so the page treats the card as changed since and says so before
 * any save puts the words over it.
 */
function begunOf(text: string): Begun {
  try {
    const v: unknown = JSON.parse(text);
    if (typeof v === "object" && v !== null) {
      const { version, title, body } = v as Record<string, unknown>;
      if (
        typeof version === "string" &&
        typeof title === "string" &&
        typeof body === "string"
      ) {
        return { version, title, body };
      }
    }
  } catch {
    // Read as unknown below.
  }
  return { version: "", title: "", body: "" };
}

/**
 * Keeps `edit` in one change of the card's box; `null` deletes the box. A
 * box that cannot take it now holds `edit` in memory until it can; `null`
 * drops what is held.
 *
 * @throws when the box is paused or no store is installed (`writeParts`), so
 *   the caller can say the words are not kept yet.
 */
export function keepCardEdit(cardId: string, edit: KeptEdit | null): void {
  try {
    write(cardId, edit);
  } catch (e) {
    if (edit === null) drop(cardId);
    else hold(cardId, edit);
    throw e;
  }
  drop(cardId);
}

/**
 * Whether the words typed for the card are kept on this device: not held
 * in memory only, and not refused by the store.
 */
export function cardEditKept(cardId: string): boolean {
  if (heldFor(cardId) !== null) return false;
  const drafts = installedDeviceDrafts();
  if (drafts === null) return false;
  const state = drafts.state(fieldPlace(cardEditKey(cardId)).box);
  return state.kind !== "not-kept" && pausedWhy(state) === null;
}

function write(cardId: string, edit: KeptEdit | null): void {
  writeParts(fieldPlace(cardEditKey(cardId)).box, [
    ["title", edit?.title ?? ""],
    ["body", edit?.body ?? ""],
    ["begun", edit === null ? "" : JSON.stringify(edit.begun)],
  ]);
}

interface Held {
  edit: KeptEdit;
  /** The store that could not take it; another store never gets it. */
  drafts: DeviceDrafts | null;
  stop: () => void;
}

/** Words typed while their box was paused, by card. */
const held = new Map<string, Held>();

function heldFor(cardId: string): KeptEdit | null {
  const h = held.get(cardId);
  if (h === undefined) return null;
  if (h.drafts !== installedDeviceDrafts()) {
    drop(cardId);
    return null;
  }
  return h.edit;
}

function hold(cardId: string, edit: KeptEdit): void {
  const was = held.get(cardId);
  const drafts = installedDeviceDrafts();
  if (was !== undefined && was.drafts === drafts) {
    was.edit = edit;
    return;
  }
  was?.stop();
  const stop =
    drafts?.subscribe(fieldPlace(cardEditKey(cardId)).box, () =>
      flush(cardId),
    ) ?? (() => {});
  held.set(cardId, { edit, drafts, stop });
}

function drop(cardId: string): void {
  held.get(cardId)?.stop();
  held.delete(cardId);
}

/** Writes the held words once their box can take them. */
function flush(cardId: string): void {
  const h = held.get(cardId);
  if (h === undefined) return;
  if (h.drafts !== installedDeviceDrafts()) {
    drop(cardId);
    return;
  }
  if (h.drafts === null) return;
  if (pausedWhy(h.drafts.state(fieldPlace(cardEditKey(cardId)).box)) !== null)
    return;
  // Taken out first: the store tells its subscribers of the write before it
  // returns, and none of them may write the words a second time.
  held.delete(cardId);
  try {
    write(cardId, h.edit);
  } catch (e) {
    held.set(cardId, h);
    warnNotKept(e);
    return;
  }
  h.stop();
}

// Signed out: what was typed is the old pairing's, and goes with it.
onPairingEnd(() => {
  for (const cardId of [...held.keys()]) drop(cardId);
});
