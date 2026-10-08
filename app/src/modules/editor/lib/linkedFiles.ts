/**
 * Files the editor reads by something other than their path on this device.
 *
 * A file a board card links lives on the desktop, and the phone has no path
 * to it. Its bytes come by the card's attachment id, over the same client on
 * both devices: the desktop reads them itself, the phone over the link. So a
 * picture or a PDF opened from a card shows the same way on both (DL-456).
 *
 * Held for this session only: a function does not outlive a relaunch, and a
 * file restored without one says how to open it again. Opening it from its
 * card again links it, and a view already showing that file reads it then.
 */

import { useSyncExternalStore } from "react";

/** Where one file's bytes come from. */
export interface LinkedFile {
  /** The file's media type, as recorded when it was linked. */
  mediaType: string;
  /** The file's bytes, read afresh each time. */
  read(): Promise<ArrayBuffer>;
}

const linked = new Map<string, LinkedFile>();
const listeners = new Set<() => void>();

/** The editor reads the file at `path` through `file` from now on. */
export function linkFile(path: string, file: LinkedFile): void {
  linked.set(path, file);
  for (const tell of listeners) tell();
}

/** How the file at `path` is read, if not from this device's disk. */
export function linkedFile(path: string): LinkedFile | undefined {
  return linked.get(path);
}

function subscribe(tell: () => void): () => void {
  listeners.add(tell);
  return () => listeners.delete(tell);
}

/** `linkedFile(path)`, rendered again whenever a file is linked. */
export function useLinkedFile(path: string): LinkedFile | undefined {
  return useSyncExternalStore(subscribe, () => linked.get(path));
}

/** Forgets every link; for tests, which share one module. */
export function forgetLinkedFiles(): void {
  linked.clear();
  for (const tell of listeners) tell();
}
