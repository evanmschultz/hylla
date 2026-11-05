import type { Page, TestInfo } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ownStamp } from "./board-own-column";
import { workWrite } from "./work-writes";

/** The orchestrator every card a spec makes for itself is written by. */
export const ORCH = "e2e-orchestrator";

/** A card a test made for itself: its key, its node id and its title. */
export interface OwnCard {
  key: string;
  id: string;
  title: string;
}

/**
 * A card only this test reads or changes, made through the product's own
 * tools. A seeded card is single-use: once one run moved, archived or deleted
 * it, a second run finds nothing, so a repeat or a retry fails for no fault
 * of the app. The title carries the stamp too, so no other card on the shared
 * board answers to it.
 */
export function ownCard(
  info: TestInfo,
  what: string,
  card: { column: string; title: string; body: string },
): OwnCard {
  const stamp = ownStamp(info);
  const key = `e2e-${what}-${stamp}`.toLowerCase();
  const title = `${card.title} ${stamp}`;
  const made = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: card.column,
    title,
    body: card.body,
  }) as { node_id: string };
  return { key, id: made.node_id, title };
}

/** A seeded question card as the board reads it back. */
export interface SeededCard {
  id: string;
  questions: { answers: unknown[] }[];
}

/**
 * The card seeded for one layout case in this project, keyed
 * `e2e-measure-<what>-<project>`, in the seed's exact shape. Each project and
 * each case has its own, because a draft follows the person across browsers
 * and the cases run side by side: two sharing one card would type into, and
 * clear, each other's box. Its drafts are cleared for a retry, which finds
 * the words the failed attempt left. Long-question cases use
 * `ownedLongCard` (`owned-long-card.ts`) instead.
 */
export async function measureCard(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<SeededCard> {
  const key = `e2e-measure-${what}-${info.project.name}`;
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  if (!res.ok())
    throw new Error(
      `GET /kanban_board answered ${res.status()}: ${await res.text()}`,
    );
  const board = (await res.json()) as { free_cards: SeededCard[] };
  const card = board.free_cards.find((c) => c.id.endsWith(`/${key}`));
  if (card === undefined)
    throw new Error(`no card seeded as ${key}; run with --seed-board`);
  if (card.questions[0].answers.length > 0)
    throw new Error(`${key} is answered; the spec never answers it`);
  await clearCardDrafts(page.request, card.id);
  return card;
}
