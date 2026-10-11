import { vi } from "vitest";

/**
 * How long sonner waits after a toast closes before it drops the toast from
 * its toaster (`TIME_BEFORE_UNMOUNT`). The timer is not cleared when the
 * toaster unmounts, so it outlives `cleanup()`.
 */
const SONNER_REMOVE_DELAY_MS = 200;

/**
 * Waits out every removal a closed toast left behind, so none fires after the
 * test environment is torn down, where React's state update reaches for a
 * `window` that is gone. Run it in `afterAll` of any file that mounts a real
 * `<Toaster />`, on real timers: a timer started earlier with this delay or
 * less fires before this one.
 */
export async function settleToasts(): Promise<void> {
  if (vi.isFakeTimers()) {
    throw new Error("settleToasts needs real timers; restore them first");
  }
  await new Promise((r) => setTimeout(r, SONNER_REMOVE_DELAY_MS));
}
