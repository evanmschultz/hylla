// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { RemoteError } from "@/lib/remote/rpcClient";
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
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";
import { openPinnedBox } from "./pinnedBox.test-support";

/**
 * A board that cannot be read is polled on, once a second, for as long as it
 * stays so. A poll that fails as the one before did changes nothing shown, so
 * nothing on the page is drawn again for it: on a phone that is battery.
 */

const POLL = TEST_BOARD_SYNC.mark_poll_ms;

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
  // Polls run on timers the test moves; real time still flows for waits.
  vi.useFakeTimers({ shouldAdvanceTime: true });
});
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/k1";

function card(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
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
    ...over,
  };
}

function boardOf(free: KanbanFreeCard): KanbanBoard {
  return {
    columns: [{ name: "waiting_on_human", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [free],
    person: "developer",
    recipients_default: ["lead"],
  };
}

/**
 * A desktop whose board and workflow feed read until `down`, then fail with
 * `why`, until `up`. `more` answers other commands.
 */
function goingDown(
  why: (cmd: string) => unknown,
  free: KanbanFreeCard = card(),
  more: Record<string, Answer> = {},
) {
  let isUp = true;
  const or =
    <T,>(cmd: string, answer: () => T) =>
    () => {
      if (isUp) return answer();
      throw why(cmd);
    };
  const d = desktop({
    hylla_kanban_board: or("hylla_kanban_board", () => boardOf(free)),
    hylla_kanban_board_mark: or("hylla_kanban_board_mark", () => ({
      mark: "1",
    })),
    hylla_workflow_events: or("hylla_workflow_events", () => ({
      items: [],
      truncated: false,
    })),
    ...more,
  });
  return {
    ...d,
    isUp: () => isUp,
    down: () => {
      isUp = false;
    },
    up: () => {
      isUp = true;
    },
  };
}

async function poll(times = 1): Promise<void> {
  for (let i = 0; i < times; i += 1)
    await act(() => vi.advanceTimersByTimeAsync(POLL));
}

async function openTheCard(): Promise<HTMLElement> {
  fireEvent.click(
    await screen.findByRole("button", { name: /^Open Release name/ }),
  );
  return screen.findByTestId("kanban-card-body");
}

/**
 * With a card open, the reads fail with `why`: once the failure is said, five
 * more failed polls draw nothing, and a read that lands takes it away.
 */
async function quietWhileDown(why: (cmd: string) => unknown): Promise<void> {
  const d = goingDown(why);
  let drawn = 0;
  render(
    <Profiler id="board" onRender={() => (drawn += 1)}>
      <KanbanPage client={d.client} />
    </Profiler>,
  );
  const body = await openTheCard();
  d.down();
  await waitFor(
    () => {
      within(body).getByTestId("kanban-card-load-error");
      within(body).getByTestId("kanban-card-feed-error");
    },
    { timeout: POLL * 4 },
  );
  await poll();

  const shown = drawn;
  const marks = d.calls("hylla_kanban_board_mark").length;
  await poll(5);

  expect({
    polled: d.calls("hylla_kanban_board_mark").length - marks,
    drawnAgain: drawn - shown,
    said: within(body).queryByTestId("kanban-card-load-error") !== null,
  }).toEqual({ polled: 5, drawnAgain: 0, said: true });

  d.up();
  await poll(2);
  await waitFor(() => {
    expect(within(body).queryByTestId("kanban-card-load-error")).toBeNull();
    expect(within(body).queryByTestId("kanban-card-feed-error")).toBeNull();
  });
}

describe("KanbanPage with a card open while every read fails", () => {
  it("draws nothing again once the board's failure is said", async () => {
    await quietWhileDown(() => "the board's store is locked");
  }, 20_000);

  it("draws nothing again once the phone's link failure is said", async () => {
    await quietWhileDown((cmd) => new RemoteNotConnected(cmd));
  }, 20_000);

  // A comment that left with no reply may be saved: each failed poll is the
  // moment to look again, and the card is read once for each.
  it("a comment with no reply is looked for once on each failed poll", async () => {
    const d = goingDown(
      () => "the board's store is locked",
      card({ questions: [] }),
      {
        hylla_card_comment: () => {
          d.down();
          throw new RemoteError("disconnected", "reply lost after commit");
        },
        // The comment is not found: it is looked for again on the next miss.
        hylla_kanban_card: () => ({
          card: null,
          free_card: card({ questions: [] }),
        }),
      },
    );
    render(<KanbanPage client={d.client} />);
    await openTheCard();
    openPinnedBox();
    const form = await screen.findByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Fjord." },
    });
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await within(form).findByText("No reply yet");
    await poll();

    const looked = d.calls("hylla_kanban_card").length;
    await poll(3);
    expect(d.calls("hylla_kanban_card").length - looked).toBe(3);
  }, 20_000);
});

/**
 * Misses that came while a box was idle are not news to a send that starts
 * later: only a miss after the send gave up is a moment to look again.
 */
describe("KanbanPage with misses before a send", () => {
  const WHY = "the board's store is locked";

  /** The card's own reads: each one is a look for a send with no reply. */
  const looksOf = (d: { calls: (cmd: string) => unknown[] }) => () =>
    d.calls("hylla_kanban_card").length;

  /** The board fails `times` polls with the link up, then reads again. */
  async function missWhileIdle(
    d: ReturnType<typeof goingDown>,
    body: HTMLElement,
    times: number,
  ): Promise<void> {
    d.down();
    await waitFor(() => within(body).getByTestId("kanban-card-load-error"), {
      timeout: POLL * 4,
    });
    await poll(times);
    d.up();
    await poll();
    await waitFor(
      () =>
        expect(within(body).queryByTestId("kanban-card-load-error")).toBeNull(),
      { timeout: POLL * 3 },
    );
  }

  it("an answer that gave up checks on the next miss alone, then hands the box back", async () => {
    // While holding, a mark read waits until the test ends it with a miss:
    // the board is then read at no other moment.
    let holding = false;
    const held: (() => void)[] = [];
    const d = goingDown(() => WHY, card(), {
      hylla_kanban_board_mark: () => {
        if (holding)
          return new Promise((_, reject) => held.push(() => reject(WHY)));
        if (d.isUp()) return { mark: "1" };
        throw WHY;
      },
      // The desktop never answers; the client gives up at its own deadline.
      hylla_card_answer: () => {
        d.down();
        return new Promise(() => {});
      },
    });
    const looks = looksOf(d);
    render(<KanbanPage client={d.client} />);
    const body = await openTheCard();
    openPinnedBox();
    const box = (await screen.findByLabelText(
      /^Your reply to:/,
    )) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Fjord." } });
    const before = looks();

    await missWhileIdle(d, body, 3);
    expect(looks()).toBe(before);

    const form = screen.getByTestId("kanban-answer-form");
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    // More misses while the answer is on its way, up to a second before its
    // deadline. A mark read held from then is still well inside its own.
    await poll(HTTP_TIMEOUT_MS / POLL - 1);
    holding = true;
    await poll(2);
    await within(form).findByTestId("kanban-answer-checking");
    expect(held.length).toBe(1);

    // Starting to check is no miss: nothing is read for it.
    await poll(2);
    expect({
      looked: looks() - before,
      checking: within(form).queryByTestId("kanban-answer-checking") !== null,
    }).toEqual({ looked: 0, checking: true });

    // The next miss: one look, which fails as the board does.
    await act(async () => {
      held.shift()?.();
    });
    const alert = await within(form).findByRole(
      "alert",
      {},
      { timeout: POLL * 3 },
    );
    expect(alert.textContent).toContain("No response yet");
    expect(alert.textContent).toContain(WHY);
    expect(looks() - before).toBe(1);
    expect(within(form).queryByTestId("kanban-answer-checking")).toBeNull();
    expect(box.value).toBe("Fjord.");
    expect(box.disabled).toBe(false);
    expect(
      (
        within(form).getByRole("button", {
          name: "Send reply",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);

    // Later misses look no more: the box is handed back.
    holding = false;
    for (const end of held.splice(0)) await act(async () => end());
    await poll(2);
    expect(looks() - before).toBe(1);
  }, 30_000);

  it("a comment with no reply looks once per miss after it, never for misses before", async () => {
    let saved = false;
    let key = "";
    const d = goingDown(() => WHY, card({ questions: [] }), {
      hylla_card_comment: ({ request }) => {
        key = (request as { key: string }).key;
        d.down();
        throw new RemoteError("disconnected", "reply lost after commit");
      },
      hylla_kanban_card: () => ({
        card: null,
        free_card: card({
          questions: [],
          comments: saved
            ? [
                {
                  id: `hylla.work@main/comment/${key}`,
                  author: "developer",
                  body: "Fjord.",
                },
              ]
            : [],
        }),
      }),
    });
    const looks = looksOf(d);
    render(<KanbanPage client={d.client} />);
    const body = await openTheCard();
    openPinnedBox();
    const form = await screen.findByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Fjord." } });

    const idle = looks();
    await missWhileIdle(d, body, 3);
    expect(looks()).toBe(idle);

    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await within(form).findByText("No reply yet");
    await act(async () => {});
    const before = looks();
    expect(before).toBe(idle);

    await poll();
    expect(looks() - before).toBe(1);
    await poll(2);
    expect(looks() - before).toBe(3);
    expect(within(form).queryByText("No reply yet")).not.toBeNull();
    expect(box.value).toBe("Fjord.");

    // The next look finds it saved: the box empties and stops looking.
    saved = true;
    await poll();
    await waitFor(() => expect(box.value).toBe(""), { timeout: POLL * 3 });
    expect(looks() - before).toBe(4);
    expect(within(form).queryByText("No reply yet")).toBeNull();
    await poll(2);
    expect(looks() - before).toBe(4);
  }, 30_000);
});
