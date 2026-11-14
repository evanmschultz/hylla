/**
 * Marking up a file from a card on the phone (DL-577, DL-585): the phone's
 * own commands (`mobile/src-tauri/src/markup.rs`). The file is kept on the
 * phone, opened full screen straight into drawing with Apple's PencilKit
 * tools (DL-664), and every marked copy the screen saves stays on the phone until it is sent or
 * the person discards it, across a kill and a relaunch.
 */

import type { KanbanAttachment } from "@/lib/hylla";
import { asciiJson } from "@/lib/hylla/client";
import { invoke } from "@tauri-apps/api/core";

/** One marked copy kept on the phone. */
export interface PhoneMarkupCopy {
  /** Its file name, as Apple's viewer saved it: `<name>-markup.<ext>`. */
  name: string;
  size: number;
}

/** A file from a card being marked up, with every copy saved of it so far. */
export interface PhoneMarkup {
  id: string;
  card_id: string;
  attachment_id: string;
  file_name: string;
  media_type: string;
  /**
   * The desktop folder the file is in. It names the project a copy is saved
   * for; the copy goes where that project keeps new files, not beside it.
   */
  folder: string;
  copies: PhoneMarkupCopy[];
}

/** The header `markup_stage` reads where the file came from. */
const MARKUP_HEADER = "hylla-markup";

/**
 * The kinds Apple's viewer was seen to mark up inside the app on iPhone
 * (DL-585 probes): PNG, JPEG, HEIC and PDF. Any other file opens as before.
 */
const MARKS_UP: ReadonlySet<string> = new Set([
  "image/png",
  "image/jpeg",
  "image/heic",
  "image/heif",
  "application/pdf",
]);

export function canMarkUp(mediaType: string): boolean {
  return MARKS_UP.has(mediaType.toLowerCase());
}

/** A copy's media type, from the name the viewer gave it. */
export function copyMediaType(name: string): string {
  const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  const known: Record<string, string> = {
    png: "image/png",
    jpeg: "image/jpeg",
    jpg: "image/jpeg",
    heic: "image/heic",
    heif: "image/heif",
    pdf: "application/pdf",
  };
  return known[ext] ?? "application/octet-stream";
}

function isMarkup(value: unknown): value is PhoneMarkup {
  const m = value as PhoneMarkup | null;
  return (
    typeof m?.id === "string" &&
    typeof m.card_id === "string" &&
    typeof m.attachment_id === "string" &&
    typeof m.file_name === "string" &&
    typeof m.media_type === "string" &&
    typeof m.folder === "string" &&
    Array.isArray(m.copies) &&
    m.copies.every(
      (c) => typeof c?.name === "string" && typeof c.size === "number",
    )
  );
}

function markupOf(command: string, value: unknown): PhoneMarkup {
  if (!isMarkup(value)) {
    throw new Error(
      `${command} answered ${JSON.stringify(value)}, not a markup`,
    );
  }
  return value;
}

/** Keeps `bytes`, the file `a` on card `cardId`, on the phone under `id`. */
export async function stageMarkup(
  id: string,
  cardId: string,
  a: KanbanAttachment,
  bytes: ArrayBuffer,
): Promise<PhoneMarkup> {
  const head = {
    id,
    card_id: cardId,
    attachment_id: a.attachment_id,
    file_name: a.file_name,
    media_type: a.media_type,
    folder: a.folder ?? "",
  };
  return markupOf(
    "markup_stage",
    await invoke("markup_stage", new Uint8Array(bytes), {
      headers: { [MARKUP_HEADER]: asciiJson(head) },
    }),
  );
}

/**
 * Opens markup `id` in Apple's viewer and answers once the person closes it,
 * with every copy saved so far. No deadline: marking up takes as long as the
 * person takes.
 */
export async function openMarkup(id: string): Promise<PhoneMarkup> {
  return markupOf("markup_open", await invoke("markup_open", { id }));
}

/** Every markup with a copy not yet sent, oldest first. */
export async function pendingMarkups(): Promise<PhoneMarkup[]> {
  const list = await invoke<unknown>("markup_pending");
  if (!Array.isArray(list)) {
    throw new Error(`markup_pending answered ${JSON.stringify(list)}`);
  }
  return list.map((m) => markupOf("markup_pending", m));
}

/** One kept copy's bytes, typed by its name. */
export async function readCopy(id: string, name: string): Promise<Blob> {
  const bytes = await invoke<ArrayBuffer>("markup_read", { id, name });
  return new Blob([bytes], { type: copyMediaType(name) });
}

/** Forgets markup `id` on the phone: sent, or discarded. */
export async function discardMarkup(id: string): Promise<void> {
  await invoke("markup_discard", { id });
}

/**
 * Deletes every markup the phone keeps: each file from a card and every copy
 * marked on it. The listing itself removes a markup with no copy. Answers why
 * each one that stays was not deleted, empty when none stays.
 */
export async function forgetPhoneMarkups(): Promise<string[]> {
  let kept: PhoneMarkup[];
  try {
    kept = await pendingMarkups();
  } catch (e) {
    return [`The files could not be listed: ${messageOf(e)}`];
  }
  const left: string[] = [];
  for (const m of kept) {
    try {
      await discardMarkup(m.id);
    } catch (e) {
      left.push(`${m.file_name}: ${messageOf(e)}`);
    }
  }
  return left;
}

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}
