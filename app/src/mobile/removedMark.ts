import { phoneStore } from "./phoneStore";

/**
 * The fingerprint of the computer that told this phone it was removed. Kept on
 * the phone because that computer, with no paired device left, may listen
 * nowhere: a relaunch could otherwise only dial into silence and say
 * "Connecting" for as long as the declared redials last.
 */
export const REMOVED_KEY = "link.removed_by";

/**
 * Saved at once: autoSave is off, and a mark that lives only in memory is gone
 * on the relaunch it exists for.
 */
export async function markRemoved(fingerprint: string): Promise<void> {
  const s = phoneStore();
  await s.set(REMOVED_KEY, fingerprint);
  await s.save();
}

/**
 * Whether the computer pinned as `fingerprint` removed this phone. A mark that
 * cannot be read is no mark: the phone dials, and a computer that still
 * listens says "removed" again.
 */
export async function removedBy(fingerprint: string): Promise<boolean> {
  try {
    return (await phoneStore().get<unknown>(REMOVED_KEY)) === fingerprint;
  } catch (e) {
    console.error(
      "hylla: whether a computer removed this device could not be read:",
      e,
    );
    return false;
  }
}

/** A new pairing is a new answer: whatever the old one said no longer holds. */
export async function clearRemoved(): Promise<void> {
  const s = phoneStore();
  if (!(await s.has(REMOVED_KEY))) return;
  await s.delete(REMOVED_KEY);
  await s.save();
}
