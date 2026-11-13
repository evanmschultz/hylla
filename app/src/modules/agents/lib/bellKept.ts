/**
 * Where this device keeps the bell's changes that wait for the link. They
 * name the paired computer's notices, titles included, so they go with the
 * pairing. Light on purpose: the phone's entry deletes them at sign-out
 * without loading the bell's store.
 */

import { toast } from "sonner";

export const BELL_KEPT_KEY = "hylla:bell-unsent";
const NOT_FORGOTTEN_ID = "bell-unsent-not-forgotten";

/** Deletes the kept changes; says so when they stay. */
export function forgetKeptBellChanges(): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.removeItem(BELL_KEPT_KEY);
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    console.error("[hylla] bell: kept changes not deleted:", why);
    toast.error("Hylla could not delete your notification changes", {
      id: NOT_FORGOTTEN_ID,
      description: `They stay on this device. ${why}`,
    });
  }
}
