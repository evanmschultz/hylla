/**
 * The one line that says a control has nothing behind it in this demo. Kept
 * apart from React, since the IPC mock raises it too and loads before any app
 * module.
 */

const SHOWN_MS = 6000;

let said: string | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
const listeners = new Set<() => void>();

function changed(next: string | null): void {
  said = next;
  for (const l of listeners) l();
}

/** Says that `what` is not in this demo. */
export function raiseNotice(what: string): void {
  if (timer !== null) clearTimeout(timer);
  // Goes away by itself: a line that stayed would speak for the next control.
  timer = setTimeout(() => changed(null), SHOWN_MS);
  changed(`${what}: not in this demo.`);
}

export function noticeNow(): string | null {
  return said;
}

export function subscribeNotice(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
