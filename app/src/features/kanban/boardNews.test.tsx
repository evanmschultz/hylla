// @vitest-environment jsdom

import { sharedBoardReader } from "@/lib/boardReader";
import {
  answerBoardRead,
  NOT_A_BOARD_READ,
} from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boardNewsCount, useBoardNews } from "./boardNews";
import { markSeen } from "./seen";

// The board reader and Hylla's own client run for real; only the desktop
// answers, through Tauri's own IPC mock. Installed before any module loads.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

const card = (
  key: string,
  extra: Partial<KanbanFreeCard> = {},
): KanbanFreeCard => ({
  id: `hylla.work@main/card/${key}`,
  title: `Card ${key}`,
  column: "backlog",
  branch: null,
  body: "",
  version: `${key}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...extra,
});
const question = (id: string, answered = false) => ({
  id,
  author: "orchestrator",
  title: "Which?",
  body: "",
  caused_by: null,
  answers: answered
    ? [{ id: `${id}-a`, author: "developer", body: "This one." }]
    : [],
});
const boardOf = (...cards: KanbanFreeCard[]): KanbanBoard => ({
  columns: [{ name: "backlog", position: 0 }],
  runs: [],
  cards: [],
  free_cards: cards,
});

describe("the count on the phone's Board item", () => {
  it("counts cards holding a question or another's comment this reader has not seen", () => {
    const board = boardOf(
      card("a", { questions: [question("qa")] }),
      card("b", {
        comments: [{ id: "cb", author: "orchestrator", body: "A note." }],
      }),
      // His own comment, and an answered question, are not news.
      card("c", {
        comments: [{ id: "cc", author: "developer", body: "Mine." }],
        questions: [question("qc", true)],
      }),
      // Two new things on one card are one card to look at.
      card("d", { questions: [question("qd1"), question("qd2")] }),
    );
    expect(boardNewsCount(board, new Set(), new Set())).toBe(3);
    expect(boardNewsCount(board, new Set(["qa", "cb"]), new Set())).toBe(1);
    expect(boardNewsCount(null, new Set(), new Set())).toBe(0);
  });
});

describe("going to the board clears the count, and only the count", () => {
  let board: KanbanBoard;
  beforeEach(() => {
    stubDraftStorage();
    board = boardOf(card("a", { questions: [question("qa")] }));
    let mark = 0;
    mockWindows("main");
    mockIPC((cmd, args) => {
      switch (cmd) {
        case "hylla_kanban_board_mark":
          mark += 1;
          return { mark: String(mark) };
        default: {
          const read = answerBoardRead(cmd, args, board);
          if (read !== NOT_A_BOARD_READ) return read;
          throw `the test's desktop has no ${cmd}`;
        }
      }
    });
  });
  afterEach(() => {
    cleanup();
    clearMocks();
  });

  it("reads zero on the board, stays cleared after, and counts what arrives later", async () => {
    const { result, rerender } = renderHook(
      ({ onBoard }) => useBoardNews(true, onBoard),
      { initialProps: { onBoard: false } },
    );
    await waitFor(() => expect(result.current).toBe(1));

    rerender({ onBoard: true });
    expect(result.current).toBe(0);
    rerender({ onBoard: false });
    // The card still wears its own bubble until it is opened: only the bar's
    // count was cleared, not what the reader has seen.
    expect(result.current).toBe(0);

    board = boardOf(
      card("a", { questions: [question("qa")] }),
      card("b", { questions: [question("qb")] }),
    );
    await waitFor(() => expect(result.current).toBe(1), { timeout: 4000 });

    // Opening the card sees it, which also takes it off the count.
    act(() => markSeen(["qb"]));
    expect(result.current).toBe(0);
  });

  it("counts at once when it starts after the board was read and nothing changed since", async () => {
    // The mark holds still: the board read before the count started is the
    // board now, and no later write will move the mark to read it again.
    board = boardOf(card("late", { questions: [question("q-late")] }));
    mockIPC((cmd, args) => {
      if (cmd === "hylla_kanban_board_mark") return { mark: "still" };
      const read = answerBoardRead(cmd, args, board);
      if (read !== NOT_A_BOARD_READ) return read;
      throw `the test's desktop has no ${cmd}`;
    });
    await sharedBoardReader().read();

    const { result } = renderHook(() => useBoardNews(true, false));
    await waitFor(() => expect(result.current).toBe(1));
  });

  it("a pairing's end forgets what the count was cleared of", async () => {
    const first = renderHook(({ onBoard }) => useBoardNews(true, onBoard), {
      initialProps: { onBoard: true },
    });
    await waitFor(() =>
      expect(sharedBoardReader().current.board).not.toBeNull(),
    );
    first.rerender({ onBoard: false });
    expect(first.result.current).toBe(0);
    first.unmount();

    endPairing();

    // The ids cleared were the old computer's; the next board counts afresh.
    const next = renderHook(() => useBoardNews(true, false));
    await waitFor(() => expect(next.result.current).toBe(1));
  });

  it("reads nothing while not enabled, as on the desktop", async () => {
    const { result } = renderHook(() => useBoardNews(false, false));
    await new Promise((r) => setTimeout(r, 50));
    expect(result.current).toBe(0);
  });
});
