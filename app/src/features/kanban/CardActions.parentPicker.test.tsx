// @vitest-environment jsdom

/**
 * What the open card's actions cost while the "Put under" picker is closed.
 * Its list holds a row for nearly every card on the board, so it is worked
 * out only while the picker shows: a poll or a draft save that redraws the
 * open card does not look for parent choices, however many cards the board
 * holds. The page, its reads and Hylla's own client run for real.
 */

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { requestQuestion } from "@/lib/questionLink";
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
import { pickCardAction } from "./cardActions.test-support";
import { desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";
import { openPinnedBox } from "./pinnedBox.test-support";

/** How many times the picker's choices were worked out. */
const looked = vi.hoisted(() => ({ choices: 0 }));

vi.mock("./board", async (importOriginal) => {
  const real = await importOriginal<typeof import("./board")>();
  return {
    ...real,
    parentChoices: (...args: Parameters<typeof real.parentChoices>) => {
      looked.choices += 1;
      return real.parentChoices(...args);
    },
  };
});

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  vi.useFakeTimers({ shouldAdvanceTime: true });
});
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const POLL = TEST_BOARD_SYNC.mark_poll_ms;
const CARDS = 300;
const COLUMNS = ["backlog", "ready", "running"];
/** The open card: first of its group of ten, so nine cards sit under it. */
const OPEN = 150;
const id = (i: number) => `hylla.work@main/card/k${i}`;

function comment(n: number): KanbanEntry {
  return {
    id: `hylla.work@main/comment/c${n}`,
    author: "lead",
    body: `Comment ${n}.`,
    to: ["developer"],
    sent_at: new Date(Date.UTC(2026, 10, 1, 9, n)).toISOString(),
  };
}

/** Card `i`: in groups of ten, each card after the first is under the one before. */
function card(i: number, comments: number): KanbanFreeCard {
  return {
    id: id(i),
    title: `Card ${i}`,
    column: COLUMNS[i % COLUMNS.length],
    branch: null,
    body: "",
    version: `v${i}-${comments}`,
    author: "orchestrator",
    created_seq: i + 1,
    topped_seq: i + 1,
    updated_seq: i + 1,
    comments: Array.from({ length: comments }, (_, n) => comment(n + 1)),
    questions: [],
    outcomes: [],
    ...(i % 10 === 0 ? {} : { parent: id(i - 1) }),
  };
}

async function openOnBigBoard() {
  let comments = 2;
  const board = (): KanbanBoard => ({
    columns: COLUMNS.map((name, position) => ({ name, position })),
    runs: [],
    cards: [],
    free_cards: Array.from({ length: CARDS }, (_, i) =>
      card(i, i === OPEN ? comments : 0),
    ),
    person: "developer",
    recipients_default: ["lead"],
  });
  const d = desktop({ hylla_kanban_board: () => board() });
  render(<KanbanPage client={d.client} />);
  await screen.findByTestId("kanban-board");
  act(() => requestQuestion(id(OPEN), "card"));
  const detail = await screen.findByRole("region", { name: `Card ${OPEN}` });
  openPinnedBox();
  const form = await screen.findByTestId("kanban-comment-form");
  await act(() => vi.advanceTimersByTimeAsync(POLL * 3));
  const rows = () =>
    within(detail)
      .getByTestId("kanban-thread")
      .querySelectorAll("li[data-entry-id]").length;
  return {
    form,
    /** A poll that brings a new comment, and redraws the open card for it. */
    newComment: async () => {
      comments += 1;
      d.wrote();
      await act(() => vi.advanceTimersByTimeAsync(POLL));
      await waitFor(() => expect(rows()).toBe(comments));
      await act(async () => {});
    },
    /** One key in the comment box, then its draft save and the polls that see it. */
    draftSave: async (box: HTMLTextAreaElement, value: string) => {
      const saves = d.calls("hylla_draft_save").length;
      await act(async () => {
        fireEvent.change(box, { target: { value } });
      });
      await act(() => vi.advanceTimersByTimeAsync(POLL * 2));
      expect(d.calls("hylla_draft_save").length).toBeGreaterThan(saves);
    },
  };
}

const choiceRows = (pick: HTMLElement) =>
  within(pick)
    .queryAllByRole("button")
    .filter((b) => b.hasAttribute("data-parent-choice"));

describe(`the open card's actions on a ${CARDS}-card board`, () => {
  it("look for no parent choices while the picker is closed", async () => {
    const { form, newComment, draftSave } = await openOnBigBoard();
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;

    looked.choices = 0;
    await newComment();
    await draftSave(box, "F");
    expect(looked.choices).toBe(0);

    // Shown, the picker offers every card but the open one and the nine under it.
    await pickCardAction("Put under a card…");
    const pick = await screen.findByTestId("kanban-card-parent-pick");
    expect(choiceRows(pick)).toHaveLength(CARDS - 10);
    expect(looked.choices).toBeGreaterThan(0);

    // Closed again, it looks for none.
    fireEvent.keyDown(pick, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-parent-pick")).toBeNull(),
    );
    looked.choices = 0;
    await newComment();
    await draftSave(box, "Fj");
    expect(looked.choices).toBe(0);
  }, 30_000);

  it("opens the picker with an empty Find box each time, and gives focus back on close", async () => {
    await openOnBigBoard();
    const actions = screen.getByRole("button", { name: "Card actions" });
    await pickCardAction("Put under a card…");
    let pick = await screen.findByTestId("kanban-card-parent-pick");
    fireEvent.change(within(pick).getByLabelText("Find a card"), {
      target: { value: "Card 7" },
    });
    expect(choiceRows(pick).length).toBeLessThan(CARDS - 10);
    fireEvent.keyDown(pick, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-parent-pick")).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(actions));

    await pickCardAction("Put under a card…");
    pick = await screen.findByTestId("kanban-card-parent-pick");
    expect(
      (within(pick).getByLabelText("Find a card") as HTMLInputElement).value,
    ).toBe("");
    expect(choiceRows(pick)).toHaveLength(CARDS - 10);
  }, 30_000);
});
