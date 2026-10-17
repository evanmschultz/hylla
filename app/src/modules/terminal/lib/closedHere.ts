import { sayLinkInfo, sayLinkNotice } from "@/lib/remote/linkStatus";
import { goneWords } from "./keptTabs";

/*
 * The computer's list says only that a terminal is gone, never who ended it,
 * and "Closed" is said only of a terminal a person closed (DL-660). This
 * device knows one case for sure: the person closed it here. That close is
 * kept until its tab's going is said, so the tab can say it was closed.
 */

/** Terminals the person closed here, by number, with the shell each ran. */
const closed = new Map<number, number>();

/** Said of a terminal the person closed: what they asked for, done. */
export function closedWords(name: string): string {
  return `Closed “${name}”.`;
}

/** The person is closing terminal `id`, which runs shell `shellPid`. */
export function markClosedHere(id: number, shellPid: number): void {
  closed.set(id, shellPid);
}

/** The close did not happen: nothing may later say it did. */
export function unmarkClosedHere(id: number, shellPid: number): void {
  if (closed.get(id) === shellPid) closed.delete(id);
}

/**
 * Whether the person closed terminal `id` here, said once. Numbers restart
 * with each desktop launch, so where the shell is known it must match; a
 * pane the phone opened knows only its number.
 */
export function takeClosedHere(id: number, shellPid?: number): boolean {
  const pid = closed.get(id);
  if (pid === undefined) return false;
  if (shellPid !== undefined && pid !== shellPid) return false;
  closed.delete(id);
  return true;
}

/**
 * Says a phone tab whose terminal left the computer's list: as closed, in a
 * plain information line, when the person closed it here; otherwise as gone,
 * among the notices of what the link cost.
 */
export function sayTabGone(
  source: string,
  name: string,
  id: number | null,
  shellPid?: number,
): void {
  if (id !== null && takeClosedHere(id, shellPid)) {
    sayLinkInfo(source, closedWords(name));
    return;
  }
  sayLinkNotice(source, goneWords(name));
}
