/**
 * A pick kept on the device beside a box's text (`fieldDraft.ts`): whom the
 * text goes to, or the links picked into it. While the box is shut (this
 * device's drafts still opening, or not opened) the store reads as keeping
 * nothing, though it may keep a pick from before, so nothing is decided from
 * it. A pick the person makes meanwhile is held on screen and goes over the
 * kept one once the box opens, as typed words do; one the page sets
 * meanwhile, as a board draft taken in, gives way to what the store keeps.
 */

import {
  type FieldSet,
  fieldPaused,
  installedDeviceDrafts,
  readFieldDraft,
  useBoxChanges,
  warnNotKept,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import { useEffect, useRef, useState } from "react";

/** How one kind of pick is kept, and how a held one meets the kept one. */
export interface PickKind<T> {
  /** The pick kept as `text`; `null` for one this code never writes. */
  parse: (text: string) => T | null;
  /** The text a pick is kept as; "" keeps nothing. */
  text: (pick: T | null) => string;
  /**
   * What the store keeps once a pick `held` while the box was shut meets
   * the pick `kept` from before, which the person never saw.
   */
  over: (kept: T | null, held: T | null) => T | null;
}

/** A pick set while the box was shut; `typed: false` is the page's. */
interface Held<T> {
  key: string;
  pick: T | null;
  typed: boolean;
}

/** The new pick, or how to make it from the one shown. */
export type PickChange<T> =
  | T
  | null
  | ((was: T | null | undefined) => T | null);

/**
 * The pick kept under `key`, its setter, and `sent`.
 *
 * @param counts whether what the store keeps still stands: the links of a
 *   text no longer kept do not
 * @returns the pick shown: `undefined` while the box is shut and nothing was
 *   set here, which is not "none", so a caller shows its default and keeps
 *   nothing; then the setter; then `sent`, called once the text was sent: the
 *   kept pick goes, unless the box is shut, when what it keeps from before
 *   was never shown and stays
 */
export function useKeptPick<T>(
  key: string,
  kind: PickKind<T>,
  counts: () => boolean = () => true,
): [
  T | null | undefined,
  (next: PickChange<T>, how?: FieldSet) => void,
  () => void,
] {
  // The store is read at every draw: a value the compiler kept would be an
  // old one once the store opens.
  "use no memo";
  const [held, setHeld] = useState<Held<T> | null>(null);
  const mine = held?.key === key ? held : null;
  // Drawn again once, when a box seen shut opens. Any other change of the box
  // is this page's own write, which may come while a form is drawing.
  const closed = useRef(false);
  const paused = fieldPaused(key);
  if (paused) closed.current = true;
  const [opened, setOpened] = useState(0);
  const seeOpen = (): void => {
    if (!closed.current || fieldPaused(key)) return;
    closed.current = false;
    setOpened((n) => n + 1);
  };
  useBoxChanges(key, seeOpen);
  // A box that opened between a draw and the listener's start told no one.
  useEffect(seeOpen);
  const [, drawAgain] = useState(0);
  const parsed = useRef<{ text: string; pick: T | null } | null>(null);
  // Parsed once per text, so a draw that finds the same pick shows the same.
  const keptNow = (): T | null => {
    const text = counts() ? readFieldDraft(key) : "";
    if (parsed.current?.text !== text) {
      parsed.current = { text, pick: text === "" ? null : kind.parse(text) };
    }
    return parsed.current.pick;
  };
  // The page's pick gives way in the draw that finds the box open, with the
  // kept text that draw shows, so the box never shows one copy's words with
  // another's pick.
  const over = mine !== null && (mine.typed || !readable(key));
  const shown = over ? mine.pick : paused ? undefined : keptNow();
  // What a change made from the pick shown starts from; two in one press
  // build on each other.
  const latest = useRef(shown);
  latest.current = shown;
  const warned = useRef(false);
  const warn = (e: unknown): void => {
    if (warned.current) return;
    warned.current = true;
    warnNotKept(e);
  };
  // Once the box opens, the person's pick goes over what it kept, and the
  // page's gives way to it. The store then holds the pick, and is read again.
  // A pick the store could not take stays on screen until it can.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `opened` is the store's change; `kind` and `counts` read it
  useEffect(() => {
    if (mine === null || !readable(key)) return;
    if (mine.typed) {
      const kept = keptNow();
      const next = kind.text(kind.over(kept, mine.pick));
      try {
        if (next !== kind.text(kept)) writeFieldDraft(key, next);
      } catch (e) {
        warn(e);
        return;
      }
    }
    setHeld(null);
  }, [mine, key, opened]);
  const set = (next: PickChange<T>, how?: FieldSet): void => {
    // Only an explicit `typed: false` is the page's.
    const typed = how?.typed !== false;
    const pick =
      typeof next === "function"
        ? (next as (was: T | null | undefined) => T | null)(latest.current)
        : next;
    latest.current = pick;
    try {
      writeFieldDraft(key, kind.text(pick));
    } catch (e) {
      setHeld({ key, pick, typed });
      // Set by the page while the box is shut: nothing of the person's waits.
      if (typed || !fieldPaused(key)) warn(e);
      return;
    }
    warned.current = false;
    setHeld(null);
    drawAgain((n) => n + 1);
  };
  const sent = (): void => {
    setHeld(null);
    if (fieldPaused(key)) {
      latest.current = undefined;
      return;
    }
    latest.current = null;
    try {
      writeFieldDraft(key, "");
    } catch (e) {
      warn(e);
    }
    drawAgain((n) => n + 1);
  };
  return [shown, set, sent];
}

/** Whether the box of `key` can be read and changed now. */
function readable(key: string): boolean {
  return installedDeviceDrafts() !== null && !fieldPaused(key);
}
