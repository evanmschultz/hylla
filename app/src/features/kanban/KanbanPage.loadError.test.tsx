// @vitest-environment jsdom

import { keepBoardCopiesIn } from "@/lib/boardReader";
import { applyChanges } from "@/lib/boardSync";
import { TEST_BOARD_SYNC, wholeChanges } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard } from "@/lib/hylla";
import { desktopSocket } from "@/lib/remote/desktopSocket.test-support";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { setLinkRemoved, setLinkStatus } from "@/lib/remote/linkStatus";
import { createRpcClient } from "@/lib/remote/rpcClient";
import { installRpcLink } from "@/mobile/ipc/link";
import { RemoteNotConnected, route } from "@/mobile/ipc/routes";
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
  setLinkRemoved(false);
  vi.unstubAllGlobals();
});

/** A computer the phone cannot reach: every read fails on the link. */
function unreachable() {
  const away = (cmd: string) => () => {
    throw new RemoteNotConnected(cmd);
  };
  desktop({
    hylla_kanban_board: away("hylla_kanban_board"),
    hylla_kanban_board_mark: away("hylla_kanban_board_mark"),
    hylla_kanban_board_since: away("hylla_kanban_board_since"),
    hylla_board_sync_settings: away("hylla_board_sync_settings"),
    hylla_workflow_events: away("hylla_workflow_events"),
  });
}

/**
 * The ruling (Rule Zero density): the removal is explained once, in full, on
 * the phone's band with Pair again. Every surface under it says only its own
 * effect in a few words, never the cause again, and nothing says "retrying"
 * or "not connected", since no read will land and no connection is coming.
 */
const CAUSE = /removed this device|pair again/i;

describe("KanbanPage on a phone the computer removed", () => {
  it("the board and the feed say nothing: no failure, no retry, no cause", async () => {
    unreachable();
    act(() => {
      setLinkStatus("lost");
      setLinkRemoved(true);
    });
    render(<KanbanPage />);

    await screen.findByTestId("kanban-writes-off");
    // Both reads have settled: a failure line had its chance to show.
    await new Promise((r) => setTimeout(r, 50));
    expect({
      board: screen.queryByTestId("kanban-error"),
      feed: screen.queryByTestId("kanban-feed-error"),
      retrying: /retrying/i.test(document.body.textContent ?? ""),
      undeclared: /not declared/i.test(document.body.textContent ?? ""),
      cause: CAUSE.test(document.body.textContent ?? ""),
    }).toEqual({
      board: null,
      feed: null,
      retrying: false,
      undeclared: false,
      cause: false,
    });
  });

  it("the line for the switched-off changes says only that they are off", async () => {
    unreachable();
    act(() => {
      setLinkStatus("lost");
      setLinkRemoved(true);
    });
    render(<KanbanPage />);

    const why = await screen.findByTestId("kanban-writes-off");
    expect({
      said: why.textContent,
      promise: /until it is back|not connected/i.test(
        document.body.textContent ?? "",
      ),
    }).toEqual({ said: "Changes are off.", promise: false });
  });

  // With a board saved on this device the saved line shows too: when it was
  // saved, and nothing more, the band above having said why.
  it("with a saved board, the saved line says only when it was saved", async () => {
    unreachable();
    keepBoardCopiesIn({
      load: async () => ({
        copy: applyChanges(null, wholeChanges(BOARD)),
        savedAt: "2026-10-12T08:00:00Z",
      }),
      save: async () => {},
    });
    try {
      act(() => {
        setLinkStatus("lost");
        setLinkRemoved(true);
      });
      render(<KanbanPage />);

      await screen.findByRole("button", { name: /^Open Release name/ });
      const stale = await screen.findByTestId("kanban-stale");
      expect({
        saved: /^Saved [^.]+\.$/.test(stale.textContent ?? ""),
        cause: CAUSE.test(document.body.textContent ?? ""),
        notConnected: /not connected/i.test(document.body.textContent ?? ""),
      }).toEqual({
        saved: true,
        cause: false,
        notConnected: false,
      });
    } finally {
      keepBoardCopiesIn(null);
    }
  });

  it("opening a saved card moves its saved status into the scrolling card body", async () => {
    unreachable();
    keepBoardCopiesIn({
      load: async () => ({
        copy: applyChanges(null, wholeChanges(BOARD)),
        savedAt: "2026-10-12T08:00:00Z",
      }),
      save: async () => {},
    });
    try {
      act(() => {
        setLinkStatus("lost");
        setLinkRemoved(true);
      });
      render(<KanbanPage />);
      const savedText = (await screen.findByTestId("kanban-stale")).textContent;
      fireEvent.click(
        await screen.findByRole("button", { name: /^Open Release name/ }),
      );
      const body = await screen.findByTestId("kanban-card-body");
      const saved = screen.getByTestId("kanban-stale");
      expect(body.contains(saved)).toBe(true);
      expect(saved.textContent).toBe(savedText);
    } finally {
      keepBoardCopiesIn(null);
    }
  });

  it("with a card open, the card says no failure, no retry and no cause", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    const body = await openCard();
    d.down();
    act(() => {
      setLinkStatus("lost");
      setLinkRemoved(true);
    });

    expect({
      board: within(body).queryByTestId("kanban-card-load-error"),
      feed: within(body).queryByTestId("kanban-card-feed-error"),
      retrying: /retrying/i.test(document.body.textContent ?? ""),
      cause: CAUSE.test(document.body.textContent ?? ""),
    }).toEqual({ board: null, feed: null, retrying: false, cause: false });
  });
});

/**
 * The link was not up yet, so no declaration was ever asked: the feed's
 * failure is the link's, and it says so in the link's words.
 */
describe("KanbanPage before the phone's first link", () => {
  it("the workflow feed names the link as the cause, never a missing declaration", async () => {
    unreachable();
    render(<KanbanPage />);

    await waitFor(() =>
      expect(screen.getByTestId("kanban-feed-error").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    // Both reads have settled: the declaration's failure had its chance.
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByTestId("kanban-feed-error").textContent).not.toMatch(
      /not declared/i,
    );
  });
});

describe("KanbanPage when a device board reply fails", () => {
  const boardRead = "hylla_kanban_board_since";

  afterEach(() => vi.useRealTimers());

  function renderLinkedBoard() {
    const wire = desktopSocket();
    const d = desktop({
      [boardRead]: (args) =>
        route(
          () => Promise.reject(new Error("unexpected local board read")),
          boardRead,
          args,
        ),
    });
    const rpc = createRpcClient(wire.socket, { maxFrame: SHIPPED_MAX_FRAME });
    installRpcLink(rpc);
    const page = render(<KanbanPage client={d.client} />);
    return {
      wire,
      close: () => {
        page.unmount();
        rpc.close();
      },
    };
  }

  it("shows the board timeout in the alert when the first reply never comes", async () => {
    vi.useFakeTimers();
    const { wire, close } = renderLinkedBoard();
    try {
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(wire.sent.map((call) => call.cmd)).toEqual([boardRead]);
      await act(() => vi.advanceTimersByTimeAsync(10_000));
      const alert = screen.getByTestId("kanban-error");
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.textContent).toContain("The board took too long to answer.");
    } finally {
      close();
    }
  });

  it("shows the desktop overload and offers Try again after three refused board reads", async () => {
    vi.useFakeTimers();
    const { wire, close } = renderLinkedBoard();
    const overload = "Too many board requests are waiting. Try again.";
    try {
      for (const [index, polls] of [0, 2, 4].entries()) {
        await act(() => vi.advanceTimersByTimeAsync(polls * POLL_INTERVAL_MS));
        expect(wire.sent).toHaveLength(index + 1);
        expect(wire.sent[index].cmd).toBe(boardRead);
        await act(async () => wire.refuse(overload));
      }
      const alert = screen.getByTestId("kanban-error");
      expect(alert.textContent).toContain(overload);
      expect(alert.textContent).toContain("Automatic retries stopped.");
      expect(
        within(alert).getByRole("button", { name: "Try again" }),
      ).toBeTruthy();

      await act(() => vi.advanceTimersByTimeAsync(16 * POLL_INTERVAL_MS));
      expect(wire.sent).toHaveLength(3);
    } finally {
      close();
    }
  });

  it("shows the failed part and update guidance in the alert when the desktop refuses cancellation", async () => {
    const { wire, close } = renderLinkedBoard();
    try {
      await waitFor(() => expect(wire.sent[0]?.cmd).toBe(boardRead));
      await act(async () => {
        wire.deliver({
          kind: "OK_SPLIT",
          id: wire.sent[0].id,
          split: {
            token: 5,
            kind: "json",
            total_bytes: 4,
            part_bytes: 2,
            sha256: "0".repeat(64),
          },
        });
        expect(wire.sent[1]).toMatchObject({
          cmd: "rpc_part",
          args: { token: 5, offset: 0 },
        });
        wire.refuse("The board part is no longer available.");
      });
      expect(wire.sent[2]).toMatchObject({
        cmd: "rpc_parts_cancel",
        args: { token: 5 },
      });
      await act(async () =>
        wire.refuse("rpc_parts_cancel is not declared in this desktop"),
      );
      const alert = screen.getByTestId("kanban-error");
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.textContent).toContain(
        "The board part is no longer available. Update the desktop app so this device can release unfinished board replies.",
      );
    } finally {
      close();
    }
  });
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
function goingDown(pollMs = POLL_INTERVAL_MS) {
  let up = true;
  const d = desktop({
    hylla_board_sync_settings: () => ({
      ...TEST_BOARD_SYNC,
      mark_poll_ms: pollMs,
    }),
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
    up: () => {
      up = true;
    },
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
  it("offers manual retry only in the open card after automatic retries stop", async () => {
    const { setRemoteInvoker } = await import("@/mobile/ipc/routes");
    const d = goingDown(30);
    setRemoteInvoker(async () => {
      throw new Error("unused");
    });
    try {
      render(<KanbanPage client={d.client} />);
      const body = await openCard();
      d.down();
      const retry = await within(body).findByRole(
        "button",
        { name: "Try again" },
        { timeout: POLL_INTERVAL_MS * 15 },
      );
      expect(
        within(body).getByTestId("kanban-card-load-error").textContent,
      ).toContain("Automatic retries stopped");
      expect(screen.queryByTestId("kanban-error")).toBeNull();
      d.up();
      fireEvent.click(retry);
      await waitFor(() =>
        expect(within(body).queryByTestId("kanban-card-load-error")).toBeNull(),
      );
    } finally {
      setRemoteInvoker(null);
    }
  });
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
 * A board whose reads fail may change unseen, as with the link lost. With the
 * link up, the line says the board could not be read, never "not connected".
 */
describe("KanbanPage when the board cannot be read with the link up", () => {
  const COULD_NOT_READ =
    /^Saved .+\. The board could not be read from your computer, so this may be out of date\.$/;

  it("says the board shown may be out of date because it could not be read", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    await screen.findByTestId("kanban-new-card-open");
    expect(screen.queryByTestId("kanban-stale")).toBeNull();

    d.down();
    const stale = await screen.findByTestId(
      "kanban-stale",
      {},
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    expect(stale.getAttribute("role")).toBe("status");
    expect(stale.textContent).toMatch(COULD_NOT_READ);
    expect(stale.textContent).not.toMatch(/not connected/i);
    // The board read before stays shown.
    expect(
      screen.getByRole("button", { name: /^Open Release name/ }),
    ).toBeTruthy();
  });

  it("with a card open, the card still says why the board cannot be read", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    const body = await openCard();
    d.down();

    await waitFor(
      () => {
        expect(screen.getByTestId("kanban-stale").textContent).toMatch(
          COULD_NOT_READ,
        );
        expect(
          within(body).getByTestId("kanban-card-load-error").textContent,
        ).toContain(BOARD_DOWN);
      },
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    expect(screen.queryByTestId("kanban-error")).toBeNull();
  });

  // The board matched in this run, and the link is up: a change still
  // reaches the desktop, so changes stay on.
  it("keeps changes on when the board matched before", async () => {
    const d = goingDown();
    render(<KanbanPage client={d.client} />);
    const newCard = await screen.findByTestId("kanban-new-card-open");

    d.down();
    const stale = await screen.findByTestId(
      "kanban-stale",
      {},
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    expect(stale.textContent).toMatch(COULD_NOT_READ);
    expect(screen.queryByTestId("kanban-writes-off")).toBeNull();
    expect((newCard as HTMLButtonElement).disabled).toBe(false);
  });

  // A saved board never matched in this run may be far behind the desktop:
  // changes stay off until a read matches it.
  it("keeps changes off on a saved board that has not matched yet", async () => {
    desktop({
      hylla_kanban_board: () => {
        throw BOARD_DOWN;
      },
      hylla_kanban_board_mark: () => {
        throw BOARD_DOWN;
      },
    });
    keepBoardCopiesIn({
      load: async () => ({
        copy: applyChanges(null, wholeChanges(BOARD)),
        savedAt: "2026-10-12T08:00:00Z",
      }),
      save: async () => {},
    });
    try {
      render(<KanbanPage />);
      await waitFor(() =>
        expect(screen.getByTestId("kanban-stale").textContent).toMatch(
          COULD_NOT_READ,
        ),
      );
      expect(screen.getByTestId("kanban-writes-off")).toBeTruthy();
      expect(
        (screen.getByTestId("kanban-new-card-open") as HTMLButtonElement)
          .disabled,
      ).toBe(true);
    } finally {
      keepBoardCopiesIn(null);
    }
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
