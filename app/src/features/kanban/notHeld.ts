/**
 * What the core told the sender of a stored write about its names: a reply's
 * asker not running now who gets it when a session takes the name, the
 * defaults it left out of a write no one picked for because they are not
 * running now, or that who runs could not be checked. The note is the core's
 * own text: the screen only puts the names in front of it, so the words stay
 * one rule in one place.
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
