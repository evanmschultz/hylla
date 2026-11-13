// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { unfold } from "./cardOpening.test-support";
import { replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * Items 3 and 4 of card 2b257405: the card says who made it, and every entry
 * on it (the card, a comment, a question, a reply, a move) has its details on
 * request.
 */

beforeEach(() => {
  stubDraftStorage();
  // jsdom has no layout observer; the card and its note still run for real.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/details";
const AT = "2026-10-11T17:20:01Z";

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the board",
    column: "todo",
    branch: null,
    body: "What to ship.",
    version: "v1",
    author: "planner",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 5,
    to: ["orch"],
    sent_at: AT,
    receipts: [{ to: "orch", stage: "delivered", at: AT }],
    comments: [
      {
        id: "c-builder",
        kind: "comment",
        author: "builder",
        body: "Built it.",
        to: ["orch"],
        sent_at: AT,
      },
    ],
    history: [
      {
        id: "c-move",
        kind: "board_change",
        change: { action: "moved", from: "todo", to: "doing" },
        author: "valv",
        body: "Moved to doing.",
      },
    ],
    questions: [
      {
        id: "q-1",
        author: "orch",
        title: "Which colour?",
        body: "Which colour?",
        caused_by: null,
        answers: [
          {
            id: "a-1",
            kind: "answer",
            author: "developer",
            body: "Blue.",
            to: ["orch"],
          },
        ],
      },
    ],
    outcomes: [],
    writers: ["planner", "builder", "valv", "orch", "developer"],
  };
}

function panel(): HTMLElement {
  const d = replyDesktop(vi.fn());
  render(
    <KanbanCardDetail
      card={boardCard()}
      person="developer"
      recipientsDefault={["orch"]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  return screen.getByTestId("kanban-card-detail");
}

describe("an open card", () => {
  it("says who made it", () => {
    const card = panel();
    const by = card.querySelector("[data-card-author]");
    expect(by?.textContent).toBe("Made by planner");
  });

  it("has a details button on the card and on every entry, each named for what it is", () => {
    const card = panel();
    // Answered, the question opens folded to its line (DL-613): its reply,
    // and that reply's details, show once a person opens it.
    expect(
      within(card).queryByRole("button", {
        name: "Details of reply by developer: Blue.",
      }),
    ).toBeNull();
    unfold("question by orch", card);
    // A move is in the card's history, folded until opened.
    unfold("history, 1 change", card);
    for (const name of [
      "Details of card by planner: Ship the board",
      "Details of comment by builder: Built it.",
      "Details of move by valv: Moved to doing.",
      "Details of question by orch: Which colour?",
      "Details of reply by developer: Blue.",
    ]) {
      expect(within(card).getByRole("button", { name })).toBeTruthy();
    }
  });

  it("names two comments by one writer apart, so a buttons list tells them apart", () => {
    const d = replyDesktop(vi.fn());
    const card = boardCard();
    card.comments = [
      {
        id: "c-1",
        kind: "comment",
        author: "builder",
        body: "One.",
        sent_at: AT,
      },
      {
        id: "c-2",
        kind: "comment",
        author: "builder",
        body: "Two.",
        // A batch writes many in one second: the time cannot tell them apart.
        sent_at: AT,
      },
    ];
    render(
      <KanbanCardDetail
        card={card}
        person="developer"
        recipientsDefault={["orch"]}
        client={d.client}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    const names = within(screen.getByTestId("kanban-card-detail"))
      .getAllByRole("button", { name: /^Details of comment by builder/ })
      .map((b) => b.getAttribute("aria-label"));
    expect(names).toHaveLength(2);
    expect(new Set(names).size).toBe(2);
  });

  it("opens the card's details with its id, exact time and recipients", () => {
    const card = panel();
    fireEvent.click(
      within(card).getByRole("button", {
        name: "Details of card by planner: Ship the board",
      }),
    );
    const note = screen.getByRole("dialog", {
      name: "Details of card by planner: Ship the board",
    });
    const text = note.textContent ?? "";
    expect(text).toContain(CARD);
    expect(text).toContain(AT);
    expect(text).toContain("orch");
    expect(text).toContain("Delivered, not yet received");
  });
});
