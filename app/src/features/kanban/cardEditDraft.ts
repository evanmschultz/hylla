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
 * Cancel, or a typed edit that matches the card, holds a delete instead, so
 * an edit kept from an earlier session does not come back once the store
 * opens. Until the store answers that write or delete, this page watches
 * it, so a refusal is said even with no editor open; the refused words stay
 * in the box's memory, where the editor reads them. A pairing's end, or
 * another store installed, drops what is held, never carrying it across.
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
  // Thrown away while the box was paused: an older edit there is going.
  if (deleteOwed(cardId)) return null;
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
 * box that cannot take it now holds `edit`, or the delete, in memory until
 * it can.
 *
 * @throws when the box is paused or no store is installed (`writeParts`), so
 *   the caller can say the words are not kept yet.
 */
export function keepCardEdit(cardId: string, edit: KeptEdit | null): void {
  try {
    write(cardId, edit);
  } catch (e) {
    pend(cardId, edit === null ? { kind: "delete" } : { kind: "held", edit });
    throw e;
  }
  pend(cardId, { kind: "watch" });
}

/**
 * Where the words typed for the card stand with this device: `kept` once
 * the store answered they are on disk, `saving` while that write is on its
 * way, else `not-kept` (held in memory, refused, or no store).
 */
export function cardEditKeeping(
  cardId: string,
): "kept" | "saving" | "not-kept" {
  if (heldFor(cardId) !== null) return "not-kept";
  const drafts = installedDeviceDrafts();
  if (drafts === null) return "not-kept";
  const kind = drafts.state(boxOf(cardId)).kind;
  return kind === "kept" || kind === "saving" ? kind : "not-kept";
}

function boxOf(cardId: string): string {
  return fieldPlace(cardEditKey(cardId)).box;
}

function write(cardId: string, edit: KeptEdit | null): void {
  writeParts(boxOf(cardId), [
    ["title", edit?.title ?? ""],
    ["body", edit?.body ?? ""],
    ["begun", edit === null ? "" : JSON.stringify(edit.begun)],
  ]);
}

/**
 * What this page still owes a card's box: words or a delete the box could
 * not take yet, or a write on its way, watched until the store answers it.
 */
type Owed =
  | { kind: "held"; edit: KeptEdit }
  | { kind: "delete" }
  | { kind: "watch" };

interface Pending {
  owed: Owed;
  /** The store it is owed to; another store never gets it. */
  drafts: DeviceDrafts | null;
  stop: () => void;
}

const pending = new Map<string, Pending>();
/** Cards whose refused write is said, until a write of theirs is kept. */
const said = new Set<string>();

function heldFor(cardId: string): KeptEdit | null {
  const p = pending.get(cardId);
  if (p === undefined) return null;
  if (p.drafts !== installedDeviceDrafts()) {
    drop(cardId);
    return null;
  }
  return p.owed.kind === "held" ? p.owed.edit : null;
}

/** Whether a delete is owed: the card's kept edit reads as none. */
function deleteOwed(cardId: string): boolean {
  heldFor(cardId);
  return pending.get(cardId)?.owed.kind === "delete";
}

function pend(cardId: string, owed: Owed): void {
  const drafts = installedDeviceDrafts();
  if (drafts === null) {
    // Every page installs its store before it renders anything (`main.tsx`,
    // `features/kanban/main.tsx`, `mobile/main.tsx`), and installs only one.
    // A page with no store (the demo) never gets one, so words typed there
    // are held for this page only, and a delete has nothing to delete.
    drop(cardId);
    if (owed.kind === "held") pending.set(cardId, { owed, drafts, stop() {} });
    return;
  }
  const was = pending.get(cardId);
  if (was !== undefined && was.drafts === drafts) {
    was.owed = owed;
    return;
  }
  was?.stop();
  const stop = drafts.subscribe(boxOf(cardId), () => settle(cardId));
  pending.set(cardId, { owed, drafts, stop });
}

function drop(cardId: string): void {
  pending.get(cardId)?.stop();
  pending.delete(cardId);
}

/**
 * Pays what is owed once the box can take it, and watches the write until
 * the store answers: a refusal is said once, here, so it is said even when
 * no editor is open.
 */
function settle(cardId: string): void {
  const p = pending.get(cardId);
  if (p === undefined) return;
  const drafts = p.drafts;
  if (drafts === null) return;
  if (drafts !== installedDeviceDrafts()) {
    drop(cardId);
    return;
  }
  const box = boxOf(cardId);
  const state = drafts.state(box);
  if (p.owed.kind === "watch") {
    if (state.kind === "saving") return;
    drop(cardId);
    if (state.kind === "kept" || state.kind === "empty") said.delete(cardId);
    else if (state.kind === "not-kept" || state.kind === "unreadable")
      sayOnce(cardId, new Error(state.why));
    return;
  }
  if (pausedWhy(state) !== null) return;
  const owed = p.owed;
  // Watched first: the store tells its subscribers of the write before it
  // returns, and none of them may write it a second time.
  p.owed = { kind: "watch" };
  if (owed.kind === "delete" && drafts.read(box) === undefined) {
    drop(cardId);
    return;
  }
  try {
    write(cardId, owed.kind === "held" ? owed.edit : null);
  } catch (e) {
    p.owed = owed;
    sayOnce(cardId, e);
  }
}

function sayOnce(cardId: string, e: unknown): void {
  if (said.has(cardId)) return;
  said.add(cardId);
  warnNotKept(e);
}

// Signed out: what was typed is the old pairing's, and goes with it.
onPairingEnd(() => {
  for (const cardId of [...pending.keys()]) drop(cardId);
  said.clear();
});
