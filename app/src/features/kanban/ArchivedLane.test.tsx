// @vitest-environment jsdom

import type { KanbanArchivedPage, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ArchivedLane } from "./ArchivedLane";
import { desktop } from "./desktop.test-support";

function archived(n: number): KanbanFreeCard {
  return {
    id: `hylla.work@main/card/old-${n}`,
    title: `Old card ${n}`,
    column: "done",
    branch: null,
    body: "",
    version: `v${n}`,
    author: "orchestrator",
    created_seq: n,
    topped_seq: n,
    updated_seq: n,
    comments: [],
    questions: [],
    outcomes: [],
    archived: true,
    thread_held: false,
  };
}

/** A lane of five archived cards the desktop pages two at a time. */
function laneDesktop() {
  const lane = [1, 2, 3, 4, 5].map(archived);
  return desktop({
    hylla_kanban_archived: (args) => {
      const cursor = (args.request as { cursor: string | null }).cursor;
      const from = cursor === null ? 0 : Number(cursor);
      const page: KanbanArchivedPage = {
        at: 9,
        cards: lane.slice(from, from + 2),
        next: from + 2 < lane.length ? String(from + 2) : null,
        total: lane.length,
      };
      return page;
    },
    hylla_card_restore: () => ({ card_id: "x", version: "v" }),
    hylla_board_archived_lane: (args) => ({
      shown: (args.request as { shown: boolean }).shown,
    }),
  });
}

describe("the Archived lane", () => {
  afterEach(() => {
    cleanup();
    clearMocks();
  });

  it("reads nothing while hidden, and showing it asks the desktop to", async () => {
    const d = laneDesktop();
    const changed = vi.fn();
    render(
      <ArchivedLane
        client={d.client}
        count={5}
        shown={false}
        onChanged={changed}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Show archived cards" }),
    );
    await waitFor(() => expect(changed).toHaveBeenCalled());
    expect(d.calls("hylla_board_archived_lane")).toEqual([
      { request: { shown: true } },
    ]);
    expect(d.calls("hylla_kanban_archived")).toEqual([]);
  });

  it("reads a page when shown, says what is left, and reads the next on asking", async () => {
    const d = laneDesktop();
    render(
      <ArchivedLane client={d.client} count={5} shown onChanged={() => {}} />,
    );
    const list = await screen.findByTestId("kanban-archived-list");
    await waitFor(() =>
      expect(within(list).getAllByRole("listitem")).toHaveLength(2),
    );
    fireEvent.click(screen.getByRole("button", { name: "Show more (3 left)" }));
    await waitFor(() =>
      expect(within(list).getAllByRole("listitem")).toHaveLength(4),
    );
    fireEvent.click(screen.getByRole("button", { name: "Show more (1 left)" }));
    await waitFor(() =>
      expect(within(list).getAllByRole("listitem")).toHaveLength(5),
    );
    expect(screen.queryByTestId("kanban-archived-more")).toBeNull();
    expect(d.calls("hylla_kanban_archived").map((a) => a.request)).toEqual([
      { cursor: null },
      { cursor: "2" },
      { cursor: "4" },
    ]);
  });

  it("puts a card back by the version it showed and says so", async () => {
    const d = laneDesktop();
    const changed = vi.fn();
    render(
      <ArchivedLane client={d.client} count={5} shown onChanged={changed} />,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Put back Old card 1" }),
    );
    await waitFor(() => expect(changed).toHaveBeenCalled());
    expect(d.calls("hylla_card_restore")).toEqual([
      {
        request: { card_id: "hylla.work@main/card/old-1", card_version: "v1" },
      },
    ]);
    expect(
      screen.getByText("Put “Old card 1” back on the board."),
    ).toBeTruthy();
  });

  it("says a refused page as an error", async () => {
    const d = desktop({
      hylla_kanban_archived: () => {
        throw "No board sync setting is declared";
      },
    });
    render(
      <ArchivedLane client={d.client} count={2} shown onChanged={() => {}} />,
    );
    expect((await screen.findByRole("alert")).textContent).toContain(
      "No board sync setting is declared",
    );
  });
});
