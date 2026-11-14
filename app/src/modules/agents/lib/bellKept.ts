/**
 * Where this device keeps the bell's changes that wait for the link. They
 * name the paired computer's notices, titles included, so they go with the
 * pairing. Light on purpose: the phone's entry deletes them at sign-out
 * without loading the bell's store.
 */

import { sayPairingEndLeft } from "@/lib/pairingEndLeft";

export const BELL_KEPT_KEY = "hylla:bell-unsent";

/**
 * Deletes the kept changes, as a pairing ends, and says whether they stay.
 * A sign-out lands on the pair screen, where no toast draws.
 */
export function forgetKeptBellChanges(): void {
  let stays: string | null = null;
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.removeItem(BELL_KEPT_KEY);
    }
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    console.error("[hylla] bell: kept changes not deleted:", why);
    stays = `They stay on this device. ${why}`;
  }
  sayPairingEndLeft("bell", stays);
}
