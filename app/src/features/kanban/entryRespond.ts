import type { KanbanEntry } from "@/lib/hylla";
import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  type Aliases,
  respondAllDiffers,
  respondAllTo,
  respondTo,
} from "./recipients";

/**
 * Whether the open card's thread is not current, so a Respond does nothing.
 * It changes without a new `RespondOn`: only what reads it draws again.
 */
export interface Unavailable {
  now: () => boolean;
  subscribe: (heard: () => void) => () => void;
}

/** What an entry's Respond and Respond all do. */
export interface Respond {
  unavailable: Unavailable;
  one: () => void;
  /** Who Respond all addresses, and what it does; absent when it says nothing more. */
  all?: { names: string[]; run: () => void };
}

/**
 * What every entry of the open card needs to offer Respond: the same object
 * while none of it changes, so an entry that did not change draws nothing.
 */
export interface RespondOn {
  person: string | null;
  writers: readonly string[];
  aliases: Aliases;
  /** The thread is not current: a Respond does nothing. */
  unavailable: Unavailable;
  /** Opens the comment box on `entry`, addressed to `to`. */
  answer: (entry: KanbanEntry, to: string[]) => void;
}

/**
 * Only on what someone else wrote: the reader does not respond to themself.
 * A desktop that names no reader cannot say which entries are someone
 * else's, nor leave the reader out of Respond all, so it offers neither.
 */
export function respondFor(
  on: RespondOn,
  entry: KanbanEntry,
): Respond | undefined {
  const { person, writers, aliases, unavailable } = on;
  if (person === null || entry.author === person) return undefined;
  const names = { aliases };
  const all = respondAllTo(writers, person, names);
  // Read at the press: the thread may have gone stale since this drew.
  const answer = (to: string[]) => {
    if (unavailable.now()) return;
    on.answer(entry, to);
  };
  return {
    unavailable,
    one: () => answer(respondTo(entry.author, names)),
    all: respondAllDiffers(writers, entry.author, person, names)
      ? { names: all, run: () => answer(all) }
      : undefined,
  };
}

/** `true` while a Respond does nothing, for `aria-disabled`. */
export function useUnavailable(unavailable: Unavailable): true | undefined {
  return (
    useSyncExternalStore(unavailable.subscribe, unavailable.now) || undefined
  );
}

/** An `Unavailable` that `set` changes, telling each reader. */
function unavailableMark(first: boolean) {
  let value = first;
  const heard = new Set<() => void>();
  return {
    now: () => value,
    subscribe: (h: () => void) => {
      heard.add(h);
      return () => {
        heard.delete(h);
      };
    },
    set: (next: boolean) => {
      if (next === value) return;
      value = next;
      for (const h of heard) h();
    },
  };
}

/**
 * The open card's `RespondOn`. `answer` is the one its last render made,
 * called through a ref, so a new one each render changes nothing drawn;
 * `unavailable` reaches only the buttons that read it.
 */
export function useRespondOn(
  person: string | null,
  writers: readonly string[],
  aliases: Aliases,
  unavailable: boolean,
  answer: (entry: KanbanEntry, to: string[]) => void,
): RespondOn {
  const latest = useRef(answer);
  const [mark] = useState(() => unavailableMark(unavailable));
  useLayoutEffect(() => {
    latest.current = answer;
    mark.set(unavailable);
  });
  const answerLatest = (entry: KanbanEntry, to: string[]) =>
    latest.current(entry, to);
  return {
    person,
    writers,
    aliases,
    unavailable: { now: mark.now, subscribe: mark.subscribe },
    answer: answerLatest,
  };
}
