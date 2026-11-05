import type { APIRequestContext } from "@playwright/test";
import { BACKEND_URL } from "./backend";

/**
 * The person's drafts live on the server and follow them to every device, so
 * a clear reaches any test holding the same card, in any engine: its saved
 * words leave its box too. A test that types therefore makes its own card
 * (`ownedLongCard` in `owned-long-card.ts` for a long question, or
 * `measureCard` in `board-own-card.ts` for a short one under a wrapping title).
 * {@link clearCardDrafts} is for a test that needs a seeded card's box empty:
 * one that only measures a card the whole run shares, or one holding a seeded
 * card no other test types on.
 *
 * Through the routes the app itself calls, never a store of the test's own:
 * a clear the server refuses is a failure to say, not to step around.
 */

/** Which draft: the card's comment, or its answer to one question. */
interface DraftTarget {
  card_id: string;
  question_id?: string;
}

/** A draft as `POST /draft_get` answers it (`hylla_fe_api::drafts::KanbanDraft`). */
interface KanbanDraft {
  text: string;
  version: string;
}

/** What `POST /draft_clear` did (`hylla_fe_api::drafts::DraftClearOutcome`). */
type DraftClearOutcome =
  | { outcome: "cleared" }
  | { outcome: "stale"; current?: KanbanDraft };

interface BoardCard {
  id: string;
  questions: { id: string }[];
}

/** How a failure names the draft: its card, its target and how its text starts. */
function named(target: DraftTarget, text?: string): string {
  const which =
    target.question_id === undefined
      ? "the comment draft"
      : `the answer draft to question ${target.question_id}`;
  const start =
    text === undefined
      ? ""
      : `, text starting ${JSON.stringify(text.slice(0, 60))}`;
  return `${which} on card ${target.card_id}${start}`;
}

async function post<T>(
  request: APIRequestContext,
  route: string,
  body: Record<string, unknown>,
  what: string,
): Promise<T> {
  const res = await request.post(`${BACKEND_URL}${route}`, { data: body });
  if (!res.ok())
    throw new Error(
      `POST ${route} for ${what} answered ${res.status()}: ${await res.text()}`,
    );
  return (await res.json()) as T;
}

async function draftOf(
  request: APIRequestContext,
  target: DraftTarget,
): Promise<KanbanDraft | null> {
  return post<KanbanDraft | null>(
    request,
    "/draft_get",
    { ...target },
    named(target),
  );
}

/**
 * Removes the person's comment draft and every answer draft on `cardId`, each
 * over the version just read, then reads them all again. Throws, naming the
 * draft, on any refused or stale clear, any answer that is not 2xx, and any
 * draft still there afterwards.
 */
export async function clearCardDrafts(
  request: APIRequestContext,
  cardId: string,
): Promise<void> {
  const res = await request.get(`${BACKEND_URL}/kanban_board`);
  if (!res.ok())
    throw new Error(
      `GET /kanban_board answered ${res.status()}: ${await res.text()}`,
    );
  const board = (await res.json()) as { free_cards: BoardCard[] };
  const card = board.free_cards.find((c) => c.id === cardId);
  if (card === undefined)
    throw new Error(
      `card ${cardId} is not on the board, so its drafts cannot be cleared`,
    );
  const targets: DraftTarget[] = [
    { card_id: cardId },
    ...card.questions.map((q) => ({ card_id: cardId, question_id: q.id })),
  ];
  for (const target of targets) {
    const draft = await draftOf(request, target);
    if (draft === null) continue;
    const what = named(target, draft.text);
    const done = await post<DraftClearOutcome>(
      request,
      "/draft_clear",
      { ...target, base: draft.version },
      what,
    );
    if (done.outcome !== "cleared")
      throw new Error(
        `POST /draft_clear did not clear ${what}: ${JSON.stringify(done)}`,
      );
  }
  for (const target of targets) {
    const left = await draftOf(request, target);
    if (left !== null)
      throw new Error(
        `${named(target, left.text)} is still there after clearing`,
      );
  }
}
