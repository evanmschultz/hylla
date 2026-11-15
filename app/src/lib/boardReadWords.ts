/**
 * Why a read of the board failed, in the words a person reads. The notice
 * says the board's own sentence, or one of two plain ones when it gave none.
 * The request line the transport writes (status, path, deadline) names the
 * call for whoever reads the log; the reader logs it whole.
 */

import { HyllaClientError } from "@/lib/hylla";

/** No answer came at all. */
export const NO_ANSWER = "The board did not answer.";
/** The wait for an answer ran out. */
export const TOO_SLOW = "The board took too long to answer.";

/** The read every board view needs, which a desktop built before it lacks. */
export const BOARD_SINCE_CMD = "hylla_kanban_board_since";

/** `text` when it says something, else `undefined`. */
function words(text: string | undefined): string | undefined {
  return text !== undefined && text.trim() !== "" ? text : undefined;
}

/** The wait ran out: a deadline fired, before or after the headers came. */
function gaveUp(err: HyllaClientError): boolean {
  if (err.timeoutMs !== undefined) return true;
  const cause = err.cause as { name?: unknown } | null | undefined;
  return err.kind === "network" && cause?.name === "AbortError";
}

/**
 * The person's words for a failed read. Any failure of a shape not named
 * here keeps its own message: those are written as sentences, and saying
 * one of the two plain ones could be false.
 */
export function failureWords(err: unknown): string {
  if (!(err instanceof HyllaClientError))
    return err instanceof Error ? err.message : String(err);
  if (gaveUp(err)) return TOO_SLOW;
  switch (err.kind) {
    case "http":
      // A status with no words is an answer that said nothing.
      return (
        words(err.body?.error) ??
        words(err.detail) ??
        (err.status === undefined ? err.message : NO_ANSWER)
      );
    case "network":
      return NO_ANSWER;
    case "tauri":
      return words(err.message) ?? NO_ANSWER;
    case "decode":
      // It answered, in a shape the app cannot read: neither plain one is true.
      return err.message;
  }
}

/**
 * {@link failureWords} for the board read itself. A desktop that does not
 * know the changes read is older than this app, or does not allow it: the
 * board cannot load until it does, and saying only "not declared" would send
 * the reader looking in the wrong place.
 */
export function boardReadFailure(err: unknown): string {
  const said = failureWords(err);
  // `dispatch` in `src-tauri/src/modules/remote/rpc.rs`: "is not declared"
  // or "is declared ... but is not yet remotable".
  if (!said.includes(`"${BOARD_SINCE_CMD}" is `)) return said;
  return `Your computer does not answer the board read this app uses (${BOARD_SINCE_CMD}). Update Hylla on your computer, or allow it in its Pairing settings. It said: ${said}`;
}
