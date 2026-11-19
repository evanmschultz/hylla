/**
 * A pick kept on the device beside a box's text (`fieldDraft.ts`): whom the
 * text goes to, or the links picked into it. While the box is shut (this
 * device's drafts still opening, or not opened) the store reads as keeping
 * nothing, though it may keep a pick from before, so nothing is decided from
 * it. A pick the person makes meanwhile is held on screen and goes over the
 * kept one once the box opens, as typed words do; one the page sets
 * meanwhile, as a board draft taken in, gives way to what the store keeps.
 */

import type { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  boxWaits,
  type FieldSet,
  fieldPaused,
  fieldPlace,
  installedDeviceDrafts,
  onHeldDropped,
  readFieldDraft,
  useBoxChanges,
  warnNotKept,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import { onPairingEnd } from "@/lib/remote/linkStatus";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";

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

/**
 * A pick set while the box was shut, or while words typed into it wait for
 * it (`boxWaits`); `typed: false` is the page's. Held by key, not by the box
 * on screen, as typed words are: a box closed meanwhile loses no pick, and it
 * is kept once its box can take it.
 */
interface Held<T> {
  drafts: DeviceDrafts | null;
  pick: T | null;
  typed: boolean;
  kind: PickKind<T>;
  counts: () => boolean;
  warned: boolean;
  /** Its write is under way. */
  keeping: boolean;
  stop: () => void;
}

const heldPicks = new Map<string, Held<unknown>>();
const watchers = new Set<() => void>();

function told(): void {
  for (const w of [...watchers]) w();
}

function watch(onChange: () => void): () => void {
  watchers.add(onChange);
  return () => {
    watchers.delete(onChange);
  };
}

/** The pick held for `key` on this page's store, if any. */
function heldFor<T>(key: string): Held<T> | null {
  const h = heldPicks.get(key);
  return h !== undefined && h.drafts === installedDeviceDrafts()
    ? (h as Held<T>)
    : null;
}

function holdPick<T>(
  key: string,
  kind: PickKind<T>,
  counts: () => boolean,
  pick: T | null,
  typed: boolean,
): Held<T> {
  const was = heldPicks.get(key);
  if (was !== undefined) dropPick(key, was);
  const drafts = installedDeviceDrafts();
  const h: Held<T> = {
    drafts,
    pick,
    typed,
    kind,
    counts,
    warned: false,
    keeping: false,
    stop: () => {},
  };
  heldPicks.set(key, h as Held<unknown>);
  if (drafts !== null) {
    const box = fieldPlace(key).box;
    const stopBox = drafts.subscribe(box, () => keepPick(key, h));
    const stopWords = onHeldDropped((b) => {
      if (b === box) keepPick(key, h);
    });
    h.stop = () => {
      stopBox();
      stopWords();
    };
  }
  told();
  return h;
}

function dropPick(key: string, h: Held<unknown>): void {
  if (heldPicks.get(key) !== h) return;
  heldPicks.delete(key);
  h.stop();
  told();
}

/**
 * Once its box can take it, the person's pick goes over what the box kept,
 * and the page's gives way to it. A pick the store could not take stays held
 * until it can.
 */
function keepPick<T>(key: string, h: Held<T>): void {
  if (heldPicks.get(key) !== h) return;
  if (h.drafts !== installedDeviceDrafts()) {
    dropPick(key, h as Held<unknown>);
    return;
  }
  if (!readable(key) || boxWaits(key) || h.keeping) return;
  if (!h.typed) {
    dropPick(key, h as Held<unknown>);
    return;
  }
  const keptText = h.counts() ? readFieldDraft(key) : "";
  const kept = keptText === "" ? null : h.kind.parse(keptText);
  const next = h.kind.text(h.kind.over(kept, h.pick));
  // The write tells this box's listeners, this one among them.
  h.keeping = true;
  try {
    if (next !== h.kind.text(kept)) writeFieldDraft(key, next);
  } catch (e) {
    // Held as it was, and no one is told: a refused pick is tried again when
    // its box next changes, never on the news of its own failure.
    if (!h.warned) warnNotKept(e);
    h.warned = true;
    return;
  } finally {
    h.keeping = false;
  }
  dropPick(key, h as Held<unknown>);
}

/**
 * Keeps `pick` under `key`, or holds it until its box can take it: while the
 * box is shut, or words typed into it wait for it, so the pick goes beside
 * those words and never the ones set aside.
 *
 * @returns whether the store took it now
 */
export function keepOrHold<T>(
  key: string,
  kind: PickKind<T>,
  pick: T | null,
  typed: boolean,
  counts: () => boolean = () => true,
  warn: (e: unknown) => void = warnNotKept,
): boolean {
  if (boxWaits(key) && readable(key)) {
    holdPick(key, kind, counts, pick, typed);
    return false;
  }
  try {
    writeFieldDraft(key, kind.text(pick));
  } catch (e) {
    holdPick(key, kind, counts, pick, typed);
    // Set by the page while the box is shut: nothing of the person's waits.
    if (typed || !fieldPaused(key)) warn(e);
    return false;
  }
  const h = heldPicks.get(key);
  if (h !== undefined) dropPick(key, h);
  return true;
}

/**
 * The page's pick held for `key` is the person's now, as they typed with it.
 * None held is no pick of theirs, and takes nothing kept away.
 */
export function claimPick(key: string): void {
  const h = heldFor<unknown>(key);
  if (h !== null && !h.typed && h.pick !== null) {
    holdPick(key, h.kind, h.counts, h.pick, true);
  }
}

// A pairing's end forgets every pick with the drafts.
onPairingEnd(() => {
  for (const [key, h] of heldPicks) dropPick(key, h);
});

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
  const mine = useSyncExternalStore(watch, () => heldFor<T>(key));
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
  // A held pick is kept by its own listener (`keepPick`) once the box can
  // take it; a box that opened before this draw is told here.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `opened` is the store's change
  useEffect(() => {
    if (mine !== null) keepPick(key, mine);
  }, [mine, key, opened]);
  const set = (next: PickChange<T>, how?: FieldSet): void => {
    // Only an explicit `typed: false` is the page's.
    const typed = how?.typed !== false;
    const pick =
      typeof next === "function"
        ? (next as (was: T | null | undefined) => T | null)(latest.current)
        : next;
    latest.current = pick;
    if (!keepOrHold(key, kind, pick, typed, counts, warn)) return;
    warned.current = false;
    drawAgain((n) => n + 1);
  };
  const sent = (): void => {
    const h = heldPicks.get(key);
    if (h !== undefined) dropPick(key, h);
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
