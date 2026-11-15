import type { KanbanQuestion } from "@/lib/hylla";
import type { ReactElement } from "react";
import { questionTitle } from "./questionShown";
import { replyLabel } from "./replyLabel";
import { useWrittenTime } from "./WrittenTime";

/**
 * The pinned reply box's label: the question it answers, on one line. The
 * title is cut short to fit; what tells it apart from another open question
 * stays whole after it. The whole label is its title and its text, so a
 * pointer and a screen reader have all of it.
 */
export function ReplyBoxLabel({
  question,
  card,
  restId,
}: {
  question: KanbanQuestion;
  /** The card, with every question on it. */
  card: {
    title: string;
    body: string | null;
    questions: readonly KanbanQuestion[];
  };
  /** The id of the words after the title, which name the box with it. */
  restId: string;
}): ReactElement {
  const timeOf = useWrittenTime();
  const named = (q: KanbanQuestion) => ({
    id: q.id,
    title: questionTitle(q, card),
    author: q.author,
    time: q.sent_at == null ? null : timeOf(q.sent_at),
  });
  const open = card.questions.filter((q) => !q.error && q.answers.length === 0);
  const { lead, rest } = replyLabel(named(question), open.map(named));
  return (
    // Where both do not fit one line, the words that tell it apart take a
    // second, so the title is never cut away to make room for them.
    <span
      data-reply-label=""
      title={`${lead}${rest}`}
      className="flex min-w-0 flex-wrap"
    >
      <span data-reply-label-cut="" className="min-w-[4.5rem] truncate">
        {lead}
      </span>
      <span id={restId} className="max-w-full truncate whitespace-pre">
        {rest}
      </span>
    </span>
  );
}
