// @vitest-environment jsdom

import {
  answerBoardRead,
  NOT_A_BOARD_READ,
  wholeChanges,
} from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  createHyllaClient,
  type KanbanArchivedPage,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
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
import { ringOf } from "./focusRing.test-support";
import KanbanPage from "./KanbanPage";

// The page, its board and Hylla's own client run for real; only the desktop
// answers, through Tauri's own IPC mock, at the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

// The test's engine has no worker: each layout asked is recorded by its
// box and tie counts, and fails as it would without one.
const { laidOut } = vi.hoisted(() => ({ laidOut: [] as string[] }));
vi.mock("@/features/flow/layout/levelLayoutClient", () => ({
  createLevelLayoutClient: () => ({
    layout: (graph: { width: Float64Array; upper: Int32Array }) => {
      laidOut.push(`${graph.width.length} boxes, ${graph.upper.length} ties`);
      return Promise.reject(new Error("no worker in the test"));
    },
    dispose: () => {},
  }),
}));

const ID = (key: string) => `hylla.work@main/card/${key}`;

let board: KanbanBoard;
/** The Archived lane, which the board read only counts. */
let archivedCards: KanbanFreeCard[];
let sent: { cmd: string; args: Record<string, unknown> }[];
let refuse: string | null;
/** The app's `settings` store on this device, by key. */
let kept: Map<string, unknown>;

/** The lane's one page, as the desktop reads it. */
function archivedPage(): KanbanArchivedPage {
  return {
    at: 1,
    cards: archivedCards,
    next: null,
    total: archivedCards.length,
  };
}

/** The board's lazy reads answered from `board`, else a refusal. */
function boardRead(cmd: string, args: Record<string, unknown>): unknown {
  const read = answerBoardRead(cmd, args, board);
  if (read === NOT_A_BOARD_READ) throw `the test's desktop has no ${cmd}`;
  return read;
}

function card(
  key: string,
  column: string,
  seq: number,
  position: number | null,
): KanbanFreeCard {
  return {
    id: ID(key),
    title: `Card ${key}`,
    column,
    branch: null,
    body: "",
    version: `${key}-v`,
    author: "orchestrator",
    created_seq: seq,
    topped_seq: seq,
    updated_seq: seq,
    comments: [],
    questions: [],
    outcomes: [],
    position,
  };
}

beforeEach(() => {
  stubDraftStorage();
  refuse = null;
  sent = [];
  kept = new Map();
  board = {
    columns: [
      {
        name: "backlog",
        label: "Backlog",
        position: 0,
        order: [ID("a"), ID("run-step"), ID("b"), ID("e")],
      },
      { name: "done", label: "Done", position: 1, order: [ID("c")] },
      { name: "later", label: "Later", position: 2, hidden: true },
    ],
    runs: [],
    cards: [],
    free_cards: [
      card("a", "backlog", 10, 0),
      card("b", "backlog", 40, 2),
      card("e", "backlog", 50, 3),
      card("c", "done", 30, 0),
    ],
    archived_count: 1,
    archived_lane_shown: true,
  };
  archivedCards = [{ ...card("z", "done", 5, null), archived: true }];
  let mark = 0;
  mockWindows("main");
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    sent.push({ cmd, args });
    switch (cmd) {
      case "hylla_kanban_board":
        return board;
      case "hylla_kanban_archived":
        return archivedPage();
      case "hylla_kanban_board_mark":
        mark += 1;
        return { mark: String(mark) };
      case "hylla_app_store_get":
        return kept.get(args.key as string) ?? null;
      case "hylla_app_store_set":
        kept.set(args.key as string, args.value);
        return null;
      case "hylla_kanban_board_graph":
        return {
          cards: board.free_cards.map((c) => ({
            id: c.id,
            key: c.id,
            title: c.title,
            column: c.column,
            archived: false,
          })),
          edges: board.free_cards.flatMap((c) =>
            c.parent === undefined
              ? []
              : [{ from: c.id, to: c.parent, kind: "parent" }],
          ),
          left_out: {
            cards: 0,
            not_shown: 0,
            ties_unread: false,
            links_elsewhere: 0,
            waits_elsewhere: 0,
            waits_out_of_sight: 0,
            duties_unreadable: 0,
            archived: 1,
            ties: 0,
          },
        };
      case "hylla_workflow_events":
        return { items: [], truncated: false };
      case "hylla_board_column":
        return board.columns;
      case "hylla_board_search":
        return {
          at_seq: 1,
          cards: [],
          matched: { exactly: 0 },
          truncated: false,
          next_cursor: null,
          modes: ["keyword"],
        };
      case "hylla_card_move":
      case "hylla_card_restore": {
        if (refuse !== null) throw refuse;
        const request = args.request as { card_id: string };
        return {
          card_id: request.card_id,
          version: "next",
          column: "backlog",
          archived: false,
        };
      }
      default:
        return boardRead(cmd, args);
    }
  });
});
afterEach(() => {
  cleanup();
  clearMocks();
  laidOut.length = 0;
});

function page() {
  return render(
    <KanbanPage client={createHyllaClient({ transport: { kind: "tauri" } })} />,
  );
}

const calls = (cmd: string) =>
  sent.filter((s) => s.cmd === cmd).map((s) => s.args);

describe("moving cards on the board", () => {
  it("shows cards in the board's own order by default", async () => {
    page();
    const backlog = await screen.findByRole("region", { name: "Backlog" });
    await waitFor(() =>
      expect(
        [...backlog.querySelectorAll("[data-board-card-id]")].map((e) =>
          e.getAttribute("data-board-card-id"),
        ),
      ).toEqual([ID("a"), ID("b"), ID("e")]),
    );
  });

  it("Alt and an arrow moves a card to its place in the column's whole order, and says so", async () => {
    page();
    const b = await screen.findByRole("button", { name: /^Open Card b/ });
    fireEvent.keyDown(b, { key: "ArrowUp", altKey: true });
    await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
    // Above "a", which is first in the whole order.
    expect(calls("hylla_card_move")[0]).toEqual({
      request: {
        card_id: ID("b"),
        card_version: "b-v",
        column: "backlog",
        position: 0,
      },
    });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card b” to place 1 in Backlog.",
      ),
    );
  });

  // The screen shows a, b, e; the whole order holds a run's step between a
  // and b. Above e is place 1 on screen and place 2 in the whole order.
  it("a place on screen is counted in the column's whole order, past what the screen leaves out", async () => {
    page();
    const a = await screen.findByRole("button", { name: /^Open Card a/ });
    fireEvent.keyDown(a, { key: "ArrowDown", altKey: true });
    await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
    expect(calls("hylla_card_move")[0]).toEqual({
      request: {
        card_id: ID("a"),
        card_version: "a-v",
        column: "backlog",
        position: 2,
      },
    });
  });

  it("a move to the next column lands it on top there", async () => {
    page();
    const e = await screen.findByRole("button", { name: /^Open Card e/ });
    fireEvent.keyDown(e, { key: "ArrowRight", altKey: true });
    await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
    expect(calls("hylla_card_move")[0]).toEqual({
      request: {
        card_id: ID("e"),
        card_version: "e-v",
        column: "done",
        position: 0,
      },
    });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card e” to place 1 in Done.",
      ),
    );
  });

  // Found by the check on the real app: forty quick presses while a move was
  // on its way made no net move, and nothing said so; then each press wrote
  // its own line in the card's thread.
  describe("a run of key presses", () => {
    /**
     * A desktop whose moves wait for `release`, then really move the card.
     * With `readsFail` set, every board read after that fails.
     */
    function slowDesktop(): {
      release: () => void;
      readsFail: () => void;
      readsWork: () => void;
    } {
      let gates: (() => void)[] = [];
      let mark = 0;
      let down = false;
      mockIPC(async (cmd, raw) => {
        const args = (raw ?? {}) as Record<string, unknown>;
        sent.push({ cmd, args });
        switch (cmd) {
          case "hylla_kanban_board_since":
            if (down) throw "the desktop did not answer";
            return wholeChanges(board);
          case "hylla_kanban_board_mark":
            if (down) throw "the desktop did not answer";
            mark += 1;
            return { mark: String(mark) };
          case "hylla_workflow_events":
            return { items: [], truncated: false };
          case "hylla_card_move": {
            await new Promise<void>((go) => gates.push(go));
            if (refuse !== null) throw refuse;
            const r = args.request as {
              card_id: string;
              column: string;
              position: number;
            };
            const moved = board.free_cards.find((c) => c.id === r.card_id);
            if (moved === undefined) throw "no such card";
            const version = `${moved.version}+`;
            const columns = board.columns.map((c) => {
              const rest = (c.order ?? []).filter((id) => id !== r.card_id);
              if (c.name === r.column) rest.splice(r.position, 0, r.card_id);
              return { ...c, order: rest };
            });
            const at = (c: KanbanFreeCard, column: string) =>
              columns.find((k) => k.name === column)?.order.indexOf(c.id) ??
              null;
            board = {
              ...board,
              columns,
              free_cards: board.free_cards.map((c) =>
                c.id === r.card_id
                  ? {
                      ...c,
                      column: r.column,
                      version,
                      position: at(c, r.column),
                    }
                  : { ...c, position: at(c, c.column) },
              ),
            };
            return {
              card_id: r.card_id,
              version,
              column: r.column,
              archived: false,
            };
          }
          case "hylla_kanban_archived":
            return archivedPage();
          default:
            return boardRead(cmd, args);
        }
      });
      return {
        release: () => {
          const open = gates;
          gates = [];
          for (const go of open) go();
        },
        readsFail: () => {
          down = true;
        },
        readsWork: () => {
          down = false;
        },
      };
    }

    const shownBacklog = () =>
      [
        ...screen
          .getByRole("region", { name: "Backlog" })
          .querySelectorAll("[data-board-card-id]"),
      ].map((e) => e.getAttribute("data-board-card-id"));

    const press = (el: HTMLElement, key: string, times = 1) => {
      for (let n = 0; n < times; n += 1)
        fireEvent.keyDown(el, { key, altKey: true });
    };

    it("forty quick presses make one move, to where they all leave the card", async () => {
      const desktop = slowDesktop();
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      // Up twice reaches the top; every press after leads nowhere from there
      // and down then up comes back to it: the presses end at the top.
      press(e, "ArrowUp", 20);
      press(e, "ArrowDown", 10);
      press(e, "ArrowUp", 10);
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moving “Card e”: 40 presses so far.",
      );
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      desktop.release();
      await waitFor(() =>
        expect(screen.getByTestId("kanban-notice").textContent).toBe(
          "Moved “Card e” to place 1 in Backlog.",
        ),
      );
      expect(calls("hylla_card_move").map((a) => a.request)).toEqual([
        {
          card_id: ID("e"),
          card_version: "e-v",
          column: "backlog",
          position: 0,
        },
      ]);
      await waitFor(() =>
        expect(shownBacklog()).toEqual([ID("e"), ID("a"), ID("b")]),
      );
    });

    // A focused notice is ringed. Over a shown card, which runs edge to edge,
    // the line gets side room and the ring is drawn inside it; on the board,
    // which pads its own edge, the ring sits just outside the words. Either
    // half gone, the ring is clipped at the screen's edge or drawn on the
    // letters. The compiler says what each class draws.
    it("the notice's focus ring keeps clear of its words, over a card and on the board", async () => {
      const desktop = slowDesktop();
      page();
      const notice = screen.getByTestId("kanban-notice");
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp");
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      desktop.release();
      await waitFor(() =>
        expect(notice.textContent).toMatch(/^Moved “Card e” to place/),
      );
      const onBoard = await ringOf(notice);

      // A move that lands while a card is shown says so over the card.
      press(screen.getByRole("button", { name: /^Open Card a/ }), "ArrowDown");
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(2));
      fireEvent.click(screen.getByRole("button", { name: /^Open Card b/ }));
      await screen.findByRole("region", { name: "Card b" });
      desktop.release();
      await waitFor(() =>
        expect(notice.textContent).toMatch(/^Moved “Card a” to place/),
      );
      const overCard = await ringOf(notice);

      expect({ onBoard, overCard }).toEqual({
        onBoard: { ring: true, offset: "outside", sideRoom: false },
        overCard: { ring: true, offset: "inside", sideRoom: true },
      });
    }, 60_000);

    it("presses made while a move is on its way go as one move once it lands", async () => {
      const desktop = slowDesktop();
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp", 2);
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      press(e, "ArrowDown", 5);
      desktop.release();
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(2));
      desktop.release();
      await waitFor(() =>
        expect(shownBacklog()).toEqual([ID("a"), ID("b"), ID("e")]),
      );
      expect(calls("hylla_card_move").map((a) => a.request)).toEqual([
        {
          card_id: ID("e"),
          card_version: "e-v",
          column: "backlog",
          position: 0,
        },
        // From the top, worked out from the card as the first move left it:
        // the end of the whole order e, a, run-step, b.
        {
          card_id: ID("e"),
          card_version: "e-v+",
          column: "backlog",
          position: 3,
        },
      ]);
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card e” to place 4 in Backlog.",
      );
    });

    it("presses that end where the card started move nothing, and say so", async () => {
      slowDesktop();
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp");
      press(e, "ArrowDown");
      await waitFor(() =>
        expect(screen.getByTestId("kanban-notice").textContent).toBe(
          "“Card e” is back where it was.",
        ),
      );
      expect(calls("hylla_card_move")).toHaveLength(0);
    });

    it("a refused move drops the presses after it and says how many", async () => {
      const desktop = slowDesktop();
      refuse = "card hylla.work@main/card/e changed since it was read";
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp");
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      press(e, "ArrowUp", 2);
      desktop.release();
      await waitFor(() =>
        expect(screen.getByTestId("kanban-notice").textContent).toBe(
          "2 presses not made: “Card e” did not move.",
        ),
      );
      expect(screen.getByTestId("kanban-move-error").textContent).toContain(
        "changed since it was read",
      );
      expect(calls("hylla_card_move")).toHaveLength(1);
    });

    // Found by the check: a move that landed, followed by a board read that
    // failed, was said as "did not move".
    it("a move that landed but whose board read failed says it moved, as an alert", async () => {
      const desktop = slowDesktop();
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp");
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      press(e, "ArrowUp");
      desktop.readsFail();
      desktop.release();
      const alert = await screen.findByTestId("kanban-move-error");
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.textContent).toContain("Card moved, board not refreshed");
      expect(alert.textContent).toContain("“Card e” moved");
      await waitFor(() =>
        expect(screen.getByTestId("kanban-notice").textContent).toBe(
          "1 press not made: “Card e” moved, but the board could not be read again.",
        ),
      );
      expect(document.body.textContent).not.toContain("did not move");
      expect(document.body.textContent).not.toContain("Card not moved");
      expect(calls("hylla_card_move")).toHaveLength(1);
    });

    // Ruled: the alert says only that the screen is behind, so it holds while
    // the board stays unread and clears on the next board read that lands.
    it("the moved-but-unread alert stays while reads fail and clears on the next read", async () => {
      const desktop = slowDesktop();
      page();
      const e = await screen.findByRole("button", { name: /^Open Card e/ });
      press(e, "ArrowUp");
      await waitFor(() => expect(calls("hylla_card_move")).toHaveLength(1));
      desktop.readsFail();
      desktop.release();
      await screen.findByTestId("kanban-move-error");
      // Two more polls fail: the board is still unread, so the alert holds.
      const marks = calls("hylla_kanban_board_mark").length;
      await waitFor(
        () =>
          expect(calls("hylla_kanban_board_mark").length).toBeGreaterThan(
            marks + 1,
          ),
        { timeout: 4000 },
      );
      expect(screen.getByTestId("kanban-move-error").textContent).toContain(
        "Card moved, board not refreshed",
      );
      desktop.readsWork();
      await waitFor(
        () => expect(screen.queryByTestId("kanban-move-error")).toBeNull(),
        { timeout: 4000 },
      );
    }, 15_000);
  });

  it("a refused move says why, as an error", async () => {
    refuse = "card hylla.work@main/card/b changed since it was read";
    page();
    const b = await screen.findByRole("button", { name: /^Open Card b/ });
    fireEvent.keyDown(b, { key: "ArrowUp", altKey: true });
    const alert = await screen.findByTestId("kanban-move-error");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("changed since it was read");
  });

  // Developer, card "Board UI Fixes": the header is one line, with no count
  // of hidden columns and no sub-card view choice.
  it("keeps the header to one row: Board, New card, Columns and search, with no hidden count and no sub-card choice", async () => {
    page();
    const header = (await screen.findByTestId("kanban-columns-open")).closest(
      "header",
    ) as HTMLElement;
    const row = header.querySelector("[data-board-header-row]") as HTMLElement;
    expect(row.className).toContain("flex-nowrap");
    expect(row.className).not.toMatch(/(^|\s)flex-wrap(\s|$)/);
    for (const name of ["New card", "Columns", "Search cards"])
      expect(row.contains(within(header).getByRole("button", { name }))).toBe(
        true,
      );
    expect(
      row.contains(within(header).getByRole("heading", { name: "Board" })),
    ).toBe(true);
    // The board has a hidden column; the header never counts it.
    expect(board.columns.some((c) => c.hidden === true)).toBe(true);
    expect(header.textContent).not.toMatch(/hidden/i);
    expect(screen.queryByRole("button", { name: /hidden/i })).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(document.body.textContent).not.toContain(
      "Also show sub-cards in their own columns",
    );
    expect(calls("hylla_board_sub_cards")).toHaveLength(0);
  });

  it("shows a failed board refresh after a restore through the shared reader", async () => {
    let restored = false;
    mockIPC((cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      if (cmd === "hylla_card_restore") {
        restored = true;
        return {
          card_id: ID("z"),
          version: "next",
          column: "done",
          archived: false,
        };
      }
      if (cmd === "hylla_workflow_events")
        return { items: [], truncated: false };
      if (cmd === "hylla_kanban_archived") return archivedPage();
      if (restored) throw "Board read stopped after restore";
      if (cmd === "hylla_kanban_board_mark") return { mark: "1" };
      return boardRead(cmd, args);
    });
    page();
    fireEvent.click(
      await screen.findByRole("button", { name: "Restore Card z" }),
    );
    const alert = await screen.findByTestId("kanban-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Board read stopped after restore");
    expect(screen.getByTestId("kanban-notice").textContent).toBe(
      "Restored “Card z”.",
    );
  });

  it("restores an archived card from the Archived lane", async () => {
    page();
    const lane = await screen.findByRole("region", { name: "Archived" });
    fireEvent.click(
      await within(lane).findByRole("button", { name: "Restore Card z" }),
    );
    await waitFor(() => expect(calls("hylla_card_restore")).toHaveLength(1));
    expect(calls("hylla_card_restore")[0]).toEqual({
      request: { card_id: ID("z"), card_version: "z-v" },
    });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Restored “Card z”.",
      ),
    );
  });

  // Found by the entropy pass on the real app: Restore pressed twice sent two
  // restores, and the second was refused as "another writer restored it
  // first", under the title "Card not moved".
  it("Restore pressed twice restores once", async () => {
    page();
    const lane = await screen.findByRole("region", { name: "Archived" });
    const restore = await within(lane).findByRole("button", {
      name: "Restore Card z",
    });
    fireEvent.click(restore);
    fireEvent.click(restore);
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Restored “Card z”.",
      ),
    );
    expect(calls("hylla_card_restore")).toHaveLength(1);
    expect(screen.queryByTestId("kanban-move-error")).toBeNull();
  });

  it("a refused restore says it was not restored, as an error", async () => {
    refuse = 'another writer restored it first, so card "z" was not changed';
    page();
    const lane = await screen.findByRole("region", { name: "Archived" });
    fireEvent.click(
      await within(lane).findByRole("button", { name: "Restore Card z" }),
    );
    const alert = await screen.findByTestId("kanban-move-error");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Card not restored");
    expect(alert.textContent).not.toContain("Card not moved");
  });

  it("shows a failed board refresh after a column change through the shared reader", async () => {
    let changed = false;
    mockIPC((cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      if (cmd === "hylla_board_column") {
        changed = true;
        return board.columns;
      }
      if (cmd === "hylla_workflow_events")
        return { items: [], truncated: false };
      if (cmd === "hylla_kanban_archived") return archivedPage();
      if (changed) throw "Board read stopped after columns changed";
      if (cmd === "hylla_kanban_board_mark") return { mark: "1" };
      return boardRead(cmd, args);
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Columns" }));
    const dialog = await screen.findByRole("dialog", { name: "Columns" });
    fireEvent.click(
      within(dialog).getByRole("checkbox", { name: "Show Later" }),
    );
    await waitFor(() => expect(calls("hylla_board_column")).toHaveLength(1));
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    const alert = await screen.findByTestId("kanban-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain(
      "Board read stopped after columns changed",
    );
  });

  it("a Columns button in the header opens the list", async () => {
    page();
    const button = await screen.findByRole("button", { name: "Columns" });
    fireEvent.click(button);
    expect(await screen.findByRole("dialog", { name: "Columns" })).toBeTruthy();
  });

  it("with every column hidden, the board says so and offers the list", async () => {
    board.columns = board.columns.map((c) => ({ ...c, hidden: true }));
    page();
    const empty = await screen.findByTestId("kanban-all-hidden");
    expect(empty.textContent).toContain("Every column is hidden");
    fireEvent.click(
      within(empty).getByRole("button", { name: "Show columns" }),
    );
    expect(await screen.findByRole("dialog", { name: "Columns" })).toBeTruthy();
  });

  // A board with no cards and no runs still has columns to hide; "no runs"
  // alone would hide that the person hid every column.
  it("with every column hidden on an empty board, the board still says so", async () => {
    board.columns = board.columns.map((c) => ({ ...c, hidden: true }));
    board.free_cards = [];
    archivedCards = [];
    board.archived_count = 0;
    page();
    const empty = await screen.findByTestId("kanban-all-hidden");
    expect(empty.textContent).toContain("Every column is hidden");
    expect(
      within(empty).getByRole("button", { name: "Show columns" }),
    ).toBeTruthy();
  });

  // WCAG 2.4.3: closing the list puts focus back where the person was.
  it.each([
    ["Escape", (d: HTMLElement) => fireEvent.keyDown(d, { key: "Escape" })],
    [
      "the Close button",
      (d: HTMLElement) =>
        fireEvent.click(within(d).getByRole("button", { name: "Close" })),
    ],
  ])("closing the Columns list with %s puts focus back on the Columns button", async (_how, close) => {
    page();
    const button = await screen.findByRole("button", { name: "Columns" });
    button.focus();
    fireEvent.click(button);
    const dialog = await screen.findByRole("dialog", { name: "Columns" });
    await waitFor(() =>
      expect(dialog.contains(document.activeElement)).toBe(true),
    );
    close(dialog);
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Columns" })).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(button));
  });

  // Every live card archived and no run: the lane the person asked for is
  // still the only way back to those cards.
  it("with only archived cards and no runs, the shown Archived lane still lets a card be restored", async () => {
    board.free_cards = [];
    page();
    const lane = await screen.findByRole("region", { name: "Archived" });
    // The lane is drawn before its archived cards are read.
    expect(
      await within(lane).findByRole("button", { name: "Restore Card z" }),
    ).toBeTruthy();
  });

  // An empty board says what to do, not that no workflow has run.
  it("an empty board says it has no cards and how to make one", async () => {
    board.free_cards = [];
    archivedCards = [];
    board.archived_count = 0;
    board.archived_lane_shown = false;
    page();
    const empty = await screen.findByTestId("kanban-empty");
    expect(empty.textContent).toBe("No cards yet.Make one with New card.");
    expect(screen.getByRole("button", { name: "New card" })).toBeTruthy();
    expect(screen.queryByText("No workflow runs yet.")).toBeNull();
  });

  // A sub-card shows only in its opened parent, so sub-cards whose parent
  // is not on the board leave nothing for the columns to show.
  it("a board holding only sub-cards whose parent is not on it says it has no cards", async () => {
    board.free_cards = board.free_cards.map((c) => ({
      ...c,
      parent: ID("gone"),
    }));
    archivedCards = [];
    board.archived_count = 0;
    board.archived_lane_shown = false;
    page();
    const empty = await screen.findByTestId("kanban-empty");
    expect(empty.textContent).toBe("No cards yet.Make one with New card.");
    expect(screen.queryByTestId("kanban-board")).toBeNull();
  });

  it("a board with cards and no run says only that no run has started", async () => {
    page();
    const said = await screen.findByTestId("kanban-empty");
    expect(said.textContent).toBe("No workflow runs yet.");
    expect(screen.queryByText("No cards yet.")).toBeNull();
  });

  // A pin keeps a card at the top and nowhere else, so a move of a pinned
  // card says where it will be.
  it("moving a pinned card says it stays at the top", async () => {
    board.free_cards = board.free_cards.map((c) =>
      c.id === ID("b") ? { ...c, pinned: true } : c,
    );
    page();
    const b = await screen.findByRole("button", { name: /^Open Card b/ });
    fireEvent.keyDown(b, { key: "ArrowRight", altKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Moved “Card b” to Done. It is pinned, so it stays at the top.",
      ),
    );
  });

  // A card leaving the person's own column is sent, so the move says to
  // whom.
  it("moving a card out of the person's own column says it was sent, and to whom", async () => {
    board.columns = board.columns.map((c) =>
      c.name === "backlog" ? { ...c, private: true } : c,
    );
    board.free_cards = board.free_cards.map((c) =>
      c.id === ID("b") ? { ...c, to: ["planner", "valv"] } : c,
    );
    page();
    const b = await screen.findByRole("button", { name: /^Open Card b/ });
    fireEvent.keyDown(b, { key: "ArrowRight", altKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-notice").textContent).toBe(
        "Sent “Card b” to planner and valv. It is in Done now.",
      ),
    );
  });

  // WCAG 2.4.7, the ring itself, is judged in a real engine by real keys:
  // tests/e2e/board-columns-focus.spec.ts.

  it("when the button that opened the list is gone, closing it puts focus on the Columns button", async () => {
    board.columns = board.columns.map((c) => ({ ...c, hidden: true }));
    const shown = board.columns.map((c) =>
      c.name === "backlog" ? { ...c, hidden: false } : c,
    );
    mockIPC((cmd, raw) => {
      sent.push({ cmd, args: (raw ?? {}) as Record<string, unknown> });
      switch (cmd) {
        case "hylla_kanban_board":
          return board;
        case "hylla_kanban_board_mark":
          return { mark: String(sent.length) };
        case "hylla_workflow_events":
          return { items: [], truncated: false };
        case "hylla_board_column":
          board = { ...board, columns: shown };
          return shown;
        case "hylla_kanban_archived":
          return archivedPage();
        default:
          return boardRead(cmd, (raw ?? {}) as Record<string, unknown>);
      }
    });
    page();
    const empty = await screen.findByTestId("kanban-all-hidden");
    const opener = within(empty).getByRole("button", { name: "Show columns" });
    opener.focus();
    fireEvent.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Columns" });
    fireEvent.click(
      within(dialog).getByRole("checkbox", { name: "Show Backlog" }),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-all-hidden")).toBeNull(),
    );
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Columns" })).toBeNull(),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByTestId("kanban-columns-open"),
      ),
    );
  });
});

describe("the board's layout", () => {
  const choices = () =>
    within(screen.getByRole("radiogroup", { name: "Layout" }))
      .getAllByRole("radio")
      .map((r) => `${r.textContent} ${r.getAttribute("aria-checked")}`);

  it("starts on the columns; Flow shows the whole board's flow and is remembered; Board brings the columns back", async () => {
    page();
    await screen.findByRole("region", { name: "Backlog" });
    const header = screen.getByRole("banner");
    expect(
      within(header).getByRole("radiogroup", { name: "Layout" }),
    ).toBeTruthy();
    expect(choices()).toEqual(["Board true", "Flow false"]);
    expect(calls("hylla_kanban_board_graph")).toEqual([]);

    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    expect(choices()).toEqual(["Board false", "Flow true"]);
    await waitFor(() =>
      expect(calls("hylla_kanban_board_graph")[0]).toEqual({
        includeArchived: false,
      }),
    );
    expect(screen.queryByRole("region", { name: "Backlog" })).toBeNull();
    // The test's engine has no worker: the layout's failure is said in words.
    await waitFor(() =>
      expect(screen.getByTestId("flow-status").textContent).toMatch(
        /^Could not lay out the cards: /,
      ),
    );
    expect(kept.get("kanban.layout")).toBe("flow");

    fireEvent.click(screen.getByRole("radio", { name: "Board" }));
    await screen.findByRole("region", { name: "Backlog" });
    expect(screen.queryByTestId("flow-status")).toBeNull();
    expect(kept.get("kanban.layout")).toBe("board");
  });

  it("draws in Flow every card and tie read, and only the columns' cards while a search narrows the board", async () => {
    board.free_cards.push(
      { ...card("s", "backlog", 60, null), parent: ID("a") },
      card("h", "later", 70, null),
    );
    kept.set("kanban.layout", "flow");
    page();
    // A sub-card, its tie to its parent, and a card in a hidden column too.
    await waitFor(() =>
      expect(laidOut[laidOut.length - 1]).toBe("6 boxes, 1 ties"),
    );

    fireEvent.click(
      await screen.findByRole("button", { name: "Search cards" }),
    );
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "Card c " },
    });
    await waitFor(() =>
      expect(laidOut[laidOut.length - 1]).toBe("1 boxes, 0 ties"),
    );

    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "" },
    });
    await waitFor(() =>
      expect(laidOut[laidOut.length - 1]).toBe("6 boxes, 1 ties"),
    );
  });

  it("lays the flow out again only for a board read that changed its graph", async () => {
    kept.set("kanban.layout", "flow");
    page();
    await waitFor(() => expect(laidOut).toEqual(["4 boxes, 0 ties"]));
    const graphReads = () => calls("hylla_kanban_board_graph").length;
    const settle = async () => {
      for (let n = 0; n < 5; n += 1) await act(async () => {});
    };
    const columnChange = async () => {
      const reads = graphReads();
      fireEvent.click(await screen.findByRole("button", { name: "Columns" }));
      const dialog = await screen.findByRole("dialog", { name: "Columns" });
      fireEvent.click(
        within(dialog).getByRole("checkbox", { name: "Show Later" }),
      );
      fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
      await waitFor(() => expect(graphReads()).toBeGreaterThan(reads));
      await settle();
    };

    // A board read whose graph is the same: no layout.
    await columnChange();
    expect(laidOut).toEqual(["4 boxes, 0 ties"]);

    // A board read with a new card: exactly one layout.
    board.free_cards.push(card("n", "backlog", 80, null));
    await columnChange();
    await waitFor(() => expect(laidOut).toHaveLength(2));
    await settle();
    expect(laidOut).toEqual(["4 boxes, 0 ties", "5 boxes, 0 ties"]);
  });

  it("lays the flow out once for a board read that adds a card the search finds", async () => {
    kept.set("kanban.layout", "flow");
    page();
    await waitFor(() => expect(laidOut).toEqual(["4 boxes, 0 ties"]));
    fireEvent.click(
      await screen.findByRole("button", { name: "Search cards" }),
    );
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "Card c " },
    });
    await waitFor(() =>
      expect(laidOut).toEqual(["4 boxes, 0 ties", "1 boxes, 0 ties"]),
    );
    const settle = async () => {
      for (let n = 0; n < 5; n += 1) await act(async () => {});
    };

    board.free_cards.push({
      ...card("n", "backlog", 80, null),
      title: "Card c too",
    });
    const graphReads = calls("hylla_kanban_board_graph").length;
    // A link that comes back reads the board at once.
    act(() => setLinkStatus("live"));
    await waitFor(() =>
      expect(calls("hylla_kanban_board_graph").length).toBeGreaterThan(
        graphReads,
      ),
    );
    await waitFor(() => expect(laidOut).toHaveLength(3));
    await settle();
    expect(laidOut).toEqual([
      "4 boxes, 0 ties",
      "1 boxes, 0 ties",
      "2 boxes, 0 ties",
    ]);
    act(() => setLinkStatus("connecting"));
  });

  it("opens on the layout saved on this device", async () => {
    kept.set("kanban.layout", "flow");
    page();
    await screen.findByTestId("flow-status");
    await waitFor(() =>
      expect(choices()).toEqual(["Board false", "Flow true"]),
    );
    expect(screen.queryByRole("region", { name: "Backlog" })).toBeNull();
  });
});
