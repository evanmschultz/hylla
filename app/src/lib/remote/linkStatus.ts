/**
 * Whether the phone's sealed link to the desktop is up. Module scope because
 * the link outlives every client it is made of: a lock closes one socket and
 * the unlock dials another, and whatever was attached over the old one has to
 * learn that a new one is live without being remounted.
 */

export type LinkStatus = "connecting" | "live" | "lost";

let current: LinkStatus = "connecting";
const listeners = new Set<(status: LinkStatus) => void>();

export function linkStatus(): LinkStatus {
  return current;
}

export function setLinkStatus(next: LinkStatus): void {
  if (next === current) return;
  current = next;
  for (const fn of [...listeners]) fn(next);
}

export function onLinkStatus(fn: (status: LinkStatus) => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/**
 * Whether the phone's own band saying the link stopped, with its one way back,
 * is on screen. Anything else that would say the link is down, or offer a way
 * back, stays quiet while it is: the drop is said once, in one place.
 */
let bandShown = false;
const bandListeners = new Set<() => void>();

export function linkBandShown(): boolean {
  return bandShown;
}

export function setLinkBandShown(next: boolean): void {
  if (next === bandShown) return;
  bandShown = next;
  for (const fn of [...bandListeners]) fn();
}

export function onLinkBand(fn: () => void): () => void {
  bandListeners.add(fn);
  return () => {
    bandListeners.delete(fn);
  };
}

/** The link as the board reads it, for `useSyncExternalStore`. */
export function onLinkStatusChange(fn: () => void): () => void {
  return onLinkStatus(() => fn());
}

const redialListeners = new Set<() => void>();

/**
 * A person asking for the link back, from wherever its absence is shown: a
 * terminal that says it is not live offers the way out beside the words. The
 * owner of the link decides what a dial is; nothing here dials.
 */
export function requestRedial(): void {
  for (const fn of [...redialListeners]) fn();
}

export function onRedialRequest(fn: () => void): () => void {
  redialListeners.add(fn);
  return () => {
    redialListeners.delete(fn);
  };
}

/**
 * What the link cost the reader, said where the link is: typing it held past
 * the declared wait, for one. Terminal text would outlive the link in the
 * scrollback and read as the shell's own output, so it goes here instead, and
 * stays until the reader dismisses it or the pairing ends (`endPairing`).
 *
 * One line per source, so a drop in one terminal never hides a drop in
 * another; a source's later line replaces its earlier one, since both say the
 * same thing about the same place. Two sources with the same words show one
 * line: the same sentence twice reads as two losses where there was one.
 */
const notices = new Map<string, string>();
// One array per change, so a reader subscribed through `useSyncExternalStore`
// sees a new snapshot exactly when the lines change and the same one otherwise.
let noticeLines: readonly string[] = [];
const noticeListeners = new Set<() => void>();

function noticesChanged(): void {
  noticeLines = [...new Set(notices.values())];
  for (const fn of [...noticeListeners]) fn();
}

export function linkNotices(): readonly string[] {
  return noticeLines;
}

export function sayLinkNotice(source: string, text: string): void {
  notices.delete(source);
  notices.set(source, text);
  noticesChanged();
}

export function clearLinkNotices(): void {
  if (notices.size === 0) return;
  notices.clear();
  noticesChanged();
}

export function onLinkNotices(fn: () => void): () => void {
  noticeListeners.add(fn);
  return () => {
    noticeListeners.delete(fn);
  };
}

const pairingEndListeners = new Set<() => void>();

/**
 * The pinned desktop is gone: forgotten, or replaced by a new pairing.
 * Everything attached under it ends first, so no timer it armed can post a
 * line after the lines are cleared, and nothing it queued can reach the next
 * desktop's terminal of the same number. Call it only once the native side
 * has confirmed the change: a forget that failed leaves the old pairing, and
 * what it lost, in place.
 */
export function endPairing(): void {
  for (const fn of [...pairingEndListeners]) fn();
  clearLinkNotices();
}

export function onPairingEnd(fn: () => void): () => void {
  pairingEndListeners.add(fn);
  return () => {
    pairingEndListeners.delete(fn);
  };
}
