// @vitest-environment jsdom
/**
 * The board draws only the cards near view (card
 * speed-1-window-the-board-2026-11-12). A reveal or a followed move draws at
 * most two pages more of a column; a card farther down is not drawn, and
 * focus goes to its column's heading, never to the page.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import {
  pendingQuestion,
  requestQuestion,
  settleQuestion,
} from "@/lib/questionLink";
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

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/** An engine that can say what is near view, though nothing ever is. */
class Watch {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }
}

const CARDS = 200;
const FAR_Q = "hylla.work@main/question/far";
/** The most tiles a reveal or a followed move may add to a column: two pages. */
const BOUND = 60;

function card(i: number): KanbanFreeCard {
  return {
    id: `hylla.work@main/card/k${i}`,
    title: `Card ${i}`,
    column: "backlog",
    branch: null,
    body: "",
    version: `v${i}`,
    author: "orchestrator",
    created_seq: i + 1,
    topped_seq: i + 1,
    updated_seq: i + 1,
    comments: [],
    questions: [],
    outcomes: [],
  };
}

/** One column of `n` cards; the card at `at` asks the question a link opens. */
function longColumn(n = CARDS, at = n - 1): KanbanBoard {
  const cards = Array.from({ length: n }, (_, i) => card(i));
  cards[at].questions.push({
    id: FAR_Q,
    author: "orchestrator",
    title: "Far down?",
    body: "It is the last card.",
    caused_by: null,
    answers: [],
  });
  return {
    columns: [{ name: "backlog", position: 0, order: cards.map((c) => c.id) }],
    runs: [],
    cards: [],
    free_cards: cards,
    person: "developer",
  };
}

// Each tile's own button carries its card's id. Found by tag and by value:
// jsdom matches such a selector many times faster than a scan of every tile,
// and the key bursts below read the board after each press.
const drawn = (id: string) =>
  document.querySelector<HTMLElement>(`button[data-board-card-id="${id}"]`) ??
  undefined;

beforeEach(() => {
  stubDraftStorage();
  vi.stubGlobal("IntersectionObserver", Watch);
});
afterEach(() => {
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

/** The tiles a first draw shows of a long column. */
const PAGE = 30;

/** The row naming a column and its count: where focus goes for a far card. */
const heading = (column: string) =>
  document.querySelector(`section[data-column="${column}"] [data-column-label]`)
    ?.parentElement;

/** Opens the card at `at` of an `n`-card column by a link, then goes back. */
async function openByLinkAndBack(n: number, at: number): Promise<void> {
  render(
    <KanbanPage
      client={desktop({ hylla_kanban_board: () => longColumn(n, at) }).client}
    />,
  );
  await screen.findByTestId("kanban-board");
  await waitFor(() => expect(drawn(card(0).id)).toBeDefined());
  // A window, not the whole column.
  expect(drawn(card(at).id)).toBeUndefined();

  act(() => requestQuestion(FAR_Q));
  await screen.findByRole("region", { name: `Card ${at}` });

  fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
    key: "Escape",
  });
  await waitFor(() =>
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
  );
}

describe("KanbanPage with a windowed board", () => {
  for (const [n, at] of [
    [CARDS, CARDS - 1],
    [800, 700],
  ]) {
    it(`a card a link opened at place ${at + 1} of ${n} is not drawn; the way back focuses its column's heading`, async () => {
      await openByLinkAndBack(n, at);
      expect(tilesIn("backlog")).toBe(PAGE);
      expect(drawn(card(at).id)).toBeUndefined();
      expect(heading("backlog")).toBeDefined();
      expect(document.activeElement).toBe(heading("backlog"));
    });
  }

  it("a card a link opened within reach is drawn, and focused on the way back", async () => {
    await openByLinkAndBack(CARDS, 45);
    expect(document.activeElement).toBe(drawn(card(45).id));
    expect(tilesIn("backlog")).toBeLessThanOrEqual(PAGE + BOUND);
  });
});
describe("the way back from a sub-card a link opened", () => {
  /** Opens card `id` by a link to it, then closes it with Escape. */
  async function openByLinkAndClose(board: KanbanBoard, id: string) {
    render(
      <KanbanPage
        client={desktop({ hylla_kanban_board: () => board }).client}
      />,
    );
    await screen.findByTestId("kanban-board");
    act(() => requestQuestion(id));
    await screen.findByTestId("kanban-card-detail");
    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
  }

  const under = (i: number, parent: string): KanbanFreeCard => ({
    ...card(i),
    parent,
  });

  it("focuses the tile of its nearest ancestor on the board", async () => {
    const top = card(0);
    const mid = under(1, top.id);
    const sub = under(2, mid.id);
    await openByLinkAndClose(
      {
        columns: [{ name: "backlog", position: 0 }],
        runs: [],
        cards: [],
        free_cards: [top, mid, sub],
        person: "developer",
      },
      sub.id,
    );
    expect(drawn(top.id)).toBeDefined();
    expect(document.activeElement).toBe(drawn(top.id));
  });

  it("with no ancestor on the board, even in a stored loop, focuses the header's Columns button", async () => {
    const a = under(1, card(2).id);
    const b = under(2, a.id);
    await openByLinkAndClose(
      {
        columns: [{ name: "backlog", position: 0 }],
        runs: [],
        cards: [],
        free_cards: [card(0), a, b],
        person: "developer",
      },
      a.id,
    );
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Columns" }),
    );
  });
});

const LONG = { done: 800, backlog: 203 } as const;
const LABELS: Record<string, string> = {
  todo: "To do",
  done: "Done",
  backlog: "Backlog",
};

const ID = (key: string) => `hylla.work@main/card/${key}`;

function placed(key: string, column: string, i: number): KanbanFreeCard {
  return { ...card(i), id: ID(key), title: `Card ${key}`, column };
}

/**
 * A short column beside an 800-card Done and a 203-card Backlog. The desktop
 * moves a card as it is told, so the board read after a move holds it there.
 */
function movingDesk(pinned: readonly string[] = []) {
  const cards: KanbanFreeCard[] = [
    placed("t0", "todo", 0),
    placed("t1", "todo", 1),
  ];
  for (const c of cards) if (pinned.includes(c.id)) c.pinned = true;
  for (const [column, n] of Object.entries(LONG)) {
    for (let i = 0; i < n; i++)
      cards.push(placed(`${column}${i}`, column, cards.length));
  }
  let board: KanbanBoard = {
    columns: ["todo", "done", "backlog"].map((name, position) => ({
      name,
      label: LABELS[name],
      position,
      order: cards.filter((c) => c.column === name).map((c) => c.id),
    })),
    runs: [],
    cards: [],
    free_cards: cards,
    person: "developer",
  };
  /** Puts card `id` at `position` in `column`, as a move by anyone does. */
  const move = (id: string, column: string, position: number) => {
    board = {
      ...board,
      columns: board.columns.map((c) => {
        const order = (c.order ?? []).filter((k) => k !== id);
        if (c.name === column) order.splice(position, 0, id);
        return { ...c, order };
      }),
      free_cards: board.free_cards.map((c) =>
        c.id === id ? { ...c, column, version: `${c.version}+` } : c,
      ),
    };
  };
  const desk = desktop({
    // Polled often, so a write by another session is read soon after.
    hylla_board_sync_settings: () => ({
      mark_poll_ms: 20,
      archived_page_bytes: 262144,
      comment_timeout_ms: 60_000,
    }),
    hylla_kanban_board: () => board,
    hylla_card_move: ({ request }) => {
      const r = request as {
        card_id: string;
        column: string;
        position?: number;
      };
      // A move that names no place puts the card at the column's end.
      const end = (board.columns.find((c) => c.name === r.column)?.order ?? [])
        .length;
      move(r.card_id, r.column, r.position ?? end);
      return {
        card_id: r.card_id,
        version: "next",
        column: r.column,
        archived: false,
      };
    },
  });
  return { ...desk, move };
}

const tilesIn = (column: string) =>
  document
    .querySelector(`section[data-column="${column}"]`)
    ?.querySelectorAll("button[data-board-card-id]").length ?? 0;

describe("a move on a windowed board draws no more than focus needs", () => {
  for (const [column, n] of Object.entries(LONG)) {
    const label = LABELS[column];
    // The board's face has no state chip (card "Board UI Fixes"): a card
    // moves to a column's end from its opened card's state chip.
    it(`an opened card's state chip move to the end of a ${n}-card column keeps its window`, async () => {
      const desk = movingDesk();
      render(<KanbanPage client={desk.client} />);
      await screen.findByTestId("kanban-board");
      await waitFor(() => expect(tilesIn(column)).toBe(PAGE));

      fireEvent.click(
        await screen.findByRole("button", { name: /^Open Card t0/ }),
      );
      const detail = await screen.findByTestId("kanban-card-detail");
      fireEvent.change(
        within(detail).getByRole("combobox", { name: "State of Card t0" }),
        { target: { value: column } },
      );
      await waitFor(() =>
        expect(screen.getByTestId(`kanban-count-${column}`).textContent).toBe(
          String(n + 1),
        ),
      );
      // Sent with no place: the desktop puts it at the column's end.
      expect(desk.calls("hylla_card_move")).toHaveLength(1);
      expect(desk.calls("hylla_card_move")[0]).toMatchObject({
        request: { card_id: ID("t0"), column },
      });
      fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
        key: "Escape",
      });
      await waitFor(() =>
        expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
      );
      // Too far down to draw: its column's heading takes focus instead.
      expect(tilesIn(column)).toBe(PAGE);
      expect(drawn(ID("t0"))).toBeUndefined();
      expect(
        document.activeElement?.closest("section")?.getAttribute("aria-label"),
      ).toBe(label);
      expect(
        (document.activeElement as HTMLElement).hasAttribute(
          "data-column-heading",
        ),
      ).toBe(true);
    });
  }

  it("an agent moving the card last opened to a column's end keeps its window", async () => {
    const desk = movingDesk();
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    fireEvent.click(
      await screen.findByRole("button", { name: /^Open Card t0/ }),
    );
    await screen.findByTestId("kanban-card-detail");
    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(document.activeElement).toBe(drawn(ID("t0")));

    // Another session moves it to Done's end.
    desk.move(ID("t0"), "done", LONG.done);
    desk.wrote();
    await waitFor(() =>
      expect(screen.getByTestId("kanban-count-done").textContent).toBe(
        String(LONG.done + 1),
      ),
    );
    expect(tilesIn("done")).toBe(PAGE);
  });

  it("a key move past the drawn end keeps the card drawn and focused", async () => {
    const desk = movingDesk();
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    const start = await waitFor(() => {
      const el = drawn(ID("done5"));
      expect(el).toBeDefined();
      return el as HTMLElement;
    });
    act(() => start.focus());
    const presses = 2 * PAGE;
    for (let i = 0; i < presses; i++)
      fireEvent.keyDown(drawn(ID("done5")) as HTMLElement, {
        key: "ArrowDown",
        altKey: true,
      });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        `Moved “Card done5” to place ${5 + presses + 1} in Done.`,
      ),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(drawn(ID("done5"))),
    );
    expect(tilesIn("done")).toBeLessThan(LONG.done);
  });

  it("a card moved from its open view to the end of an 800-card column leaves that column's window; the way back focuses its heading", async () => {
    const desk = movingDesk();
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    await waitFor(() => expect(tilesIn("done")).toBe(PAGE));
    // The last card of the short column.
    fireEvent.click(
      await screen.findByRole("button", { name: /^Open Card t1/ }),
    );
    const detail = await screen.findByTestId("kanban-card-detail");
    await pickCardAction("Move right to Done", detail);
    await waitFor(() =>
      expect(screen.getByTestId("kanban-count-done").textContent).toBe(
        String(LONG.done + 1),
      ),
    );
    expect(desk.calls("hylla_card_move")).toEqual([
      { request: { card_id: ID("t1"), card_version: "v1", column: "done" } },
    ]);
    fireEvent.keyDown(screen.getByTestId("kanban-card-detail"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(tilesIn("done")).toBe(PAGE);
    expect(drawn(ID("t1"))).toBeUndefined();
    expect(heading("done")).toBeDefined();
    expect(document.activeElement).toBe(heading("done"));
  });

  it("a key burst landing past the bound in an 800-card column draws no more of it; focus goes to its heading", async () => {
    const desk = movingDesk();
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    const start = await waitFor(() => {
      const el = drawn(ID("done5"));
      expect(el).toBeDefined();
      return el as HTMLElement;
    });
    act(() => start.focus());
    // To place 81: the card and its lead are 61 tiles past the 30 drawn.
    // The true end of a long column, against every card drawn, is proven
    // on KanbanBoardView itself.
    const presses = 75;
    let most = 0;
    for (let i = 0; i < presses; i++) {
      fireEvent.keyDown(drawn(ID("done5")) as HTMLElement, {
        key: "ArrowDown",
        altKey: true,
      });
      most = Math.max(most, tilesIn("done"));
    }
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        `Moved “Card done5” to place ${5 + presses + 1} in Done.`,
      ),
    );
    expect(desk.calls("hylla_card_move")).toEqual([
      {
        request: {
          card_id: ID("done5"),
          card_version: "v7",
          column: "done",
          position: 5 + presses,
        },
      },
    ]);
    expect(drawn(ID("done5"))).toBeUndefined();
    await waitFor(() => expect(document.activeElement).toBe(heading("done")));
    expect(most).toBeLessThanOrEqual(PAGE + BOUND);
    expect(tilesIn("done")).toBeLessThanOrEqual(PAGE + BOUND);
  });

  it("a pinned card moved by key into an 800-card column draws at most a bound more of it", async () => {
    const desk = movingDesk([ID("t0")]);
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    const t0 = await screen.findByRole("button", { name: /^Open Card t0/ });
    act(() => t0.focus());
    fireEvent.keyDown(t0, { key: "ArrowRight", altKey: true });
    const planned = tilesIn("done");
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card t0” to Done. It is pinned, so it stays at the top.",
      ),
    );
    expect(desk.calls("hylla_card_move")).toEqual([
      {
        request: {
          card_id: ID("t0"),
          card_version: "v0",
          column: "done",
          position: LONG.done,
        },
      },
    ]);
    expect(planned).toBeLessThanOrEqual(PAGE + BOUND);
    expect(tilesIn("done")).toBeLessThanOrEqual(PAGE + BOUND);
    // Pinned, it shows at the column's top, so focus follows it there.
    await waitFor(() => expect(document.activeElement).toBe(drawn(ID("t0"))));
  });

  it("an agent moving a card the person moved by key to a column's end keeps its window", async () => {
    const desk = movingDesk();
    render(<KanbanPage client={desk.client} />);
    await screen.findByTestId("kanban-board");
    const t0 = await screen.findByRole("button", { name: /^Open Card t0/ });
    act(() => t0.focus());
    fireEvent.keyDown(t0, { key: "ArrowDown", altKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card t0” to place 2 in To do.",
      ),
    );

    // Another session moves it to Done's end.
    desk.move(ID("t0"), "done", LONG.done);
    desk.wrote();
    await waitFor(() =>
      expect(screen.getByTestId("kanban-count-done").textContent).toBe(
        String(LONG.done + 1),
      ),
    );
    expect(tilesIn("done")).toBe(PAGE);
  });
});
