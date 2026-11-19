/**
 * What the core told the sender of a write about the names it reached that
 * nobody holds now. The note is the core's own text: the screen only puts the
 * names in front of it, so the words stay one rule in one place.
 */

import type { NotHeld } from "@/lib/hylla";
import { namesInWords } from "./recipientWords";

/**
 * The names, then the core's note; the note alone when the core names no
 * one, as when it could not check. `null` when it told nothing.
 */
export function notHeldWords(told: NotHeld | undefined): string | null {
  if (told === undefined) return null;
  return told.names.length === 0
    ? told.note
    : `${namesInWords(told.names)}: ${told.note}`;
}

/**
 * `said`, the screen's own words for a send that landed, followed by what the
 * core told about it, on the one line a screen reader hears.
 */
export function withNotHeld(said: string, told: NotHeld | undefined): string {
  const words = notHeldWords(told);
  return words === null ? said : `${said} ${words}`;
}
