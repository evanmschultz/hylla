// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { onPrivateCards, othersComments } from "@/modules/notices/text";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replyDesktop } from "./desktop.test-support";
import {
  cardOpening,
  HISTORY_WORD,
  KanbanCardDetail,
  lostThread,
  threadSummary,
} from "./KanbanCardDetail";
import { openOn, othersCommentsOn } from "./seen";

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
 * A line the board writes when a card is moved, pinned, recoloured, archived
 * or put under another card is the card's history, never its thread: the
 * developer never wanted it there. The opened card keeps it in a fold of its
 * own after the thread, closed until opened, and it counts for nothing.
 */

beforeEach(() => {
  stubDraftStorage();
  // jsdom has no layout observer; the card still runs for real.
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

const CARD = "hylla.work@main/card/history";
const AT = "2026-10-11T17:20:01Z";
const LATER = "2026-10-11T18:05:44Z";

const MOVED: KanbanEntry = {
  id: "h-move",
  kind: "board_change",
  change: { action: "moved", from: "todo", to: "doing" },
  author: "valv",
  body: "Moved to doing.",
  sent_at: AT,
};
const PINNED: KanbanEntry = {
  id: "h-pin",
  kind: "board_change",
  change: { action: "pinned" },
  author: "orch",
  body: "Pinned.",
  sent_at: LATER,
};

function boardCard(history?: KanbanEntry[]): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the board",
    column: "doing",
    branch: null,
    body: "What to ship.",
    version: "v1",
    author: "planner",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 5,
    to: ["orch"],
    sent_at: AT,
    receipts: [],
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
    ...(history === undefined ? {} : { history }),
    questions: [],
    outcomes: [],
    writers: ["planner", "builder"],
  };
}

function panel(card: KanbanFreeCard): HTMLElement {
  const d = replyDesktop(vi.fn());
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
  return screen.getByTestId("kanban-card-detail");
}

const historyButton = (scope: HTMLElement) =>
  within(scope).queryByRole("button", { name: /history/i });

describe("an open card's history", () => {
  it("is named by one word, kept in one place", () => {
    expect(HISTORY_WORD).toBe("History");
  });

  it("stays out of the thread: the thread holds what people wrote", () => {
    const card = panel(boardCard([MOVED, PINNED]));
    expect(
      within(card).getByRole("heading", { name: "Comments (1)" }),
    ).toBeTruthy();
    const thread = within(card).getByTestId("kanban-thread");
    expect(thread.textContent).not.toContain("Moved to doing.");
    expect(thread.textContent).not.toContain("Pinned.");
    expect(thread.querySelectorAll("[data-entry-id]")).toHaveLength(1);
  });

  it("is a fold after the thread, closed at first, its count in its name", () => {
    const card = panel(boardCard([MOVED, PINNED]));
    const button = within(card).getByRole("button", {
      name: "Show history, 2 changes",
    });
    expect(button.tagName).toBe("BUTTON");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    const body = document.getElementById(
      button.getAttribute("aria-controls") ?? "",
    );
    expect(body).not.toBeNull();
    expect(body?.hidden).toBe(true);
    expect(
      within(card).getByRole("heading", { name: "History (2)" }),
    ).toBeTruthy();
    // After the thread, never inside it or above it.
    const thread = within(card).getByTestId("kanban-thread");
    const history = within(card).getByTestId("kanban-history");
    expect(thread.contains(history)).toBe(false);
    expect(
      thread.compareDocumentPosition(history) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // The bar is the shared fold, a touch target tall.
    const bar = button.closest("[data-fold-bar]");
    expect(bar?.className).toContain("min-h-(--touch-target)");
  });

  it("opens to each change, oldest first: who, what and when", () => {
    const card = panel(boardCard([MOVED, PINNED]));
    fireEvent.click(
      within(card).getByRole("button", { name: "Show history, 2 changes" }),
    );
    const button = within(card).getByRole("button", {
      name: "Hide history, 2 changes",
    });
    expect(button.getAttribute("aria-expanded")).toBe("true");
    const list = within(card).getByTestId("kanban-history");
    expect(list.hidden).toBe(false);
    const lines = [...list.querySelectorAll("[data-history-id]")];
    expect(lines.map((l) => l.getAttribute("data-history-id"))).toEqual([
      "h-move",
      "h-pin",
    ]);
    expect(lines[0].textContent).toContain("valv");
    expect(lines[0].textContent).toContain("Moved to doing.");
    expect(lines[0].querySelector("time")?.getAttribute("dateTime")).toBe(AT);
    expect(lines[1].textContent).toContain("orch");
    expect(lines[1].textContent).toContain("Pinned.");
    expect(lines[1].querySelector("time")?.getAttribute("dateTime")).toBe(
      LATER,
    );
    // Each keeps its details, as every entry on the card does.
    expect(
      within(lines[0] as HTMLElement).getByRole("button", {
        name: "Details of move by valv: Moved to doing.",
      }),
    ).toBeTruthy();
  });

  it("says one change as one", () => {
    const card = panel(boardCard([MOVED]));
    expect(
      within(card).getByRole("button", { name: "Show history, 1 change" }),
    ).toBeTruthy();
    expect(
      within(card).getByRole("heading", { name: "History (1)" }),
    ).toBeTruthy();
  });

  it.each([
    ["absent", undefined],
    ["empty", []],
  ] as const)("is not drawn when the card's history is %s", (_, history) => {
    const card = panel(boardCard(history === undefined ? undefined : []));
    expect(historyButton(card)).toBeNull();
    expect(within(card).queryByTestId("kanban-history")).toBeNull();
  });

  it("is not drawn while the card's thread is on its way", () => {
    const card = panel({
      ...boardCard([MOVED]),
      thread_held: false,
    });
    expect(within(card).getByTestId("kanban-thread-loading")).toBeTruthy();
    expect(historyButton(card)).toBeNull();
  });
});

describe("a card's history counts for nothing", () => {
  it("in the line counting what is on the card", () => {
    expect(threadSummary(boardCard([MOVED, PINNED]))).toBe(
      "On it now: 1 comment.",
    );
    expect(threadSummary({ ...boardCard([MOVED, PINNED]), comments: [] })).toBe(
      "On it now: none of these.",
    );
  });

  it("in what the card opens on", () => {
    const only = { ...boardCard([MOVED, PINNED]), comments: [], body: "" };
    const opening = cardOpening(only);
    expect(opening.lastComment).toBeNull();
    expect(opening.on).not.toBe("comment");
  });

  it("in what is unread on the card, and in the bell's comments", () => {
    const card = boardCard([MOVED, PINNED]);
    expect(othersCommentsOn(card)).toEqual(["c-builder"]);
    expect(openOn(card)).toEqual(["c-builder"]);
    const board: KanbanBoard = {
      columns: [{ name: "doing", position: 0, private: true }],
      runs: [],
      cards: [],
      free_cards: [card],
    };
    expect(othersComments(board).map((c) => c.id)).toEqual(["c-builder"]);
    expect([...onPrivateCards(board)]).toEqual(["c-builder"]);
  });

  it("in whether a card's thread was lost: a read without its history keeps it", () => {
    const held = boardCard([MOVED, PINNED]);
    const listed = { ...boardCard(), thread_held: false };
    expect(lostThread(held, listed)).toBe(false);
  });
});
