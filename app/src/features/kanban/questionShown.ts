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

/** A card as a question is drawn against it. */
export interface CardWords {
  title: string;
  body: string | null;
  /** Every question on the card; absent where only one is at hand. */
  questions?: readonly KanbanQuestion[];
}

/** The card's text as its own question repeats it. */
const wordsOf = (card: CardWords) =>
  card.body?.trim() ? card.body : card.title;

/** Whether a question says again what its card's header or Details say. */
function repeatsTheCard(q: KanbanQuestion, card: CardWords): boolean {
  if (q.error) return false;
  const { headline, detail } = questionText(q);
  const body = wordsOf(card);
  return (
    sameWords(headline, card.title) ||
    sameWords(detail, body) ||
    (q.title === null && sameWords(q.body, body))
  );
}

/**
 * Whether `question` is the one drawn without the words it shares with its
 * card. Only one question is, so another in the same words keeps its own and
 * is never taken for it. Of the questions the card raised (a card that went
 * back to waiting may keep several) it is the first still open, else the
 * first; on a card that raised none, the first that repeats the card.
 */
function standsForTheCard(question: KanbanQuestion, card: CardWords): boolean {
  const all = card.questions ?? [question];
  const raised = all.filter(raisedByTheCard);
  const one =
    raised.length > 0
      ? (raised.find((q) => !q.error && q.answers.length === 0) ?? raised[0])
      : card.questions?.find((q) => repeatsTheCard(q, card));
  return one?.id === question.id;
}

/**
 * What of a question is drawn, given its card (DL-521 item 11). The one
 * question that stands for the card repeats its header and Details, so loses
 * the words it shares and is named by the card's title. Any other question
 * keeps its own words, whatever they are.
 */
export function questionShown(
  question: KanbanQuestion,
  card: CardWords,
): { headline: string | null; detail: string | null } {
  if (question.error) return { headline: null, detail: null };
  const { headline, detail } = questionText(question);
  const body = wordsOf(card);
  const own = standsForTheCard(question, card);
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
  card: CardWords,
): string {
  const { headline } = questionShown(question, card);
  return headline === null ? card.title : plainWords(headline);
}
