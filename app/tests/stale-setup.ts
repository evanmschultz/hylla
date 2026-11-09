import { expect, type FullConfig, request } from "@playwright/test";
import { BACKEND_URL } from "./e2e/backend";
import { shippedBoardSync } from "./e2e/board-sync-seed";
import { workResults } from "./e2e/work-writes";
import globalSetup from "./global-setup";

export default async function staleSetup(
  config: FullConfig,
): Promise<() => void> {
  const teardown = await globalSetup(config);
  const http = await request.newContext();
  try {
    // Longer than the case's budget: only its own removal refreshes the list.
    const [result] = workResults([
      [
        "hylla_settings_board_sync_set",
        { ...shippedBoardSync(), mark_poll_ms: 300_000 },
      ],
    ]);
    const asked = JSON.parse(result?.content?.[0]?.text ?? "null") as {
      status: string;
      card_node_id: string;
    };
    expect(asked.status).toBe("waiting_for_approval");
    const read = await http.get(`${BACKEND_URL}/kanban_board`);
    expect(read.ok()).toBe(true);
    const board = (await read.json()) as {
      free_cards: { id: string; questions: { id: string }[] }[];
    };
    const card = board.free_cards.find((c) => c.id === asked.card_node_id);
    expect(card).toBeDefined();
    const approved = await http.post(`${BACKEND_URL}/card_answer`, {
      data: {
        card_id: asked.card_node_id,
        question_id: card?.questions[0]?.id,
        decision: "approve",
        text: "Seed the stale-list test's own cadence.",
        to: ["hylla-e2e-work-writes"],
      },
    });
    expect(approved.ok(), await approved.text()).toBe(true);
    const sync = await http.get(`${BACKEND_URL}/board_sync_settings`);
    expect(sync.ok()).toBe(true);
    expect(await sync.json()).toMatchObject({ mark_poll_ms: 300_000 });
    return teardown;
  } catch (error) {
    teardown();
    throw error;
  } finally {
    await http.dispose();
  }
}
