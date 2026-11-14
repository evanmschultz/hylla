import {
  type HyllaClient,
  HyllaClientError,
  type KanbanEntry,
} from "@/lib/hylla";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";

/** Gave up waiting, which says nothing about whether the answer landed. */
export function noReply(err: unknown): boolean {
  return err instanceof HyllaClientError && err.timeoutMs !== undefined;
}

/**
 * The decision the card shows on settings request `questionId`, read now;
 * `null` when it shows none yet or the card cannot be read, which settles
 * nothing.
 */
export async function decisionOn(
  client: HyllaClient,
  cardId: string,
  questionId: string,
): Promise<{ answer: KanbanEntry; approved: boolean } | null> {
  try {
    const read = await client.kanbanCard(cardId);
    const card = read.free_card ?? read.card;
    const answer = card?.questions
      .find((q) => q.id === questionId)
      ?.answers.find((a) => a.settings_decision !== undefined);
    if (answer?.settings_decision === undefined) return null;
    return { answer, approved: answer.settings_decision.approved };
  } catch (err) {
    console.warn(
      `board: the card could not be read to check the decision: ${err instanceof Error ? err.message : String(err)}`,
    );
    return null;
  }
}

/** The link dropped with the answer already sent: it may have landed. */
export function droppedUnderway(err: unknown): boolean {
  return (
    err instanceof HyllaClientError &&
    isLinkFailure(err.cause) &&
    !neverSent(err.cause)
  );
}

/** The phone's link was down, so the answer never left the phone. */
export function linkAway(err: unknown): boolean {
  return err instanceof HyllaClientError && neverSent(err.cause);
}
