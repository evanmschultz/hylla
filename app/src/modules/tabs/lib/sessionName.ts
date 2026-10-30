import { terminalName } from "@/modules/terminal/lib/terminalNames";

/**
 * What a running terminal is called, on the computer and on every phone paired
 * with it: the person's own name for it, else its folder and running command,
 * as the terminal service reports them (`terminalNames.ts`).
 */
export function sessionName(sessionId: number): string {
  return terminalName(sessionId);
}

/**
 * The name a tab showing terminal `sessionId` was last shown by: the reader's
 * own, else the service's. Read as the terminal closes, when the service no
 * longer names it, so the words name what the reader saw in the list.
 */
export function shownName(
  tab: { customTitle?: string; sessionTitle?: string; title: string },
  sessionId: number | null,
): string {
  const own =
    sessionId === null
      ? tab.customTitle || undefined
      : givenTitle(tab.customTitle || undefined, sessionId);
  return (
    own ||
    tab.sessionTitle ||
    (sessionId === null ? tab.title : sessionName(sessionId))
  );
}

/**
 * {@link shownName} for a screen that names its terminal as the computer does
 * (DL-685 item 4): the reader's own name, else the service's in `names`, else
 * null until the service has said one. A tab's own copy of the service's name
 * may be a number given before the service answered, so it is not read here.
 * `names` is passed, never read from the store here: a component memoized by
 * the React Compiler re-reads only what it is handed.
 */
export function knownShownName(
  tab: { customTitle?: string; sessionTitle?: string; title: string },
  sessionId: number | null,
  names: ReadonlyMap<number, string>,
): string | null {
  if (sessionId === null) return shownName(tab, null);
  return (
    givenTitle(tab.customTitle || undefined, sessionId) ??
    names.get(sessionId) ??
    null
  );
}

/** A name an earlier build gave a terminal, as it sits in a saved tab. */
const EARLIER_NAME = /^(?:desktop|Terminal) (\d+)$/;

/**
 * A saved tab's title as the reader's own, or undefined where it is only the
 * name a build gave the terminal. A given name is not a rename: kept as one, it
 * would outlive the wording it was written in.
 */
export function givenTitle(
  title: string | undefined,
  sessionId: number,
): string | undefined {
  if (title === undefined || title === sessionName(sessionId)) return undefined;
  const earlier = EARLIER_NAME.exec(title);
  if (earlier !== null && Number(earlier[1]) === sessionId) return undefined;
  return title;
}
