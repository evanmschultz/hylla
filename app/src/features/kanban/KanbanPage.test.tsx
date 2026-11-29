// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard } from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import {
  pendingQuestion,
  requestQuestion,
  settleQuestion,
  useOpenBoardOnLinkedQuestion,
} from "@/lib/questionLink";
import { roleOf } from "@/styles/textRole.test-support";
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
import { answering } from "./boardSearch.test-support";
import { pickCardAction } from "./cardActions.test-support";
import { desktop, type TestDesktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";
import { openPinnedBox } from "./pinnedBox.test-support";

/** The cadence the test desktop declares. */
const POLL_INTERVAL_MS = TEST_BOARD_SYNC.mark_poll_ms;

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

// An unsent answer is kept on the device: each test gets a store of its own.
beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

/** The open card's pinned box, opened as the person does: it starts folded. */
async function boxOf(label: string): Promise<HTMLTextAreaElement> {
  await screen.findByTestId("kanban-card-detail");
  openPinnedBox();
  return (await screen.findByLabelText(label)) as HTMLTextAreaElement;
}

const CARD_ID = "hylla.work@main/card/r1:draft";
const Q_ID = "hylla.work@main/question/q1";

function board(answered: boolean): KanbanBoard {
  return {
    columns: [{ name: "waiting_on_human", position: 0 }],
    runs: [{ id: "hylla.work@main/run/r1", run_id: "r1", workflow: "wf" }],
    cards: [
      {
        id: CARD_ID,
        run_id: "r1",
        step_key: "draft",
        column: "waiting_on_human",
        author: "runtime",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: answered ? 3 : 2,
        comments: [],
        questions: [
          {
            id: Q_ID,
            author: "builder",
            title: null,
            body: "may I publish?",
            caused_by: null,
            answers: answered
              ? [{ id: "a1", author: "developer", body: "yes" }]
              : [],
          },
        ],
        outcomes: [],
      },
    ],
    free_cards: [],
  };
}

describe("KanbanPage run selector", () => {
  it("stays controlled when the first run is selected after the board arrives", async () => {
    const warning = vi.spyOn(console, "warn");
    try {
      const d = desktop({ hylla_kanban_board: () => board(false) });
      render(<KanbanPage client={d.client} />);
      const selector = await screen.findByRole("combobox", {
        name: "Select run",
      });
      await waitFor(() => expect(selector.textContent).toContain("wf"));
      expect(
        warning.mock.calls.filter((args) =>
          args.some((arg) =>
            /uncontrolled.*controlled|controlled.*uncontrolled/i.test(
              String(arg),
            ),
          ),
        ),
      ).toEqual([]);
    } finally {
      warning.mockRestore();
    }
  });
});

describe("KanbanPage answer whose link dropped", () => {
  it("does not finish checking on a light read before its answer thread arrives", async () => {
    let answered = false;
    let land: (() => void) | undefined;
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const d = desktop({
      hylla_kanban_board: () => {
        const light = board(false);
        if (answered) {
          light.cards[0].updated_seq = 3;
          light.cards[0].touched_seq = 3;
        }
        return light;
      },
      hylla_kanban_card: () => {
        if (!answered) return { card: board(false).cards[0], free_card: null };
        return new Promise((resolve) => {
          land = () => resolve({ card: board(true).cards[0], free_card: null });
        });
      },
      hylla_card_answer: () => {
        answered = true;
        throw new RemoteError("disconnected", "reply lost after commit");
      },
    });
    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft, new" }),
    );
    const box = await boxOf("Your reply to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    await waitFor(() => expect(land).toBeDefined());
    expect(screen.getByTestId("kanban-answer-checking")).toBeTruthy();
    expect(
      within(screen.getByTestId("kanban-answer-form")).queryByRole("alert"),
    ).toBeNull();
    await act(async () => {
      land?.();
    });
  });
  // The answer left, then the link dropped: while it is down the board cannot
  // be read, and a read that failed shows nothing about the answer. Only a
  // read that lands decides, and here it shows the answer recorded.
  it("waits out reads that fail and settles on the first read that lands", async () => {
    let linkUp = true;
    let answered = false;
    // What the phone's own IPC throws when its link to the desktop is down.
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const d = desktop({
      hylla_kanban_board: () => {
        if (!linkUp) throw new RemoteNotConnected("hylla_kanban_board");
        return board(answered);
      },
      hylla_card_answer: () => {
        answered = true;
        linkUp = false;
        throw new RemoteError("disconnected", "link to the desktop closed");
      },
    });
    const boardReads = () => d.calls("hylla_kanban_board_since").length;

    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft, new" }),
    );
    const box = await boxOf("Your reply to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = boardReads();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    // The re-read the failure asks for, failing on the link that is down.
    await waitFor(() => expect(boardReads()).toBeGreaterThan(reads));
    await act(async () => {});

    const midway = screen.getByTestId("kanban-card-detail").textContent;
    linkUp = true;
    await waitFor(
      () =>
        expect(
          screen.queryByLabelText("Your reply to: may I publish?"),
        ).toBeNull(),
      { timeout: POLL_INTERVAL_MS * 2 },
    );

    expect(midway).not.toContain("No response yet");
    expect(midway).not.toContain("Not sent");
    expect(midway).toContain("Checking");
    expect(screen.getByTestId("kanban-card-detail").textContent).toContain(
      "Closed",
    );
  }, 20_000);

  it("keeps checking through several reads that fail on a link that is down", async () => {
    let linkUp = true;
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const d = desktop({
      hylla_kanban_board: () => {
        if (!linkUp)
          throw new RemoteError("disconnected", "link to the desktop closed");
        return board(false);
      },
      hylla_card_answer: () => {
        linkUp = false;
        throw new RemoteError("disconnected", "link to the desktop closed");
      },
    });
    const boardReads = () => d.calls("hylla_kanban_board_since").length;

    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft, new" }),
    );
    const box = await boxOf("Your reply to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = boardReads();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    await waitFor(() => expect(boardReads()).toBeGreaterThan(reads + 2), {
      timeout: POLL_INTERVAL_MS * 4,
    });
    await act(async () => {});

    const dialog = screen.getByTestId("kanban-card-detail");
    expect(dialog.textContent).toContain("Checking");
    expect(dialog.textContent).not.toContain("No response yet");
    // The reply raises nothing; the board's own read failing is said once,
    // in the card's scrolling part.
    expect(
      within(screen.getByTestId("kanban-answer-form")).queryByRole("alert"),
    ).toBeNull();
    expect(
      within(screen.getByTestId("kanban-card-body")).getByTestId(
        "kanban-card-load-error",
      ),
    ).toBeTruthy();
  }, 20_000);
});

describe("KanbanPage answer that timed out with the link up", () => {
  // The link is up, so a read that fails is the board failing, not the link:
  // waiting for a read to land could wait forever with the box locked.
  it("stops checking when board reads fail, and hands the box back", async () => {
    let broken = false;
    // The client's own deadline runs on these timers; real time still flows,
    // so the page's polls and the test's waits behave as they do in the app.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const d = desktop({
      hylla_kanban_board: () => {
        if (broken) throw { error: "store locked" };
        return board(false);
      },
      // The desktop never answers; the client gives up at its own deadline.
      hylla_card_answer: () => {
        broken = true;
        return new Promise(() => {});
      },
    });

    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft, new" }),
    );
    const box = await boxOf("Your reply to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
    });
    vi.useRealTimers();

    const dialog = screen.getByTestId("kanban-card-detail");
    const alert = await within(
      screen.getByTestId("kanban-answer-form"),
    ).findByRole("alert", {}, { timeout: POLL_INTERVAL_MS * 3 });
    expect(alert.textContent).toContain("No response yet");
    expect(alert.textContent).toContain("store locked");
    expect(dialog.textContent).not.toContain("Checking");
    const kept = screen.getByLabelText(
      "Your reply to: may I publish?",
    ) as HTMLTextAreaElement;
    expect(kept.value).toBe("yes");
    expect(kept.disabled).toBe(false);
    expect(
      (screen.getByRole("button", { name: "Send reply" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  }, 20_000);
});

describe("KanbanPage card detail", () => {
  it("opens a card, answers its question, re-reads the board, and returns focus on close", async () => {
    let answered = false;
    const d = desktop({
      hylla_kanban_board: () => board(answered),
      hylla_card_answer: () => {
        answered = true;
        return {
          answer_id: "a1",
          run_id: "r1",
          step_key: "draft",
          run_status: "completed",
        };
      },
    });
    const boardReads = () => d.calls("hylla_kanban_board_since").length;

    render(<KanbanPage client={d.client} />);
    const cardButton = await screen.findByRole("button", {
      name: "Open card draft, new",
    });
    fireEvent.click(cardButton);

    const box = await boxOf("Your reply to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = boardReads();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });

    // A board read that declares no default recipients: whoever asked.
    expect(d.calls("hylla_card_answer")).toEqual([
      {
        request: {
          card_id: CARD_ID,
          question_id: Q_ID,
          text: "yes",
          to: ["builder"],
        },
      },
    ]);
    // Well inside the poll interval, so only the answer's own re-read can pass.
    const beforeNextPoll = { timeout: POLL_INTERVAL_MS / 4 };
    await waitFor(
      () => expect(boardReads()).toBeGreaterThan(reads),
      beforeNextPoll,
    );
    // The refreshed card shows the question settled, with no answer box left.
    await waitFor(
      () =>
        expect(
          screen.queryByLabelText("Your reply to: may I publish?"),
        ).toBeNull(),
      beforeNextPoll,
    );
    expect(screen.getByTestId("kanban-card-detail").textContent).toContain(
      "Closed",
    );

    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Open card draft" }),
    );
  });
});

/** The tile a card's open button sits on, which wears its bubble. */
function tileOf(button: HTMLElement): HTMLElement {
  return button.closest("[data-board-card-tile]") as HTMLElement;
}

const BOARD_CARD = "hylla.work@main/card/k1";
const BOARD_Q = "hylla.work@main/question/k1-q1";

/** No run at all: a board card alone must still reach the strip. */
function boardOnly(answered: boolean): KanbanBoard {
  return {
    columns: [
      { name: "backlog", position: 0 },
      { name: "waiting_on_human", position: 1 },
    ],
    runs: [],
    cards: [],
    free_cards: [
      {
        id: BOARD_CARD,
        title: "Release name",
        column: "waiting_on_human",
        branch: null,
        body: "The next build needs a name.",
        version: "v1",
        author: "orchestrator",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: answered ? 3 : 2,
        comments: [],
        questions: [
          {
            id: BOARD_Q,
            author: "orchestrator",
            title: "Which name?",
            body: "Fjord or Lagom.",
            caused_by: null,
            answers: answered
              ? [{ id: "a1", author: "developer", body: "Fjord" }]
              : [],
          },
        ],
        outcomes: [],
      },
    ],
    person: "developer",
    recipients_default: ["lead"],
  };
}

describe("KanbanPage board card", () => {
  it("shows a board card with no run, answers it, and says the answer was saved", async () => {
    let answered = false;
    const d = desktop({
      hylla_kanban_board: () => boardOnly(answered),
      hylla_card_answer: () => {
        answered = true;
        return {
          answer_id: "a1",
          run_id: null,
          step_key: null,
          run_status: null,
        };
      },
    });

    render(<KanbanPage client={d.client} />);
    const cardButton = await screen.findByRole("button", {
      name: "Open Release name, 1 open question, new",
    });
    expect(
      cardButton.closest("[data-column]")?.getAttribute("data-column"),
    ).toBe("waiting_on_human");
    fireEvent.click(cardButton);

    const dialog = await screen.findByRole("region", { name: "Release name" });
    expect(dialog.textContent).not.toContain("Run ");
    const box = await boxOf("Your reply to: Which name?");
    fireEvent.change(box, { target: { value: "Fjord" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });

    // Whoever asked, and none of the defaults the board read declared.
    expect(d.calls("hylla_card_answer")).toEqual([
      {
        request: {
          card_id: BOARD_CARD,
          question_id: BOARD_Q,
          text: "Fjord",
          to: ["orchestrator"],
        },
      },
    ]);
    const status = screen.getByTestId("kanban-answer-status");
    expect(status.textContent).toBe("Reply saved.");
    expect(document.activeElement).toBe(status);
    await waitFor(
      () =>
        expect(screen.getByTestId("kanban-card-detail").textContent).toContain(
          "Fjord",
        ),
      { timeout: POLL_INTERVAL_MS / 4 },
    );
    expect(screen.getByTestId("kanban-card-detail").textContent).toContain(
      "Closed",
    );
  });

  it("deletes a board card: the panel closes, the board re-reads, and focus lands on what was done", async () => {
    let deleted = false;
    const d = desktop({
      hylla_kanban_board: () =>
        deleted ? { ...boardOnly(false), free_cards: [] } : boardOnly(false),
      hylla_card_delete: () => {
        deleted = true;
        return { card_id: BOARD_CARD, nodes_closed: 2 };
      },
    });
    const boardReads = () => d.calls("hylla_kanban_board_since").length;

    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );
    const panel = await screen.findByRole("region", { name: "Release name" });
    await pickCardAction("Delete…", panel);
    const ask = await screen.findByRole("alertdialog", {
      name: "Delete “Release name”?",
    });
    const reads = boardReads();
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete card" }));
    });

    expect(d.calls("hylla_card_delete")).toEqual([
      {
        request: { card_id: BOARD_CARD, card_version: "v1", thread: [BOARD_Q] },
      },
    ]);
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    const notice = screen.getByTestId("kanban-notice");
    expect(notice.textContent).toBe("Deleted “Release name”.");
    await waitFor(() => expect(document.activeElement).toBe(notice));
    await waitFor(() => expect(boardReads()).toBeGreaterThan(reads), {
      timeout: POLL_INTERVAL_MS / 4,
    });
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: /Open Release name/ }),
      ).toBeNull(),
    );
  });

  it("clears the delete notice once another card is opened", async () => {
    let deleted = false;
    const second = {
      ...boardOnly(false).free_cards[0],
      id: "hylla.work@main/card/other",
      title: "Other",
      questions: [],
    };
    const d = desktop({
      hylla_kanban_board: () => {
        const board = boardOnly(false);
        return {
          ...board,
          free_cards: deleted ? [second] : [...board.free_cards, second],
        };
      },
      hylla_card_delete: () => {
        deleted = true;
        return { card_id: BOARD_CARD, nodes_closed: 2 };
      },
    });

    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );
    const panel = await screen.findByRole("region", { name: "Release name" });
    await pickCardAction("Delete…", panel);
    const ask = await screen.findByRole("alertdialog", {
      name: "Delete “Release name”?",
    });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete card" }));
    });
    const notice = screen.getByTestId("kanban-notice");
    await waitFor(() =>
      expect(notice.textContent).toBe("Deleted “Release name”."),
    );

    fireEvent.click(await screen.findByRole("button", { name: /Open Other/ }));
    await screen.findByRole("region", { name: "Other" });
    expect(notice.textContent).toBe("");
  });
});

/** A desktop that only serves the board: the card is only opened. */
function readOnly(read: () => KanbanBoard): TestDesktop {
  return desktop({ hylla_kanban_board: () => read() });
}

describe("KanbanPage card in the board's place", () => {
  it("shows the card where the board was, with Back, and never as a dialog", async () => {
    render(<KanbanPage client={readOnly(() => boardOnly(false)).client} />);
    const board = await screen.findByTestId("kanban-board");
    fireEvent.click(
      screen.getByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );

    const card = await screen.findByRole("region", { name: "Release name" });
    expect(screen.queryByRole("dialog")).toBeNull();
    // Hidden, not removed: the way back finds it as it was.
    expect(board.hidden).toBe(true);
    expect(board.isConnected).toBe(true);
    expect(card.compareDocumentPosition(board)).toBe(
      Node.DOCUMENT_POSITION_PRECEDING,
    );

    // The card's own one bar holds Back: no board header row over it, so no
    // search while a card is shown.
    expect(screen.queryByRole("banner")).toBeNull();
    expect(screen.queryByRole("button", { name: "Search cards" })).toBeNull();
    const bar = within(card).getByTestId("kanban-card-bar");
    fireEvent.click(within(bar).getByRole("button", { name: "Back" }));
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(board.hidden).toBe(false);
    expect(screen.getByTestId("kanban-board")).toBe(board);
    expect(document.activeElement).toBe(
      screen.getByRole("button", {
        name: "Open Release name, 1 open question",
      }),
    );
  });

  it("goes back to the board on Escape, but not on an Escape a dialog it opened takes", async () => {
    const d = readOnly(() => boardOnly(false));
    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );
    const card = await screen.findByRole("region", { name: "Release name" });
    await pickCardAction("Delete…", card);
    const ask = await screen.findByRole("alertdialog");
    fireEvent.keyDown(ask, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.getByRole("region", { name: "Release name" })).toBe(card);

    fireEvent.keyDown(card, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
  });

  it("puts a bubble on a card asking something unopened, clears it on open, and remembers that", async () => {
    let read = boardOnly(false);
    const { unmount } = render(
      <KanbanPage client={readOnly(() => read).client} />,
    );
    const unread = await screen.findByRole("button", {
      name: "Open Release name, 1 open question, new",
    });
    expect(tileOf(unread).querySelector("[data-unseen]")).not.toBeNull();

    fireEvent.click(unread);
    fireEvent.click(await screen.findByRole("button", { name: "Back" }));
    const opened = await screen.findByRole("button", {
      name: "Open Release name, 1 open question",
    });
    expect(tileOf(opened).querySelector("[data-unseen]")).toBeNull();
    expect(document.querySelector("[data-unseen]")).toBeNull();

    // Kept on the device, which is what a new launch reads (a page reload in
    // `board-card-in-place.spec.ts`).
    expect(localStorage.getItem("hylla:board-seen")).toBe(
      JSON.stringify([BOARD_Q]),
    );
    unmount();
    const relaunched = readOnly(() => read);
    render(<KanbanPage client={relaunched.client} />);
    const again = await screen.findByRole("button", {
      name: "Open Release name, 1 open question",
    });
    expect(tileOf(again).querySelector("[data-unseen]")).toBeNull();

    // A question asked since brings it back.
    read = twoQuestions();
    relaunched.wrote();
    await screen.findByRole(
      "button",
      { name: "Open Release name, 2 open questions, new" },
      { timeout: POLL_INTERVAL_MS * 2 },
    );
  }, 20_000);

  it("puts a bubble on a card someone else comments on, never for his own comment, and clears it on open", async () => {
    const withComments = (...by: [string, string][]): KanbanBoard => {
      const b = boardOnly(true);
      b.free_cards[0].comments = by.map(([id, author]) => ({
        id,
        author,
        body: "A note.",
      }));
      return b;
    };
    let read = withComments(["c-old", "orchestrator"]);
    const d = readOnly(() => read);
    const reads = () => d.calls("hylla_kanban_board_since").length;
    render(<KanbanPage client={d.client} />);
    // What was on the board the first time this device read it is not news.
    const quiet = await screen.findByRole("button", {
      name: "Open Release name",
    });
    expect(tileOf(quiet).querySelector("[data-unseen]")).toBeNull();

    // His own comment is never news to him.
    read = withComments(["c-old", "orchestrator"], ["c-own", "developer"]);
    d.wrote();
    const before = reads();
    await waitFor(() => expect(reads()).toBeGreaterThan(before), {
      timeout: POLL_INTERVAL_MS * 2,
    });
    await act(async () => {});
    expect(document.querySelector("[data-unseen]")).toBeNull();

    // Anyone else's is.
    read = withComments(
      ["c-old", "orchestrator"],
      ["c-own", "developer"],
      ["c-new", "orchestrator"],
    );
    d.wrote();
    const fresh = await screen.findByRole(
      "button",
      { name: "Open Release name, new" },
      { timeout: POLL_INTERVAL_MS * 2 },
    );
    expect(tileOf(fresh).querySelector("[data-unseen]")).not.toBeNull();

    fireEvent.click(fresh);
    fireEvent.click(await screen.findByRole("button", { name: "Back" }));
    const opened = await screen.findByRole("button", {
      name: "Open Release name",
    });
    expect(tileOf(opened).querySelector("[data-unseen]")).toBeNull();
    expect(
      JSON.parse(localStorage.getItem("hylla:board-seen") ?? "[]"),
    ).toContain("c-new");
  }, 20_000);

  it("takes the card's question notices out of the bell on open, and answered ones on the next read", async () => {
    const { useAgentStore } = await import("@/modules/agents/store/agentStore");
    const push = (questionId: string) =>
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: "question",
        tabId: 0,
        leafId: 0,
        title: questionId,
        questionId,
      });
    const bell = () =>
      useAgentStore.getState().notifications.map((n) => n.questionId);
    useAgentStore.getState().clearNotifications();
    push(BOARD_Q);
    push(BOARD_Q2);
    push("hylla.work@main/question/elsewhere");

    let read = boardOnly(false);
    const d = readOnly(() => read);
    render(<KanbanPage client={d.client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );
    await waitFor(() => expect(bell()).not.toContain(BOARD_Q));
    expect(bell()).toEqual(["hylla.work@main/question/elsewhere", BOARD_Q2]);

    // Answered somewhere else: the next read takes it out too. One the board
    // does not show is kept, since an older read cannot say it was answered.
    read = twoQuestions();
    read.free_cards[0].questions[1].answers = [
      { id: "a2", author: "developer", body: "yes" },
    ];
    d.wrote();
    await waitFor(() => expect(bell()).not.toContain(BOARD_Q2), {
      timeout: POLL_INTERVAL_MS * 2,
    });
    expect(bell()).toEqual(["hylla.work@main/question/elsewhere"]);
    useAgentStore.getState().clearNotifications();
  }, 20_000);

  it("takes a notice out of the bell once a read shows its question answered, with no card open", async () => {
    const { useAgentStore } = await import("@/modules/agents/store/agentStore");
    const bell = () =>
      useAgentStore.getState().notifications.map((n) => n.questionId);
    useAgentStore.getState().clearNotifications();
    for (const questionId of [BOARD_Q2, "hylla.work@main/question/elsewhere"])
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: "question",
        tabId: 0,
        leafId: 0,
        title: questionId,
        questionId,
      });

    // Nothing is opened here, so only the page's own read can drop it.
    let read = twoQuestions();
    const d = readOnly(() => read);
    render(<KanbanPage client={d.client} />);
    await screen.findByRole("button", {
      name: "Open Release name, 2 open questions, new",
    });
    expect(bell()).toContain(BOARD_Q2);

    read = twoQuestions();
    read.free_cards[0].questions[1].answers = [
      { id: "a2", author: "developer", body: "yes" },
    ];
    d.wrote();
    await waitFor(() => expect(bell()).not.toContain(BOARD_Q2), {
      timeout: POLL_INTERVAL_MS * 2,
    });
    expect(bell()).toEqual(["hylla.work@main/question/elsewhere"]);
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    useAgentStore.getState().clearNotifications();
  }, 20_000);
});

const BOARD_Q2 = "hylla.work@main/question/k1-q2";

/** The board card holding a second open question, below the first. */
function twoQuestions(): KanbanBoard {
  const b = boardOnly(false);
  b.free_cards[0].questions.push({
    id: BOARD_Q2,
    author: "orchestrator",
    title: "Ship it tonight?",
    body: "The build is green.",
    caused_by: null,
    answers: [],
  });
  return b;
}

describe("KanbanPage linked question", () => {
  afterEach(() => {
    const left = pendingQuestion();
    if (left !== null) settleQuestion(left);
  });

  it("opens the card a tapped question is on, on that question's box", async () => {
    requestQuestion(BOARD_Q2);
    render(<KanbanPage client={readOnly(twoQuestions).client} />);

    await screen.findByRole("region", { name: "Release name" });
    // Not the card's first open question: the one the push named.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByLabelText("Your reply to: Ship it tonight?"),
      ),
    );
    expect(
      document
        .querySelector("[data-question-linked]")
        ?.getAttribute("data-question-id"),
    ).toBe(BOARD_Q2);
    expect(pendingQuestion()).toBeNull();
  });

  it("re-reads a board older than the tap before deciding", async () => {
    let reads = 0;
    const { client } = readOnly(() => {
      reads += 1;
      const b = twoQuestions();
      if (reads === 1) b.free_cards[0].questions.pop();
      return b;
    });
    render(<KanbanPage client={client} />);
    await screen.findByRole("button", {
      name: "Open Release name, 1 open question, new",
    });

    act(() => requestQuestion(BOARD_Q2));

    // Inside the poll interval, so only the tap's own re-read can open it.
    await screen.findByRole(
      "region",
      { name: "Release name" },
      { timeout: POLL_INTERVAL_MS / 4 },
    );
    expect(screen.queryByTestId("kanban-link-missed")).toBeNull();
  });

  /**
   * Closing what a push opened is going back: to the screen the push took the
   * reader from. A card the reader opened from the board goes nowhere.
   */
  it("closing the card a tap opened goes back; closing one opened by hand does not", async () => {
    const back = vi.fn();
    const { client } = readOnly(twoQuestions);
    function Shell() {
      useOpenBoardOnLinkedQuestion(
        () => {},
        false,
        () => back,
        true,
      );
      return <KanbanPage client={client} />;
    }
    render(<Shell />);
    act(() => requestQuestion(BOARD_Q2));
    await screen.findByRole("region", { name: "Release name" });

    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(back).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: /^Open Release name/ }));
    await screen.findByRole("region", { name: "Release name" });
    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(back).toHaveBeenCalledTimes(1);
  });

  /**
   * A tap for a question the board lacks opens nothing, so nothing consumes the
   * way back it recorded. A card the reader then opens by hand is theirs, and
   * closing it must not jump to the screen the tap came from.
   */
  it("a missed tap leaves no way back for a card opened by hand", async () => {
    const back = vi.fn();
    const { client } = readOnly(() => boardOnly(false));
    function Shell() {
      useOpenBoardOnLinkedQuestion(
        () => {},
        false,
        () => back,
        true,
      );
      return <KanbanPage client={client} />;
    }
    render(<Shell />);
    act(() => requestQuestion("hylla.work@main/question/gone"));
    await screen.findByTestId("kanban-link-missed");

    fireEvent.click(screen.getByRole("button", { name: /^Open Release name/ }));
    await screen.findByRole("region", { name: "Release name" });
    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(back).not.toHaveBeenCalled();
  });

  it("says so when a board read after the tap lacks the question", async () => {
    requestQuestion("hylla.work@main/question/gone");
    render(<KanbanPage client={readOnly(() => boardOnly(false)).client} />);

    const missed = await screen.findByTestId("kanban-link-missed");
    expect(missed.getAttribute("role")).toBe("alert");
    expect(missed.textContent).toContain("That question isn't on the board.");
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    expect(pendingQuestion()).toBeNull();
    fireEvent.click(within(missed).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("kanban-link-missed")).toBeNull();
  });
});

describe("KanbanPage unknown run status", () => {
  it("says the status is unknown instead of showing the run as in-flight", async () => {
    const { client } = desktop({
      hylla_kanban_board: () => board(false),
      hylla_workflow_events: () => ({
        items: [
          {
            id: "01",
            ts_ms: 1,
            scope: "run",
            run_id: "r1",
            workflow: "wf",
            step_key: null,
            name: "someones_own_event",
            payload: {},
            caused_by: null,
          },
        ],
        truncated: false,
      }),
    });

    render(<KanbanPage client={client} />);
    const note = await screen.findByTestId("kanban-status-unknown");
    expect(note.textContent).toBe(
      "Status unknown.This run used an event name Hylla does not know.",
    );
    const badge = document.querySelector('[data-run-status="unknown"]');
    expect(badge?.textContent).toBe("unknown");
  });
});

describe("KanbanPage finding cards", () => {
  /** Three board cards; ids sort a, b, c and the writes ran b, c, a. */
  function three(): KanbanBoard {
    const card = (
      key: string,
      title: string,
      seq: number,
      open: boolean,
    ): KanbanBoard["free_cards"][number] => ({
      id: `hylla.work@main/card/${key}`,
      title,
      column: "backlog",
      branch: null,
      body: `${title} body`,
      version: `${key}-v`,
      author: key === "c" ? "developer" : "orchestrator",
      created_seq: seq,
      topped_seq: seq,
      updated_seq: seq,
      comments: [],
      questions: open
        ? [
            {
              id: `hylla.work@main/question/${key}`,
              author: "orchestrator",
              title: "Which?",
              body: "",
              caused_by: null,
              answers: [],
            },
          ]
        : [],
      outcomes: [],
    });
    return {
      columns: [{ name: "backlog", position: 0 }],
      runs: [],
      cards: [],
      free_cards: [
        card("a", "Ship the release", 30, false),
        card("b", "Name the release", 10, true),
        card("c", "Fix the phone link", 20, false),
      ],
    };
  }

  /** What the desktop's board search finds for each query these tests type. */
  const FOUND = {
    RELEASE: ["hylla.work@main/card/a", "hylla.work@main/card/b"],
    phone: ["hylla.work@main/card/c"],
  };

  function client(b: KanbanBoard) {
    return desktop({
      hylla_kanban_board: () => b,
      hylla_board_search: answering(FOUND),
    }).client;
  }

  const order = () =>
    [...document.querySelectorAll("[data-board-card-id]")].map((e) =>
      e.getAttribute("data-board-card-id")?.split("/").pop(),
    );

  /** The header row's magnifier, then the field it opens in that row. */
  async function openSearch(): Promise<HTMLElement> {
    fireEvent.click(
      await screen.findByRole("button", { name: "Search cards" }),
    );
    return screen.getByRole("searchbox", { name: "Search cards" });
  }

  it("lists newest first, narrows by search and by a filter, counts, and clears", async () => {
    render(<KanbanPage client={client(three())} />);
    const search = await openSearch();
    expect(order()).toEqual(["a", "c", "b"]);
    const shown = screen.getByTestId("kanban-shown");
    expect(shown.getAttribute("role")).toBe("status");
    expect(shown.textContent).toBe("3 of 3 cards");
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();

    // The cards whose own text holds the words show at once; the
    // count says the deeper search is still coming, then settles.
    fireEvent.change(search, { target: { value: "RELEASE" } });
    expect(order()).toEqual(["a", "b"]);
    expect(shown.textContent).toBe("2 of 3 cards. Searching more…");
    await waitFor(() => expect(shown.textContent).toBe("2 of 3 cards"));
    expect(order()).toEqual(["a", "b"]);

    // The filters open on request, from the one fold that says whether it is
    // open.
    const toggle = screen.getByRole("button", { name: "Show sort and filter" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(
      screen.getByTestId("kanban-filters").closest("[hidden]"),
    ).not.toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const group = screen.getByRole("group", { name: "Filters" });
    const body = document.getElementById(
      toggle.getAttribute("aria-controls") ?? "",
    );
    expect(body?.contains(group)).toBe(true);
    fireEvent.click(
      within(group).getByRole("button", { name: "Waiting on you" }),
    );
    expect(order()).toEqual(["b"]);
    expect(shown.textContent).toBe("1 of 3 cards");
    expect(toggle.closest("[data-fold-bar]")?.textContent).toContain("1");

    fireEvent.change(search, { target: { value: "phone" } });
    await waitFor(() =>
      expect(shown.textContent).toBe("No cards match. 0 of 3 cards"),
    );
    expect(order()).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect((search as HTMLInputElement).value).toBe("");
    expect(order()).toEqual(["a", "c", "b"]);
    expect(shown.textContent).toBe("3 of 3 cards");
    expect(
      within(group)
        .getByRole("button", { name: "Waiting on you" })
        .getAttribute("aria-pressed"),
    ).toBe("false");
  });

  it("Escape in the search box empties it, then closes it; its one × closes it and clears what it held", async () => {
    render(<KanbanPage client={client(three())} />);
    const search = await openSearch();
    // Opened by a tap that asked to type.
    expect(document.activeElement).toBe(search);
    fireEvent.change(search, { target: { value: "phone" } });
    await waitFor(() => expect(order()).toEqual(["c"]));
    // One ×, the one that closes: no second mark that only clears.
    expect(screen.queryByRole("button", { name: "Clear search" })).toBeNull();
    fireEvent.keyDown(search, { key: "Escape" });
    expect((search as HTMLInputElement).value).toBe("");
    expect(order()).toEqual(["a", "c", "b"]);
    fireEvent.keyDown(search, { key: "Escape" });
    expect(screen.queryByRole("searchbox")).toBeNull();
    // Focus goes back to the magnifier that opened it.
    const magnifier = screen.getByRole("button", { name: "Search cards" });
    expect(document.activeElement).toBe(magnifier);

    const again = await openSearch();
    fireEvent.change(again, { target: { value: "phone" } });
    fireEvent.click(screen.getByRole("button", { name: "Close search" }));
    expect(screen.queryByRole("searchbox")).toBeNull();
    // A filter left on with no search in sight would hide cards unseen.
    expect(order()).toEqual(["a", "c", "b"]);
  });

  // One sticky header row holds "Board", New
  // card and a magnifier; the search opens in that row beside a small
  // "Board", which stays in view.
  it("opens the search in the header row beside a small Board that stays in view", async () => {
    render(<KanbanPage client={client(three())} />);
    const magnifier = await screen.findByRole("button", {
      name: "Search cards",
    });
    const header = screen.getByRole("banner");
    expect(header.hasAttribute("data-board-header")).toBe(true);
    expect(header.className).toMatch(/\bsticky\b/);
    expect(header.contains(magnifier)).toBe(true);
    const title = within(header).getByRole("heading", { name: "Board" });
    // The board's panel title, the size the graph's and every other panel's
    // is.
    expect([roleOf(title), title.hasAttribute("data-panel-title")]).toEqual([
      "panel",
      true,
    ]);
    expect(
      within(header).getByRole("button", { name: "New card" }),
    ).toBeTruthy();
    // Folded: no field anywhere on the board yet.
    expect(screen.queryByRole("searchbox")).toBeNull();

    fireEvent.click(magnifier);
    const field = within(header).getByRole("searchbox", {
      name: "Search cards",
    });
    const name = within(header).getByRole("heading", { name: "Board" });
    // Small, beside the field, in the same row: a section title's size, not
    // the page title's.
    expect(name.className).toMatch(/\btext-section\b/);
    expect(
      name.compareDocumentPosition(field) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      within(header).queryByRole("button", { name: "New card" }),
    ).toBeNull();
    // Sort and filters open with it, in the row too.
    expect(within(header).getByTestId("kanban-sort")).toBeTruthy();
    // One search on the board.
    expect(screen.getAllByRole("searchbox")).toHaveLength(1);
  });

  it("has no finder when there are no cards to find", async () => {
    const b = three();
    b.free_cards = [];
    render(<KanbanPage client={client(b)} />);
    await screen.findByTestId("kanban-empty");
    expect(screen.queryByTestId("kanban-finder")).toBeNull();
  });
});

describe("KanbanPage taking a session off the list (card 28e9f4e5 item 1)", () => {
  /** A board that lists `sessions`, beside the person and a default. */
  function listing(sessions: string[]): KanbanBoard {
    return {
      ...boardOnly(false),
      participants: [...sessions, "developer", "lead"],
      sessions,
    };
  }

  /** The new card's "Add" list, opened as a keyboard opens it. */
  async function openList(): Promise<HTMLElement> {
    const form = screen.getByTestId("kanban-new-card-form");
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    return screen.findByRole("menu");
  }

  it("lists each session once, takes one off through one entry, says so, and re-reads the board", async () => {
    let sessions = ["planner", "valv"];
    const d = desktop({
      hylla_kanban_board: () => listing(sessions),
      hylla_board_session_remove: ({ request }) => {
        const { name } = request as { name: string };
        if (name === "valv") {
          throw "valv is connected now, so it stays on the list. Close that session first.";
        }
        sessions = sessions.filter((s) => s !== name);
        return { name };
      },
    });
    render(<KanbanPage client={d.client} />);
    fireEvent.click(await screen.findByTestId("kanban-new-card-open"));
    await screen.findByTestId("kanban-new-card-form");

    let menu = await openList();
    const ticks = within(menu)
      .getAllByRole("menuitemcheckbox")
      .map((i) => i.textContent);
    // The default first, then who else may be picked; never the person.
    expect(ticks).toEqual(["lead", "planner", "valv"]);
    // One entry for removing, whatever the number of sessions: the list
    // never doubles.
    const entry = within(menu).getByRole("menuitem", {
      name: "Take a session off the list…",
    });
    expect(within(menu).getAllByRole("menuitem")).toEqual([entry]);
    // The same list turns to the sessions, in place, focus on the first.
    fireEvent.keyDown(entry, { key: "Enter" });
    const subItems = await waitFor(() => {
      const items = within(menu).getAllByRole("menuitem");
      expect(items).toHaveLength(3);
      return items;
    });
    expect(within(menu).queryAllByRole("menuitemcheckbox")).toEqual([]);
    expect(subItems.map((i) => i.getAttribute("aria-label"))).toEqual([
      "Take planner off the list",
      "Take valv off the list",
      null,
    ]);
    expect(document.activeElement).toBe(subItems[0]);
    // Back turns it again, focus on the entry, and nothing was taken off.
    fireEvent.keyDown(subItems[2], { key: "Enter" });
    await waitFor(() =>
      expect(document.activeElement?.textContent).toBe(
        "Take a session off the list…",
      ),
    );
    expect(d.calls("hylla_board_session_remove")).toEqual([]);
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Enter" });
    const planner = await within(menu).findByRole("menuitem", {
      name: "Take planner off the list",
    });
    await act(async () => {
      fireEvent.click(planner);
    });
    expect(d.calls("hylla_board_session_remove")).toEqual([
      { request: { name: "planner" } },
    ]);
    const form = screen.getByTestId("kanban-new-card-form");
    expect(within(form).getByRole("status").textContent).toBe(
      "Took planner off the list. It comes back when it connects again.",
    );
    // The board is read again, so the list no longer offers it.
    await waitFor(async () => {
      menu = await openList();
      expect(
        within(menu)
          .getAllByRole("menuitemcheckbox")
          .map((i) => i.textContent),
      ).toEqual(["lead", "valv"]);
    });

    // A connected session stays; the desktop's words say why, as an error.
    const again = within(menu).getByRole("menuitem", {
      name: "Take a session off the list…",
    });
    fireEvent.keyDown(again, { key: "Enter" });
    const valv = await within(menu).findByRole("menuitem", {
      name: "Take valv off the list",
    });
    await act(async () => {
      fireEvent.click(valv);
    });
    const alert = await within(form).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "valv is connected now, so it stays on the list. Close that session first.",
    );
    expect(sessions).toEqual(["valv"]);
  });
});

describe("KanbanPage making a card whose names could not be checked", () => {
  // The core's note, as `hylla_work::NOT_READ_NOTE` says it.
  const NOT_READ =
    "Hylla could not check who holds these names now; the message is stored";

  it("says what the core told where it says the card was made", async () => {
    const notHeld = { names: [], note: NOT_READ };
    const said = `Created “Ask valv”. ${NOT_READ}`;
    const d = desktop({
      hylla_kanban_board: () => ({
        ...boardOnly(false),
        recipients_default: ["valv"],
        participants: ["developer", "valv"],
      }),
      hylla_card_create: () => ({
        node_id: "hylla.work@main/card/new",
        card_id: "hylla.work@main/card/new",
        attached: 0,
        not_held: notHeld,
      }),
    });
    render(<KanbanPage client={d.client} />);
    fireEvent.click(await screen.findByTestId("kanban-new-card-open"));
    const form = await screen.findByTestId("kanban-new-card-form");
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Ask valv" },
    });
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Create card" }),
      );
    });
    // On the board's one status line, which a screen reader hears.
    const notice = await screen.findByTestId("kanban-notice");
    await waitFor(() => expect(notice.textContent).toBe(said));
    expect(notice.getAttribute("role")).toBe("status");
  });
});

describe("KanbanPage making a card no one picked for, with a default that ran and ended", () => {
  // The core's note beside the defaults it left out, as
  // `hylla_work::SKIPPED_NOTE` says it.
  const SKIPPED = "skipped, not running now";

  // Catches: the untouched form sending its shown names as `to`, so the core
  // never says which default it left out; and the screen writing its own
  // words in place of the core's.
  it("sends no `to`, and says the core's note on the default it skipped as the core words it", async () => {
    const notHeld = { names: ["lagom"], note: SKIPPED };
    const d = desktop({
      hylla_kanban_board: () => ({
        ...boardOnly(false),
        // lagom ran and ended: the board does not offer it.
        recipients_default: ["valv", "lagom"],
        participants: ["developer", "valv"],
      }),
      hylla_card_create: () => ({
        node_id: "hylla.work@main/card/new",
        card_id: "hylla.work@main/card/new",
        attached: 0,
        not_held: notHeld,
      }),
    });
    render(<KanbanPage client={d.client} />);
    fireEvent.click(await screen.findByTestId("kanban-new-card-open"));
    const form = await screen.findByTestId("kanban-new-card-form");
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((c) => c.getAttribute("data-recipient")),
    ).toEqual(["valv"]);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Ask valv" },
    });
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Create card" }),
      );
    });
    const notice = await screen.findByTestId("kanban-notice");
    await waitFor(() =>
      expect(notice.textContent).toBe(`Created “Ask valv”. lagom: ${SKIPPED}`),
    );
    const [{ request }] = d.calls("hylla_card_create") as [
      { request: Record<string, unknown> },
    ];
    expect(request).not.toHaveProperty("to");
  });
});
