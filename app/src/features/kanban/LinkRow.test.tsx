// @vitest-environment jsdom

import type { KanbanFreeCard, KanbanLink } from "@/lib/hylla";
import { cleanup, fireEvent, render, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LinkOpenerContext } from "./CardText";
import { LinkRow, LinkRowContext, type LinkRowHost } from "./LinkRow";

afterEach(cleanup);

/**
 * A link to a card the board no longer shows (archived) names that card by
 * the title its link carries, and opens as a link to a card on the board
 * does. With no title it stays words, with nothing to press.
 */

const HERE = "hylla.work@main/card/here";
const THERE = "hylla.work@main/card/there";
const ARCHIVED = "hylla.work@main/card/archived";
const GONE = "hylla.work@main/card/gone";

function card(id: string, title: string): KanbanFreeCard {
  return {
    id,
    title,
    column: "backlog",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
  };
}

const LINKS: KanbanLink[] = [
  { key: "c1", target: { kind: "card", id: THERE } },
  { key: "c2", target: { kind: "card", id: ARCHIVED, title: "Alpha" } },
  { key: "c3", target: { kind: "card", id: GONE } },
];

function drawRow() {
  const here = card(HERE, "Here");
  const host: LinkRowHost = {
    card: here,
    board: [here, card(THERE, "There")],
    status: { kind: "none" },
  };
  const pressed: string[] = [];
  const opener = vi.fn((link: KanbanLink) =>
    link.target.kind === "card"
      ? () => pressed.push((link.target as { id: string }).id)
      : null,
  );
  const view = render(
    <LinkOpenerContext.Provider value={opener}>
      <LinkRowContext.Provider value={host}>
        <LinkRow links={LINKS} of="comment" />
      </LinkRowContext.Provider>
    </LinkOpenerContext.Provider>,
  );
  const row = view.getByRole("list", { name: "Links in this comment" });
  return { row, pressed };
}

describe("a link row's link to a card off the board", () => {
  it("is named by its link's title and opens that card as an on-board one does", () => {
    const { row, pressed } = drawRow();
    fireEvent.click(within(row).getByRole("link", { name: "There" }));
    fireEvent.click(within(row).getByRole("link", { name: "Alpha" }));
    expect(pressed).toEqual([THERE, ARCHIVED]);
  });

  it("with no title says it is not on the board, with nothing to press", () => {
    const { row } = drawRow();
    const gone = within(row).getByText("A card not on the board");
    expect(gone.closest("a, button, [role=link]")).toBeNull();
    expect(within(row).getAllByRole("link")).toHaveLength(2);
  });
});
