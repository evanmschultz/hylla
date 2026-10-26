// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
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
import { DraftBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * The person's comment and answer drafts on a card are the board's as well
 * as this device's (DL-738): what another device left opens here, what is
 * typed here reaches the board with no one picked, and a send takes the
 * board's copy away. The desktop and the phone run the same boxes.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/drafts";
const QUESTION = "hylla.work@main/question/ship";
const ME = "developer";

function card(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the drafts",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: ME,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: [ME],
    to: [],
    ...over,
  };
}

function panel(shown: KanbanFreeCard, board = new DraftBoard()) {
  const d = desktop({
    ...board.answers(),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
    hylla_card_answer: () => ({
      answer_id: "hylla.work@main/answer/new",
      run_id: null,
      step_key: null,
      run_status: null,
    }),
  });
  render(
    <KanbanCardDetail
      card={shown}
      person={ME}
      recipientsDefault={[]}
      participants={["planner", ME]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  openPinnedBox();
  return { d, board };
}

const box = (form: string) =>
  within(screen.getByTestId(form)).getByRole("textbox") as HTMLTextAreaElement;

for (const build of ["desktop", "phone"] as const) {
  describe(`a comment draft on the board (${build})`, () => {
    beforeEach(() => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
    });

    it("opens what another device left in the comment box", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "Started on the other device");
      panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe(
          "Started on the other device",
        ),
      );
    });

    it("saves what is typed to the board, though no one is picked", async () => {
      const { board } = panel(card());
      await waitFor(() =>
        expect(
          within(screen.getByTestId("kanban-comment-form")).queryAllByRole(
            "button",
            { name: /^Remove / },
          ),
        ).toEqual([]),
      );
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "For no one yet" },
      });
      await waitFor(() =>
        expect(board.read({ card_id: CARD })?.text).toBe("For no one yet"),
      );
      expect(board.read({ card_id: CARD })?.to).toEqual([]);
    });
  });
}

describe("an answer draft on the board", () => {
  const asked = () =>
    card({
      author: "planner",
      writers: ["planner", ME],
      questions: [
        {
          id: QUESTION,
          author: "planner",
          title: "Ship it?",
          body: "Ship it?",
          caused_by: null,
          answers: [],
          to: [ME],
        },
      ],
    });

  it("opens what another device left in the reply box, and is the question's own", async () => {
    const board = new DraftBoard();
    board.put(
      { card_id: CARD, question_id: QUESTION },
      "Yes, once it is green",
    );
    panel(asked(), board);
    await waitFor(() =>
      expect(box("kanban-answer-form").value).toBe("Yes, once it is green"),
    );
    expect(board.read({ card_id: CARD })).toBeUndefined();
  });

  it("goes from the board once the reply is sent", async () => {
    const board = new DraftBoard();
    board.put({ card_id: CARD, question_id: QUESTION }, "Yes, ship it", [
      "planner",
    ]);
    panel(asked(), board);
    await waitFor(() =>
      expect(box("kanban-answer-form").value).toBe("Yes, ship it"),
    );
    const form = screen.getByTestId("kanban-answer-form");
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: /^Send/ }));
    });
    await waitFor(() =>
      expect(
        board.read({ card_id: CARD, question_id: QUESTION }),
      ).toBeUndefined(),
    );
  });
});

describe("a comment sent", () => {
  it("takes the board's copy away", async () => {
    const board = new DraftBoard();
    board.put({ card_id: CARD }, "Sending this", ["planner"]);
    const { d } = panel(card(), board);
    await waitFor(() =>
      expect(box("kanban-comment-form").value).toBe("Sending this"),
    );
    const form = screen.getByTestId("kanban-comment-form");
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await waitFor(() => expect(board.read({ card_id: CARD })).toBeUndefined());
    expect(d.calls("hylla_card_comment")).toHaveLength(1);
  });
});
