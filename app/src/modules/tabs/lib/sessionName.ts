import { terminalName } from "@/modules/terminal/lib/terminalNames";

/**
 * What a running terminal is called, on the computer and on every phone paired
 * with it: the person's own name for it, else its folder and running command,
 * as the terminal service reports them (`terminalNames.ts`).
 */
export function sessionName(sessionId: number): string {
  return terminalName(sessionId);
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
