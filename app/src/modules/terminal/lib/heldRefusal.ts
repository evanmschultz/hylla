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
 * no clock (no hold, or an opener's hold, too short to read) stays until
 * something changes it: the next act (going to another tab or terminal is
 * one), or the cover going.
 */

import { holdingNow } from "./terminalOwner";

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

/**
 * A clock that takes terminal `pty`'s record down after `ms`. A record whose
 * holder is named asks the desktop first: a renewal late under load is no
 * sign the typist stopped, so the words go only once the desktop says the
 * burst is over, and stand another hold while it says it is not.
 */
function clockFor(pty: number, ms: number): ReturnType<typeof setTimeout> {
  const timer = setTimeout(() => {
    const now = standing.get(pty);
    if (now?.timer !== timer) return;
    const takeDown = () => {
      if (standing.get(pty) !== now || now.timer !== timer) return;
      standing.delete(pty);
      changed();
    };
    if (now.holder === null) {
      takeDown();
      return;
    }
    holdingNow(pty, now.holder).then(
      (left) => {
        if (standing.get(pty) !== now || now.timer !== timer) return;
        // No time left is a burst ending: asked again at once, the desktop
        // could say so for ever.
        if (left === null || left <= 0) {
          takeDown();
          return;
        }
        now.timer = clockFor(pty, left);
      },
      // The desktop could not say: no hold is known to stand, so neither do
      // the words that name one.
      takeDown,
    );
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

/**
 * The person went to another tab or terminal, which is their next act: words
 * on terminal `pty` with no clock of their own go. Words on a clock stay, true
 * for as long as their hold is.
 */
export function clearUnclockedRefusal(pty: number): void {
  const before = standing.get(pty);
  if (before === undefined || before.timer !== null) return;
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
