/**
 * What a pairing's end could not delete, by kind. Each deletion says what of
 * its kind stays on this device and why, or `null` when nothing stays. The
 * phone shows it on the screen a sign-out lands on: a toast would need the
 * paired app, which a sign-out has just closed. No imports, so the light
 * stores that delete at sign-out stay light.
 */

/**
 * In the order the phone shows them. `boardUnsure` is a saved board the
 * sign-out could not find for certain, apart from one it could not delete.
 */
export const LEFT_KINDS = [
  "drafts",
  "files",
  "board",
  "boardUnsure",
  "bell",
  "seen",
] as const;
export type LeftKind = (typeof LEFT_KINDS)[number];

type Hear = (kind: LeftKind, description: string | null) => void;

const listeners = new Set<Hear>();

/** Hears each deletion's answer; returns the way to stop hearing. */
export function onPairingEndLeft(fn: Hear): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Tells every screen what of `kind` stays, or `null` when nothing does. */
export function sayPairingEndLeft(
  kind: LeftKind,
  description: string | null,
): void {
  if (description !== null && listeners.size === 0) {
    console.error(
      `[hylla] no screen heard what stays (${kind}): ${description}`,
    );
  }
  for (const fn of [...listeners]) fn(kind, description);
}
