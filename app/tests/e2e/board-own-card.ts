import type { TestInfo } from "@playwright/test";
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
