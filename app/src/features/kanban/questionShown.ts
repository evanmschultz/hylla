import type { KanbanQuestion } from "@/lib/hylla";
import { plainWords } from "@/modules/markdown/plainWords";
import { questionText } from "./board";

/** Whether two pieces of card text say the same thing, spacing aside. */
function sameWords(a: string | null, b: string | null): boolean {
  return a !== null && b !== null && a.trim() !== "" && a.trim() === b.trim();
}

/**
 * Raised by the card from its own words, as the backend says. One that does
 * not say is read by the id: `ask_about_card` in hylla-work keys its question
 * `card-<card uuid>`; a question asked of the card has a bare uuid key.
 */
export const raisedByTheCard = (q: KanbanQuestion): boolean =>
  q.raised_by_card ?? /\/question\/card-[^/]+$/.test(q.id);

/**
 * What of a question is drawn, given its card (DL-521 item 11). The card's own
 * question repeats its header and Details, so has no `headline` and is named
 * by the card's title. Any other question keeps its own words, whatever they
 * are.
 */
export function questionShown(
  question: KanbanQuestion,
  card: { title: string; body: string | null },
): { headline: string | null; detail: string | null } {
  if (question.error) return { headline: null, detail: null };
  const { headline, detail } = questionText(question);
  const body = card.body?.trim() ? card.body : card.title;
  const own = raisedByTheCard(question);
  if (own && question.title === null && sameWords(question.body, body)) {
    return { headline: null, detail: null };
  }
  return {
    headline: own && sameWords(headline, card.title) ? null : headline,
    detail: own && sameWords(detail, body) ? null : detail,
  };
}

/** A question's title as the card shows it: its heading, or the card's title. */
export function questionTitle(
  question: KanbanQuestion,
  card: { title: string; body: string | null },
): string {
  const { headline } = questionShown(question, card);
  return headline === null ? card.title : plainWords(headline);
}
