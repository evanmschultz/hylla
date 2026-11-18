/** An open question as the reply box's label may name it. */
export interface NamedQuestion {
  id: string;
  /** Its heading as a reader sees it, or the card's title for the card's own. */
  title: string;
  author: string;
  /** When it was asked, as its own line shows it; `null` where not kept. */
  time: string | null;
}

/**
 * The reply box's label for the question it answers: the question's title,
 * then the least of who asked it and when that tells it apart from every other
 * open question on the card. `lead` may be cut short to fit its line; `rest`
 * is what sets it apart, so it is never cut.
 */
export function replyLabel(
  question: NamedQuestion,
  open: readonly NamedQuestion[],
): { lead: string; rest: string } {
  const lead = `Your reply to: ${question.title}`;
  const others = open.filter(
    (q) => q.id !== question.id && q.title.trim() === question.title.trim(),
  );
  if (others.length === 0) return { lead, rest: "" };
  const asked = ` · asked by ${question.author}`;
  if (!others.some((q) => q.author === question.author))
    return { lead, rest: asked };
  return {
    lead,
    rest: question.time === null ? asked : `${asked} · ${question.time}`,
  };
}
