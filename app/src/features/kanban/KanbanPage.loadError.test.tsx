// @vitest-environment jsdom

import { keepBoardCopiesIn } from "@/lib/boardReader";
import { applyChanges } from "@/lib/boardSync";
import { TEST_BOARD_SYNC, wholeChanges } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard } from "@/lib/hylla";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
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
import { desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";

/** The cadence the test desktop declares. */
const POLL_INTERVAL_MS = TEST_BOARD_SYNC.mark_poll_ms;

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  clearMocks();
  setLinkStatus("connecting");
  vi.unstubAllGlobals();
});

const BOARD_DOWN = "the board's store is locked";
const FEED_DOWN = "the event log is locked";

const BOARD: KanbanBoard = {
  columns: [{ name: "waiting_on_human", position: 0 }],
  runs: [],
  cards: [],
  free_cards: [
    {
      id: "hylla.work@main/card/k1",
      title: "Release name",
      column: "waiting_on_human",
      branch: null,
      body: "The next build needs a name.",
      version: "v1",
      author: "orchestrator",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 2,
      comments: [],
      questions: [
        {
          id: "hylla.work@main/question/k1-q1",
          author: "orchestrator",
          title: "Which name?",
          body: "Fjord or Lagom.",
          caused_by: null,
          answers: [],
        },
      ],
      outcomes: [],
    },
  ],
  person: "developer",
  recipients_default: ["lead"],
};

/** A desktop whose board and workflow feed read until `down` is called. */
function goingDown() {
  let up = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (up) return BOARD;
      throw BOARD_DOWN;
    },
    hylla_kanban_board_mark: () => {
      if (up) return { mark: "1" };
      throw BOARD_DOWN;
    },
    hylla_workflow_events: () => {
      if (up) return { items: [], truncated: false };
      throw FEED_DOWN;
    },
  });
  return {
    client: d.client,
    down: () => {
      up = false;
    },
  };
}

async function openCard() {
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Open Release name, 1 open question, new",
    }),
  );
  return screen.findByTestId("kanban-card-body");
}

/**
 * On a small phone the notices above an open card took the room the card
 * needs, and pushed its reply box off the bottom of the screen. With a card
 * open they are said inside the card's scrolling part instead.
 */
describe("KanbanPage with a card open when the board cannot be read", () => {
  it("says why inside the card's scrolling part, and nothing above the card", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    const body = await openCard();
    d.down();

    await waitFor(
      () => {
        const board = within(body).getByTestId("kanban-card-load-error");
        expect(board.getAttribute("role")).toBe("alert");
        expect(board.getAttribute("data-tone")).toBe("error");
        expect(board.textContent).toContain(BOARD_DOWN);
        expect(
          within(body).getByTestId("kanban-card-feed-error").textContent,
        ).toContain(FEED_DOWN);
      },
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    expect(screen.queryByTestId("kanban-error")).toBeNull();
    expect(screen.queryByTestId("kanban-feed-error")).toBeNull();
    // Every alert on the page is the card's own.
    for (const alert of screen.getAllByRole("alert"))
      expect(body.contains(alert)).toBe(true);
  });

  it("back on the board, the notices are the board's again", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    await openCard();
    d.down();
    await screen.findByTestId(
      "kanban-card-load-error",
      {},
      { timeout: POLL_INTERVAL_MS * 4 },
    );

    fireEvent.click(screen.getByTestId("kanban-card-back"));
    expect(screen.queryByTestId("kanban-card-load-error")).toBeNull();
    expect(screen.getByTestId("kanban-error").textContent).toContain(
      BOARD_DOWN,
    );
    expect(screen.getByTestId("kanban-feed-error").textContent).toContain(
      FEED_DOWN,
    );
  });

  it("says nothing in the card while the phone's link is down: the link's own band says it", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    await openCard();
    d.down();
    await screen.findByTestId(
      "kanban-card-load-error",
      {},
      { timeout: POLL_INTERVAL_MS * 4 },
    );

    act(() => setLinkStatus("lost"));
    expect(screen.queryByTestId("kanban-card-load-error")).toBeNull();
    expect(screen.queryByTestId("kanban-card-feed-error")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();

    act(() => setLinkStatus("live"));
    expect(screen.getByTestId("kanban-card-load-error")).toBeTruthy();
  });
});

/**
 * Nothing is queued while the computer cannot be reached (the desktop is the
 * only truth): every change is switched off and says why, rather than taking
 * a press and failing after it. What was typed stays in the box.
 */
describe("KanbanPage while the phone's link to the computer is down", () => {
  it("says the board shown may be out of date once the link is lost, until it matches again", async () => {
    const d = goingDown();
    act(() => setLinkStatus("live"));
    render(<KanbanPage client={d.client} />);
    await screen.findByTestId("kanban-new-card-open");
    expect(screen.queryByTestId("kanban-stale")).toBeNull();

    act(() => setLinkStatus("lost"));
    const stale = screen.getByTestId("kanban-stale");
    expect(stale.getAttribute("role")).toBe("status");
    expect(stale.textContent).toContain("may be out of date");

    act(() => setLinkStatus("live"));
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-stale")).toBeNull(),
    );
  });

  // The phone started with the computer away: the saved board, said to be
  // the saved one, with changes off; then the link comes up by itself.
  it("started with no link, shows the saved board with changes off, and catches up when the link comes", async () => {
    let up = false;
    const away = (cmd: string) => () => {
      throw new RemoteNotConnected(cmd);
    };
    desktop({
      hylla_kanban_board: () => {
        if (!up) away("hylla_kanban_board")();
        return {
          ...BOARD,
          free_cards: [
            {
              ...BOARD.free_cards[0],
              title: "Release name, renamed",
              touched_seq: 9,
            },
          ],
        };
      },
      hylla_kanban_board_mark: () => {
        if (!up) away("hylla_kanban_board_mark")();
        return { mark: "2" };
      },
      hylla_board_sync_settings: () => {
        if (!up) away("hylla_board_sync_settings")();
        return TEST_BOARD_SYNC;
      },
      hylla_workflow_events: () => {
        if (!up) away("hylla_workflow_events")();
        return { items: [], truncated: false };
      },
    });
    const saved = applyChanges(null, wholeChanges(BOARD));
    keepBoardCopiesIn({
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async () => {},
    });
    try {
      act(() => setLinkStatus("lost"));
      render(<KanbanPage />);

      await screen.findByRole("button", { name: /^Open Release name/ });
      const stale = await screen.findByTestId("kanban-stale");
      expect(stale.textContent).toMatch(/^Saved .+\. Not connected/);
      expect(
        (screen.getByTestId("kanban-new-card-open") as HTMLButtonElement)
          .disabled,
      ).toBe(true);
      expect(screen.getByTestId("kanban-writes-off")).toBeTruthy();
      expect(screen.queryByRole("alert")).toBeNull();

      up = true;
      act(() => setLinkStatus("live"));
      await screen.findByRole("button", {
        name: /^Open Release name, renamed/,
      });
      await waitFor(() =>
        expect(screen.queryByTestId("kanban-stale")).toBeNull(),
      );
      expect(screen.queryByTestId("kanban-writes-off")).toBeNull();
    } finally {
      keepBoardCopiesIn(null);
    }
  });

  it("switches every change off, says why, and switches them back on with the link", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    const newCard = await screen.findByTestId("kanban-new-card-open");
    expect((newCard as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByTestId("kanban-writes-off")).toBeNull();

    act(() => setLinkStatus("lost"));
    expect((newCard as HTMLButtonElement).disabled).toBe(true);
    const why = screen.getByTestId("kanban-writes-off");
    expect(why.textContent).toContain("Changes need the connection");
    expect(newCard.getAttribute("aria-describedby")).toBe(why.id);

    await openCard();
    const detail = screen.getByTestId("kanban-card-detail");
    const said = within(detail).getByTestId("kanban-card-writes-off");
    expect(said.textContent).toContain("Changes need the connection");
    const dock = detail.querySelector("[data-card-dock]") as HTMLElement;
    // Every control that changes the card: the reply box's, and the card's
    // own actions. Reading stays: back, folds and the details shown.
    const changes = () => [
      ...dock.querySelectorAll<HTMLButtonElement | HTMLTextAreaElement>(
        "button, textarea",
      ),
      within(detail).getByRole("button", { name: "Card actions" }),
    ];
    expect(changes().length).toBeGreaterThan(1);
    for (const control of changes())
      expect(
        (control as HTMLButtonElement).matches(":disabled"),
        control.textContent ?? "",
      ).toBe(true);
    expect(
      (
        within(detail).getByRole("button", {
          name: "Back",
        }) as HTMLButtonElement
      ).matches(":disabled"),
    ).toBe(false);

    act(() => setLinkStatus("live"));
    expect(within(detail).queryByTestId("kanban-card-writes-off")).toBeNull();
    // Back on: nothing is switched off by the link any more (Send still waits
    // for words, as it always does).
    expect((dock.closest("fieldset") as HTMLFieldSetElement).disabled).toBe(
      false,
    );
    expect(
      within(detail)
        .getByRole("button", { name: "Card actions" })
        .matches(":disabled"),
    ).toBe(false);
  });
});
