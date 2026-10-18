/**
 * A file a board card links opens where every file opens (DL-456), read by
 * the card's attachment id, so the phone, which has no path to it, shows it
 * too.
 *
 * A card's file reached by turning from another of the card's files takes
 * that file's place on the way back (DL-662): back from any of them is the
 * card, and every file turned to stays open, as back never closes a file.
 */

import { type LinkedFile, linkFile } from "@/modules/editor/lib/linkedFiles";

export interface CardFileOpener {
  /** Opens `path` as an explicit open does, kept open. */
  open: (path: string) => void;
  /** The tab trail's `inPlace`. */
  inPlace: (target: (id: number) => boolean) => void;
  /** The file tab `id` shows, if it shows one. */
  pathOf: (id: number) => string | undefined;
}

export function openCardFile(
  path: string,
  linked: LinkedFile,
  { open, inPlace, pathOf }: CardFileOpener,
): void {
  if (linked.card?.turned === true) inPlace((id) => pathOf(id) === path);
  linkFile(path, linked);
  open(path);
}
