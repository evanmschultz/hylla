// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";

// The test desktop's board mark is what tells every page's reader that the
// board changed. Moved by a poll alone, it lets a wrong read be put right by
// a later poll no write caused, and hides the defect a test is there to find.

afterEach(() => clearMocks());

const TARGET = { card_id: "hylla.work@main/card/mark" };

function withDrafts() {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
    hylla_card_comment: () => ({ node_id: "hylla.work@main/comment/mark" }),
  });
  const mark = async () => (await d.client.kanbanBoardMark()).mark;
  return { board, d, mark };
}

describe("the test desktop's board mark", () => {
  it("stays where it was over polls with nothing written", async () => {
    const { mark } = withDrafts();
    const first = await mark();
    expect(await mark()).toBe(first);
    expect(await mark()).toBe(first);
    expect(await mark()).toBe(first);
  });

  it("stays where it was over reads of the board, a card's draft and the mark", async () => {
    const { d, mark } = withDrafts();
    const first = await mark();
    await d.client.kanbanBoard();
    await d.client.kanbanDraftGet(TARGET);
    await d.client.kanbanBoardMark();
    expect(await mark()).toBe(first);
  });

  it("moves once for a write through the desktop, then rests", async () => {
    const { d, mark } = withDrafts();
    const first = await mark();
    await d.client.kanbanCardComment(TARGET.card_id, "k1", "Words", [], []);
    expect(d.calls("hylla_card_comment")).toHaveLength(1);
    const moved = await mark();
    expect(moved).not.toBe(first);
    expect(await mark()).toBe(moved);
  });

  it("moves once for a write the test makes as another device would, then rests", async () => {
    const { d, mark } = withDrafts();
    const first = await mark();
    d.wrote();
    const moved = await mark();
    expect(moved).not.toBe(first);
    expect(await mark()).toBe(moved);
  });

  it("moves for a draft the board took, and not for one it refused", async () => {
    const { board, d, mark } = withDrafts();
    const first = await mark();
    const saved = await d.client.kanbanDraftSave(
      TARGET,
      { text: "Kept", to: [], links: [] },
      null,
    );
    expect(saved.outcome).toBe("saved");
    const moved = await mark();
    expect(moved).not.toBe(first);
    // Over a version the board no longer has: refused, nothing written.
    const stale = await d.client.kanbanDraftSave(
      TARGET,
      { text: "Over an old read", to: [], links: [] },
      null,
    );
    expect(stale.outcome).toBe("stale");
    expect(await mark()).toBe(moved);
    expect(board.read(TARGET)?.text).toBe("Kept");
  });

  it("passes a refused draft through as the desktop answers it, and moves no mark", async () => {
    const refusal = {
      outcome: "refused",
      kind: "bad_link",
      message: "A link in this draft could not be kept, so it was not saved.",
    };
    const d = desktop({
      hylla_kanban_board: () => emptyBoard(),
      hylla_draft_save: () => refusal,
    });
    const first = (await d.client.kanbanBoardMark()).mark;
    const out = await d.client.kanbanDraftSave(
      TARGET,
      { text: "Refused", to: [], links: [] },
      null,
    );
    expect(out).toEqual(refusal);
    expect((await d.client.kanbanBoardMark()).mark).toBe(first);
  });

  it("moves for what another device writes in the draft store: a draft, its removal, an archive", async () => {
    const { board, mark } = withDrafts();
    let last = await mark();
    const changes = [
      () => board.put(TARGET, "The phone's words"),
      () => board.deleteDraft(TARGET),
      () => {
        board.archived = true;
      },
    ];
    for (const change of changes) {
      change();
      const now = await mark();
      expect(now).not.toBe(last);
      expect(await mark()).toBe(now);
      last = now;
    }
  });
});
