import {
  fieldDraftKey,
  fieldPlace,
  readPart,
  writeParts,
} from "@/lib/fieldDraft";

/**
 * A card's title-and-text edit, kept on this device as it is typed, in the
 * recovery store with every other draft (`fieldDraft.ts`). Each card has one
 * box: its title, its text, and the card as the person began from it, kept
 * in one change so they never part. A pairing's end deletes it with the rest.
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
 * Keeps `edit` in one change of the card's box; `null` deletes the box.
 *
 * @throws when the box is paused or no store is installed (`writeParts`).
 */
export function keepCardEdit(cardId: string, edit: KeptEdit | null): void {
  writeParts(fieldPlace(cardEditKey(cardId)).box, [
    ["title", edit?.title ?? ""],
    ["body", edit?.body ?? ""],
    ["begun", edit === null ? "" : JSON.stringify(edit.begun)],
  ]);
}
