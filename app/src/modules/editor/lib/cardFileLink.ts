/**
 * A card's file brought back by a relaunch, read by the attachment id it was
 * read by before. Its card is not open again, so it carries none; the file
 * shows with its name and a way back, never "this device can't show it" for
 * a file it can (DL-456).
 */

import {
  createHyllaClient,
  type HyllaClient,
  type KanbanAttachment,
} from "@/lib/hylla";
import { linkFile } from "./linkedFiles";

let client: HyllaClient | null = null;

/** The saved attachment as one, or `null` where it is not one. */
export function savedAttachment(v: unknown): KanbanAttachment | null {
  if (typeof v !== "object" || v === null) return null;
  const a = v as Record<string, unknown>;
  return typeof a.attachment_id === "string" &&
    typeof a.file_name === "string" &&
    typeof a.media_type === "string" &&
    typeof a.size === "number" &&
    Number.isFinite(a.size) &&
    a.size >= 0
    ? (v as KanbanAttachment)
    : null;
}

/**
 * Links the file at `path` to be read by `a`'s id, as its card read it, and
 * names that card when it is known, so the card can be opened under it.
 */
export function relinkCardFile(
  path: string,
  a: KanbanAttachment,
  cardId?: string,
): void {
  linkFile(path, {
    mediaType: a.media_type,
    read: () => {
      client ??= createHyllaClient();
      return client.attachmentRead(a.attachment_id, a.size);
    },
    attachment: a,
    ...(cardId !== undefined && { cardId }),
  });
}
