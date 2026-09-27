/**
 * How much of each terminal's output the desktop keeps so a reload brings its
 * screen back. The terminal's own ring: it never depends on the phone link.
 */
export const REPLAY_RING_KEY = "terminal.replay_ring_bytes";

/** Shipped value; the user can change it. */
export const REPLAY_RING_DEFAULT = 1024 * 1024;

/**
 * A reload brings back everything written while it fits the ring, and
 * otherwise the newest output: at this floor, at least 15 KiB of it, several
 * full screens. Must equal
 * `MIN_RELOAD_RING_BYTES` in `session.rs`; a Rust test reads this line.
 */
export const REPLAY_RING_MIN = 16 * 1024;

export const REPLAY_RING_PRESETS = [
  256 * 1024,
  1024 * 1024,
  4 * 1024 * 1024,
  16 * 1024 * 1024,
] as const;

export class InvalidReplayRing extends Error {
  constructor(value: unknown) {
    super(
      `${REPLAY_RING_KEY} is ${JSON.stringify(value) ?? String(value)}. Use a whole number of bytes, at least ${REPLAY_RING_MIN}.`,
    );
    this.name = "InvalidReplayRing";
  }
}

function valid(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= REPLAY_RING_MIN
  );
}

/** Throws rather than store a size the desktop would refuse at every spawn. */
export function checkReplayRing(value: unknown): number {
  if (!valid(value)) throw new InvalidReplayRing(value);
  return value;
}

export type ReadReplayRing = { bytes: number; fault: string | null };

/** A stored value no terminal can open with is reported; the shipped value runs meanwhile. */
export function readReplayRing(stored: unknown): ReadReplayRing {
  if (stored === undefined) return { bytes: REPLAY_RING_DEFAULT, fault: null };
  if (valid(stored)) return { bytes: stored, fault: null };
  return {
    bytes: REPLAY_RING_DEFAULT,
    fault: new InvalidReplayRing(stored).message,
  };
}

export function formatBytes(bytes: number): string {
  const mib = bytes / (1024 * 1024);
  if (mib >= 1 && Number.isInteger(mib)) return `${mib} MB`;
  const kib = bytes / 1024;
  if (Number.isInteger(kib)) return `${kib} KB`;
  return `${bytes.toLocaleString()} bytes`;
}
