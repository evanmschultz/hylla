import { DeviceDrafts } from "@/lib/deviceDrafts";
import { installDeviceDrafts } from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import { act } from "@testing-library/react";

/**
 * This device's drafts shut while a box shows, then open: still opening, or
 * not opened until "Try again". Each holds what an earlier run kept.
 */

/** A store holding what `keep` wrote in an earlier run of the page. */
export async function keptBefore(
  keep: () => void,
): Promise<MemoryRecoveryStore> {
  const store = new MemoryRecoveryStore();
  const earlier = new DeviceDrafts(store);
  installDeviceDrafts(earlier);
  await earlier.load();
  keep();
  await earlier.flush();
  return store;
}

/** The page's drafts over `store`, still opening; the returned call opens them. */
export async function opening(
  store: MemoryRecoveryStore,
): Promise<() => Promise<void>> {
  let answer = (): void => {};
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = () =>
    new Promise((r) => {
      answer = () => r(load());
    });
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  const loaded = drafts.load();
  return async () => {
    await act(async () => {
      answer();
      await loaded;
    });
  };
}

/**
 * The page's drafts over `store`, which did not open; the returned call tries
 * again, as the notice's "Try again" does, and they open.
 */
export async function unopened(
  store: MemoryRecoveryStore,
): Promise<() => Promise<void>> {
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = () =>
    Promise.reject(new Error("the disk is unreadable"));
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  await drafts.load();
  store.recoveryLoad = load;
  return async () => {
    await act(async () => {
      await drafts.retry();
    });
  };
}

/** Both ways a box is shown shut, each with its way to open. */
export const SHUT = [
  ["still opening", opening],
  ["did not open", unopened],
] as const;
