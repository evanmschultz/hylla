/**
 * What a running terminal is called, on the computer and on every phone paired
 * with it. The number is the one the computer gave the terminal, so the same
 * terminal carries the same name on both screens.
 */
export function sessionName(sessionId: number): string {
  return `Terminal ${sessionId}`;
}

/** The name an earlier build gave a terminal, as it sits in a saved tab. */
const EARLIER_NAME = /^desktop (\d+)$/;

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
