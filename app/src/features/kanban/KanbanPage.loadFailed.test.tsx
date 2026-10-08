// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import KanbanPage from "./KanbanPage";

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  setLinkStatus("connecting");
  vi.unstubAllGlobals();
});

const RAW = "invoke hylla_kanban_board_mark failed";
const RAW_FEED = "invoke hylla_workflow_events failed";

function failing(): HyllaClient {
  const fail = vi.fn(async () => {
    throw new Error(RAW);
  });
  return {
    kanbanBoard: fail,
    kanbanBoardMark: fail,
    workflowEvents: vi.fn(async () => {
      throw new Error(RAW_FEED);
    }),
  } as unknown as HyllaClient;
}

const CARD = "hylla.work@main/card/one";

const BOARD: KanbanBoard = {
  columns: [{ name: "backlog", position: 0 }],
  runs: [],
  cards: [],
  free_cards: [
    {
      id: CARD,
      title: "Which name?",
      column: "backlog",
      branch: null,
      body: "Pick one.",
      version: "v1",
      author: "orchestrator",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 1,
      comments: [],
      questions: [],
      outcomes: [],
    },
  ],
} as unknown as KanbanBoard;

describe("a board that cannot be read", () => {
  it("says so once, in plain words, with the backend's own words only on request", async () => {
    render(<KanbanPage client={failing()} />);
    await waitFor(() =>
      expect(screen.getByTestId("kanban-error").textContent).toContain(
        "Can't load the board or its workflow runs. Trying again.",
      ),
    );
    const alert = screen.getByTestId("kanban-error");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    // Each raw reason is there for whoever fixes it, folded until asked for.
    for (const raw of [RAW, RAW_FEED]) {
      expect(
        within(alert).getByText(new RegExp(raw)).closest("[hidden]"),
      ).not.toBeNull();
    }
  });

  it("says nothing while the phone's link is down: the link's own band says it", async () => {
    render(<KanbanPage client={failing()} />);
    await screen.findByTestId("kanban-error");
    act(() => setLinkStatus("lost"));
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-error")).toBeNull(),
    );
    expect(screen.queryByText(/invoke hylla_/)).toBeNull();
    // Back up, and the board's own failure is its to say again.
    act(() => setLinkStatus("live"));
    expect(await screen.findByTestId("kanban-error")).toBeTruthy();
  });

  it("with a card open, says it inside the card's scrolling part, never above the card", async () => {
    let up = true;
    const read = vi.fn(async () => {
      if (up) return BOARD;
      throw new Error(RAW);
    });
    const client = {
      kanbanBoard: read,
      kanbanBoardMark: read,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;
    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /Which name\?/ }),
    );
    const body = await screen.findByTestId("kanban-card-body");
    up = false;
    await waitFor(
      () =>
        expect(
          within(body).getByTestId("kanban-card-load-error").textContent,
        ).toContain("Can't load the board. Trying again."),
      { timeout: 15_000 },
    );
    expect(screen.queryByTestId("kanban-error")).toBeNull();
  }, 20_000);
});
