import { sayTerminalInfo, sayTerminalNotice } from "@/lib/remote/linkStatus";
import { goneWords } from "./keptTabs";

/*
 * The computer's list says only that a terminal is gone, never who ended it,
 * and "Closed" is said only of a terminal a person closed (DL-660). This
 * device knows one case for sure: the person closed it here. That close is
 * kept until its tab's going is said, so the tab can say it was closed.
 */

/**
 * Terminals the person closed here, by computer and number, with the shell
 * each ran. A number is never handed out again on its computer, but another
 * computer this device pairs with hands out the same numbers.
 */
const closed = new Map<string, number>();

/** One terminal, as a key: its computer's own id, then its number. */
function keyOf(computer: string, id: number): string {
  return JSON.stringify([computer, id]);
}

/** Said of a terminal the person closed: what they asked for, done. */
export function closedWords(name: string): string {
  return `Closed “${name}”.`;
}

/**
 * The person is closing terminal `id` on the computer whose list names it
 * `computer`, and it runs shell `shellPid`.
 */
export function markClosedHere(
  computer: string,
  id: number,
  shellPid: number,
): void {
  closed.set(keyOf(computer, id), shellPid);
}

/**
 * The computer said a person closed terminal `id`: on another screen, or by
 * ending its shell with `exit` (DL-685 item 2). Its tab here goes with the
 * same plain words a close made here gets.
 */
export function markClosedThere(computer: string, id: number): void {
  closed.set(keyOf(computer, id), -1);
}

/** The close did not happen: nothing may later say it did. */
export function unmarkClosedHere(
  computer: string,
  id: number,
  shellPid: number,
): void {
  const key = keyOf(computer, id);
  if (closed.get(key) === shellPid) closed.delete(key);
}

/**
 * Whether the person closed terminal `id` of `computer` here, said once. On
 * its computer a number alone names the terminal: the shell pid a tab saved
 * need not be the one the list read, and a close must never be said as a
 * loss.
 */
export function takeClosedHere(computer: string, id: number): boolean {
  return closed.delete(keyOf(computer, id));
}

/**
 * Says a phone tab whose terminal left the computer's list: as closed, in a
 * plain information line, when the person closed it here; otherwise as gone,
 * among the notices of what the link cost. `computer` is the id the list
 * carried; null where no list has said it, which matches no close. `tab` is
 * the tab going: the line is about it, so it goes when the person moves to
 * another terminal (DL-685 item 5).
 */
export function sayTabGone(
  source: string,
  name: string,
  id: number | null,
  computer: string | null,
  tab: number,
): void {
  if (id !== null && computer !== null && takeClosedHere(computer, id)) {
    sayTerminalInfo(source, closedWords(name), tab, true);
    return;
  }
  sayTerminalNotice(source, goneWords(name), tab, true);
}
