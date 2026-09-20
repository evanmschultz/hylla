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
