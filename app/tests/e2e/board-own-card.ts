import type { Page, TestInfo } from "@playwright/test";
import seedBoard from "../../../fixtures/e2e-seed-board.json" with {
  type: "json",
};
import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ownStamp } from "./board-own-column";
import { workWrite, workWrites } from "./work-writes";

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

/** A seeded question card, copied for one test. */
export interface OwnSeedCopy {
  id: string;
  title: string;
  column: string;
  questions: { answers: unknown[] }[];
}

/**
 * A copy of a seeded question card that only this test types on. The seeded
 * card is shared by every test at its size, in both engines, and a draft
 * follows the person across browsers: another test's clear empties this box,
 * and another test's words come back in it.
 *
 * Not the seed's shape, so a test that measures the room above the question or
 * names the header's keys uses {@link measureCard}. The seed writes to the work
 * graph directly: its card is an agent's, goes to no one, has no text and waits
 * on the person. The person's route is the only one that takes no text, and so
 * this card is the person's, which adds "Edit title and text", and goes to the
 * declared defaults, which adds a delivery line. An agent's route refuses blank
 * text, and blanking it later adds a line to the thread. It sits in Backlog, so
 * its header says that and not "In Waiting on you".
 *
 * A card's own agent asks with no separate title, so the text's first line is
 * the question's headline. Its title stays the seed's: a test may depend on how
 * that title wraps.
 */
export async function ownSeedCopy(
  page: Page,
  info: TestInfo,
  seedKey: string,
): Promise<OwnSeedCopy> {
  const seeded = seedBoard.cards.find((c) => c.key === seedKey);
  if (seeded === undefined) throw new Error(`the seed declares no ${seedKey}`);
  const key = `e2e-own-${ownStamp(info)}`.toLowerCase();
  const column = "backlog";
  const res = await page.request.post(`${BACKEND_URL}/card_create`, {
    data: { key, title: seeded.title, body: "", column },
  });
  if (!res.ok())
    throw new Error(
      `POST /card_create for ${key} answered ${res.status()}: ${await res.text()}`,
    );
  const made = (await res.json()) as { node_id: string };
  workWrites(
    [
      [
        "hylla_card_ask",
        { card_id: key, agent_id: ORCH, body: seeded.questions[0].body },
      ],
    ],
    { cardKey: key, agentId: ORCH },
  );
  return {
    id: made.node_id,
    title: seeded.title,
    column,
    questions: [{ answers: [] }],
  };
}

/** {@link ownSeedCopy} of the long question card seeded for this project's size. */
export function ownLongCard(page: Page, info: TestInfo): Promise<OwnSeedCopy> {
  const viewport = info.project.use.viewport;
  if (viewport == null) throw new Error("the project declares no viewport");
  const size = `${viewport.width}x${viewport.height}`;
  const seeded = seedBoard.cards.find(
    (c) => c.key.startsWith("e2e-long-") && c.key.endsWith(`-${size}`),
  );
  if (seeded === undefined)
    throw new Error(`the seed declares no long card for ${size}`);
  return ownSeedCopy(page, info, seeded.key);
}

/**
 * The card seeded for one layout case in this project, keyed
 * `e2e-measure-<what>-<project>`, in the seed's exact shape. Each project and
 * each case has its own, because a draft follows the person across browsers
 * and the cases run side by side: two sharing one card would type into, and
 * clear, each other's box. Its drafts are cleared for a retry, which finds
 * the words the failed attempt left.
 */
export async function measureCard(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<OwnSeedCopy> {
  const key = `e2e-measure-${what}-${info.project.name}`;
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  if (!res.ok())
    throw new Error(
      `GET /kanban_board answered ${res.status()}: ${await res.text()}`,
    );
  const board = (await res.json()) as { free_cards: OwnSeedCopy[] };
  const card = board.free_cards.find((c) => c.id.endsWith(`/${key}`));
  if (card === undefined)
    throw new Error(`no card seeded as ${key}; run with --seed-board`);
  if (card.questions[0].answers.length > 0)
    throw new Error(`${key} is answered; the spec never answers it`);
  await clearCardDrafts(page.request, card.id);
  return card;
}
