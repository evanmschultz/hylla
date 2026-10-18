/**
 * The one refusal standing on each terminal, as every place that says it reads
 * it: the cover over the terminal and the band above it. One record and one
 * clock per terminal, so the two never disagree about whether the other device
 * still holds it, nor say it in two ways.
 *
 * A refusal with a hold is true only while that hold lasts: past the desktop's
 * `retry_after_ms` the same tap or keystroke goes through, so the record goes
 * by itself then. A typist who goes on typing goes on holding, so each word
 * that it still types renews the record ({@link renewHeldRefusal}). One with
 * no hold stays until something changes it.
 */

type Standing = {
  text: string;
  timer: ReturnType<typeof setTimeout> | null;
  /** The holder's connection, as the refusal named it; null where unnamed. */
  holder: number | null;
};

const standing = new Map<number, Standing>();
const listeners = new Set<() => void>();

function changed(): void {
  for (const fn of [...listeners]) fn();
}

/** The words standing on terminal `pty`, or null for none. */
export function heldRefusal(pty: number): string | null {
  return standing.get(pty)?.text ?? null;
}

/** A clock that takes terminal `pty`'s record down after `ms`. */
function clockFor(pty: number, ms: number): ReturnType<typeof setTimeout> {
  const timer = setTimeout(() => {
    if (standing.get(pty)?.timer !== timer) return;
    standing.delete(pty);
    changed();
  }, ms);
  return timer;
}

/**
 * Terminal `pty` was refused in `text`, for `holdMs` more milliseconds, or
 * with no hold to wait out (null), by the holder on connection `holder`. It
 * replaces whatever stood there before, clock and all: the newest refusal is
 * the one that is true.
 */
export function sayHeldRefusal(
  pty: number,
  text: string,
  holdMs: number | null,
  holder: number | null = null,
): void {
  const before = standing.get(pty);
  if (before?.timer) clearTimeout(before.timer);
  const timer = holdMs === null ? null : clockFor(pty, holdMs);
  standing.set(pty, { text, timer, holder });
  changed();
}

/**
 * The holder on connection `holder` typed into `pty` again, so its hold runs
 * `holdMs` from now: a refusal it caused is still true that long. A refusal
 * by anyone else, or one with no hold, is left as it is.
 */
export function renewHeldRefusal(
  pty: number,
  holder: number,
  holdMs: number,
): void {
  const now = standing.get(pty);
  if (!now || now.timer === null || now.holder !== holder) return;
  clearTimeout(now.timer);
  now.timer = clockFor(pty, holdMs);
}

/**
 * The refusal on terminal `pty` stopped being true before its clock ran out:
 * typing went through, the terminal ended, or the holder's computer went away.
 */
export function clearHeldRefusal(pty: number): void {
  const before = standing.get(pty);
  if (before === undefined) return;
  if (before.timer) clearTimeout(before.timer);
  standing.delete(pty);
  changed();
}

/** Hears every change to any terminal's refusal until the returned call. */
export function onHeldRefusals(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}
