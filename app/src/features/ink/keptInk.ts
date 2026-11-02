/**
 * The iPad's copy of each picture a box has attached, held until a send that
 * carries the picture has landed. Until then the desktop's copy may still be
 * swept as unsent, so the iPad's copy is the one sure to last.
 *
 * Only the host knows its send landed and which files it carried, so the
 * hosts report it here; the box only holds.
 */

import { refusalOf } from "@/features/attachments/AddFiles";
import { discardKeptInk } from "./handwriting";
import { pictureNotRemoved } from "./InkSays";
import { leaveInk } from "./leftInk";

/** The iPad's copy, by the desktop path its picture was saved under. */
const held = new Map<string, string>();

/**
 * Holds the iPad's copy of a picture now attached as `savedPath`. A later hold
 * of the same desktop path wins: that is the picture the box now carries.
 */
export function holdKeptInk(savedPath: string, inkPath: string): void {
  held.set(savedPath, inkPath);
}

/**
 * A send carrying `paths` has landed: the iPad's copy of each goes. Taken out
 * before any await, so two landings carrying one path delete it once. A path
 * the send did not carry keeps its copy.
 */
export async function sentWithInk(paths: readonly string[]): Promise<void> {
  const going: string[] = [];
  for (const path of paths) {
    const ink = held.get(path);
    if (ink === undefined) continue;
    held.delete(path);
    going.push(ink);
  }
  // The send has landed whatever this does, so it holds nothing up.
  await Promise.all(
    going.map(async (ink) => {
      try {
        await discardKeptInk(ink);
      } catch (e) {
        leaveInk({ says: pictureNotRemoved(refusalOf(e).message) });
      }
    }),
  );
}

/** Forgets every held copy, so no test meets another test's picture. */
export function resetKeptInkForTests(): void {
  held.clear();
}
