import type { KanbanEntry, KanbanQuestion } from "@/lib/hylla";
import type { ReactElement } from "react";

/** Replies this reader sent from the card, by question id. */
type Sent = Readonly<Record<string, KanbanEntry>>;

/** Whether `q` still waits for a reply from this reader. */
export function openToReply(q: KanbanQuestion, sent: Sent): boolean {
  return !q.error && q.answers.length === 0 && !(q.id in sent);
}

/**
 * The question the pinned box starts on when nothing else names one: the
 * only open question. With several open, guessing could send a reply to the
 * wrong one, so it starts on none.
 */
export function startsOn(
  questions: readonly KanbanQuestion[],
  sent: Sent,
): KanbanQuestion | null {
  const open = questions.filter((q) => openToReply(q, sent));
  return open.length === 1 ? open[0] : null;
}

/**
 * Says why the box takes no question while two or more are open, so the
 * reader knows to pick one. Nothing once the box is on a question.
 */
export function PickQuestionHint({
  on,
  card,
  sent,
}: {
  /** The question the box is on, `null` for a comment. */
  on: KanbanQuestion | null;
  card: { questions: readonly KanbanQuestion[] };
  sent: Sent;
}): ReactElement | null {
  if (on !== null) return null;
  if (card.questions.filter((q) => openToReply(q, sent)).length < 2)
    return null;
  return (
    <p
      data-pick-question-hint=""
      className="py-1 text-body text-muted-foreground"
    >
      Press Reply on the question you are answering.
    </p>
  );
}
