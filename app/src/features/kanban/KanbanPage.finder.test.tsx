// @vitest-environment jsdom

import {
  answerBoardRead,
  NOT_A_BOARD_READ,
} from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type BoardSearchAnswer,
  type BoardSearchRequest,
  createHyllaClient,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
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
import { GETTING_READY_RETRY_MS, SEARCH_PAUSE_MS } from "./useBoardSearch";

// The page, its finder and Hylla's own client and board reader run for real.
// Only the desktop answers, through Tauri's own IPC mock, at the true
// boundary. Installed before any module loads: some ask the desktop as they
// import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

let board: KanbanBoard;
/** Every board search the page asked the desktop, in order. */
let asked: BoardSearchRequest[];
/** What the desktop's board search answers, now or when it settles. */
let answer: (
  request: BoardSearchRequest,
) => BoardSearchAnswer | Promise<BoardSearchAnswer>;
/**
 * Whether the board's mark moves on every read, so the page reads the board
 * again each poll; held still, nothing the board does asks a search again.
 */
let markMoves: boolean;
/**
 * How many times the page asked the desktop what it offers. The offer is the
 * `modes` a search answers with now, read without searching.
 */
let offersRead: number;
/** How many times the page asked the desktop to try meaning search again. */
let retries: number;
/** What the desktop refuses a Try again with, or `null` when it takes it. */
let retryRefusal: string | null;
beforeEach(() => {
  stubDraftStorage();
  board = five();
  asked = [];
  offersRead = 0;
  retries = 0;
  retryRefusal = null;
  markMoves = true;
  answer = () => ({
    at_seq: 1,
    cards: [],
    matched: 0,
    truncated: false,
    next_cursor: null,
    modes: ["keyword"],
  });
  let mark = 0;
  mockWindows("main");
  mockIPC((cmd, args) => {
    switch (cmd) {
      case "hylla_kanban_board":
        return board;
      case "hylla_kanban_board_mark":
        if (markMoves || mark === 0) mark += 1;
        return { mark: String(mark) };
      case "hylla_workflow_events":
        return { items: [], truncated: false };
      case "hylla_board_search": {
        const request = (args as { request: BoardSearchRequest }).request;
        asked.push(request);
        return answer(request);
      }
      case "hylla_board_search_offer":
        offersRead += 1;
        return Promise.resolve()
          .then(() => answer({}))
          .then((a) => ({ modes: a.modes }));
      case "hylla_board_search_retry":
        retries += 1;
        if (retryRefusal !== null) throw retryRefusal;
        return null;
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

/** Five board cards in two columns, each asking one open question. */
function five(): KanbanBoard {
  const card = (key: string, column: string, seq: number): KanbanFreeCard => ({
    id: `hylla.work@main/card/${key}`,
    title: `Card ${key}`,
    column,
    branch: null,
    body: "",
    version: `${key}-v`,
    author: key === "e" ? "evan" : "orchestrator",
    created_seq: seq,
    topped_seq: seq,
    updated_seq: seq,
    comments: [],
    questions: [
      {
        id: `hylla.work@main/question/${key}`,
        author: "orchestrator",
        title: "Which?",
        body: "",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  });
  return {
    columns: [
      { name: "backlog", label: "Backlog", position: 0 },
      { name: "done", label: "Done", position: 1 },
    ],
    runs: [],
    cards: [],
    free_cards: [
      card("a", "backlog", 50),
      card("b", "backlog", 40),
      card("c", "done", 30),
      card("d", "done", 20),
      card("e", "backlog", 10),
    ],
  };
}

function page() {
  return render(
    <KanbanPage client={createHyllaClient({ transport: { kind: "tauri" } })} />,
  );
}

/** The header row's magnifier opens the finder in that row (DL-557). */
async function openFinder(): Promise<void> {
  fireEvent.click(await screen.findByRole("button", { name: "Search cards" }));
}

/** The search box, opened from its magnifier where it is still folded. */
async function searchBox(): Promise<HTMLElement> {
  const open = screen.queryByRole("searchbox", { name: "Search cards" });
  if (open !== null) return open;
  await openFinder();
  return screen.getByRole("searchbox", { name: "Search cards" });
}

describe("the board's finder (DL-517, DL-557)", () => {
  it("opens in the board's one header row, above the columns, in a row that holds at the top", async () => {
    const { container } = page();
    await openFinder();
    const bar = container.querySelector<HTMLElement>("[data-board-header]");
    if (bar === null) throw new Error("the board has no header row");
    const heading = screen.getByRole("heading", { level: 1 });
    const columns = screen.getByTestId("kanban-board");
    // "Board" stays in view, in the row, ahead of the finder.
    expect(bar.contains(heading)).toBe(true);
    const finder = within(bar).getByTestId("kanban-finder");
    expect(
      bar.compareDocumentPosition(columns) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(finder.contains(heading)).toBe(true);

    // Held at the top while the board scrolls, and opaque over what passes
    // under it. Read through Tailwind's own compiler.
    const design = await loadAppDesign();
    const css = (token: string) => design.candidatesToCss([token])[0] ?? "";
    const bar_ = [...bar.classList].map(css).join("\n");
    expect(bar_).toMatch(/position:\s*sticky/);
    expect(bar_).toMatch(/top:\s*0/);
    expect(bar_).toMatch(/background-color:\s*var\(--background\)/);
    // A box between it and the view that scrolls must not scroll itself, or
    // the bar would hold to that box instead: hidden overflow does, clip
    // does not.
    const root = container.querySelector("[data-board-page]");
    const rootCss = [...(root?.classList ?? [])].map(css).join("\n");
    expect(rootCss).not.toMatch(/overflow(-x|-y)?:\s*(hidden|auto|scroll)/);
  }, 60_000);

  it("says what it sorts by, with an icon, under the order's own words", async () => {
    page();
    await openFinder();
    fireEvent.click(await screen.findByTestId("kanban-filters-toggle"));
    const sort = await screen.findByTestId("kanban-sort");
    await waitFor(() =>
      expect(sort.textContent?.replace(/\s+/g, " ").trim()).toBe(
        "Sort: Your order",
      ),
    );
    // Named by the word it shows; the order is its value.
    expect(sort.getAttribute("aria-label")).toBeNull();
    expect(screen.getByRole("combobox", { name: "Sort:" })).toBe(sort);
    expect(sort.querySelector("svg[aria-hidden='true']")).toBeTruthy();
  });

  // DL-557, DL-546 item 1: the search's options sit inside ONE fold under
  // the field, folded at first, behind the shared arrow, on every size.
  it("keeps sort and filters in one fold under the field, folded at first, and shows each filter on as a chip that takes it off", async () => {
    page();
    await openFinder();
    const toggle = await screen.findByTestId("kanban-filters-toggle");
    expect(toggle.getAttribute("aria-label")).toBe("Show sort and filter");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    const bar = toggle.closest("[data-fold-bar]");
    expect(bar?.querySelector("[data-fold-arrow]")).not.toBeNull();
    // Folded: neither the sort nor a filter is drawn.
    expect(screen.getByTestId("kanban-sort").closest("[hidden]")).not.toBe(
      null,
    );
    expect(screen.queryByTestId("kanban-filter-chips")).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("kanban-sort").closest("[hidden]")).toBe(null);
    // Under the field, never beside it in its row.
    const field = screen.getByRole("searchbox", { name: "Search cards" });
    expect(
      field.compareDocumentPosition(toggle) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    const group = screen.getByRole("group", { name: "Filters" });
    fireEvent.click(
      within(group).getByRole("button", { name: "Waiting on you" }),
    );
    fireEvent.click(within(group).getByRole("button", { name: "Has files" }));
    // Closed again, what is on still shows.
    fireEvent.click(toggle);
    const chips = screen.getByRole("list", { name: "Filters on" });
    expect(
      within(chips)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Remove filter Waiting on you", "Remove filter Has files"]);
    expect(screen.getByTestId("kanban-shown").textContent).toBe(
      "No cards match. 0 of 5 cards",
    );

    fireEvent.click(
      within(chips).getByRole("button", { name: "Remove filter Has files" }),
    );
    expect(
      within(screen.getByRole("list", { name: "Filters on" }))
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Waiting on you"]);
    expect(screen.getByTestId("kanban-shown").textContent).toBe("5 of 5 cards");
  }, 60_000);
});

describe("the search box asks the one board search (DL-531)", () => {
  const shownIds = () =>
    [...document.querySelectorAll("[data-column] [data-board-card-id]")].map(
      (e) => e.getAttribute("data-board-card-id")?.split("/").pop(),
    );

  it("sends the words, every word needed, and shows only the cards it found", async () => {
    answer = (request) => ({
      at_seq: 1,
      // A card whose title holds none of the words: the comment it matched
      // in is the desktop's to know, never this side's.
      cards:
        request.query === "heron sighting"
          ? [
              {
                id: "hylla.work@main/card/d",
                key: "d",
                score: 1,
                reasons: [],
              },
            ]
          : [],
      matched: request.query === "heron sighting" ? 1 : 0,
      truncated: false,
      next_cursor: null,
      modes: ["keyword"],
    });
    page();
    const box = await searchBox();
    fireEvent.change(box, { target: { value: "heron sighting" } });
    await waitFor(() => expect(shownIds()).toEqual(["d"]));
    expect(asked[asked.length - 1]).toEqual({
      query: "heron sighting",
      mode: "keyword",
      every_word: true,
    });
    expect(screen.getByTestId("kanban-shown").textContent).toBe("1 of 5 cards");
    // While searching, the best match comes first and the sort says so.
    expect(
      screen
        .getByTestId("kanban-sort")
        .textContent?.replace(/\s+/g, " ")
        .trim(),
    ).toBe("Sort: Best match");
    // With embeddings off, the host offers words alone, so no mode is shown.
    expect(screen.queryByTestId("kanban-search-mode")).toBeNull();
  }, 60_000);

  it("offers search by meaning only when the host does, and sends the mode chosen", async () => {
    // jsdom lays out nothing; the select scrolls its chosen option into view.
    Element.prototype.scrollIntoView ??= () => {};
    // Meaning ranks every card; the nearest is first in the answer, and a
    // board shown best match first puts it first in its column.
    const ranked = ["e", "b", "a"].map((key, i) => ({
      id: `hylla.work@main/card/${key}`,
      key,
      score: 0.9 - i / 10,
      reasons: [],
    }));
    answer = (request) => ({
      at_seq: 1,
      cards: request.mode === "vector" ? ranked : [],
      matched: request.mode === "vector" ? 3 : 0,
      truncated: false,
      next_cursor: null,
      modes: ["keyword", "vector", "mixed"],
    });
    page();
    // Opened from its magnifier in the header row (DL-557 item 1), its
    // options from their fold.
    await searchBox();
    fireEvent.click(await screen.findByTestId("kanban-filters-toggle"));
    const mode = await screen.findByTestId("kanban-search-mode");
    expect(mode.textContent?.replace(/\s+/g, " ").trim()).toBe(
      "Search by: Words",
    );
    expect(screen.getByRole("combobox", { name: "Search by:" })).toBe(mode);
    fireEvent.click(mode);
    fireEvent.click(await screen.findByRole("option", { name: "Meaning" }));
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird watching" },
    });
    // Backlog holds a, b and e (newest first a, b, e); best match puts e first.
    await waitFor(() => expect(shownIds()).toEqual(["e", "b", "a"]));
    expect(asked[asked.length - 1]).toEqual({
      query: "bird watching",
      mode: "vector",
      every_word: false,
    });
  }, 60_000);

  it("shows the cards holding the words at once, then adds and marks what it found only in a thread (DL-560)", async () => {
    board.free_cards[0] = { ...board.free_cards[0], title: "Heron count" };
    const hit = (key: string, field: "title" | "comment") => ({
      id: `hylla.work@main/card/${key}`,
      key,
      score: 1,
      reasons: [
        {
          via: "keyword" as const,
          field,
          node: `hylla.work@main/${field}/${key}`,
          score: 1,
          terms: ["heron"],
        },
      ],
    });
    answer = (request) => ({
      at_seq: 1,
      cards:
        request.query === "her" ? [hit("a", "title"), hit("d", "comment")] : [],
      matched: request.query === "her" ? 2 : 0,
      truncated: false,
      next_cursor: null,
      modes: ["keyword"],
    });
    page();
    const box = await searchBox();
    await waitFor(() => expect(offersRead).toBeGreaterThan(0));
    fireEvent.change(box, { target: { value: "her" } });
    // At once, before the desktop is asked: the card whose title begins
    // with the word being typed.
    expect(shownIds()).toEqual(["a"]);
    expect(asked).toHaveLength(0);
    expect(screen.getByTestId("kanban-shown").textContent).toBe(
      "1 of 5 cards. Searching more…",
    );
    // After the pause: the card found only in its comment joins, marked.
    await waitFor(() => expect(shownIds()).toEqual(["a", "d"]));
    expect(asked[asked.length - 1]?.query).toBe("her");
    expect(screen.getByTestId("kanban-shown").textContent).toBe("2 of 5 cards");
    const d = screen.getByRole("button", {
      name: "Open Card d, found in a comment, 1 open question, new",
    });
    expect(d.querySelector("[data-match-mark='comment']")?.textContent).toBe(
      "In a comment",
    );
    // The card its own title shows wears no mark.
    const a = screen.getByRole("button", { name: /^Open Heron count/ });
    expect(a.querySelector("[data-match-mark]")).toBeNull();
    expect(a.getAttribute("aria-label")).not.toContain("found");
  }, 60_000);

  /** The desktop's answer finding only `keys`, found in a comment. */
  const finding = (...keys: string[]): BoardSearchAnswer => ({
    at_seq: 1,
    cards: keys.map((key) => ({
      id: `hylla.work@main/card/${key}`,
      key,
      score: 1,
      reasons: [
        {
          via: "keyword" as const,
          field: "comment",
          node: `hylla.work@main/comment/${key}`,
          score: 1,
          terms: [],
        },
      ],
    })),
    matched: keys.length,
    truncated: false,
    next_cursor: null,
    modes: ["keyword"],
  });

  /** An answer, or a failure, the test hands the page when it chooses. */
  function held() {
    let settle: (a: BoardSearchAnswer) => void = () => {};
    let fail: (refusal: unknown) => void = () => {};
    const later = new Promise<BoardSearchAnswer>((resolve, reject) => {
      settle = resolve;
      fail = reject;
    });
    return { later, settle, fail };
  }

  it("drops a late answer to older words when the newer one came first", async () => {
    // No card's own text holds these words: everything shown is the answer's.
    const heron = held();
    answer = (request) => {
      if (request.query === "heron") return heron.later;
      if (request.query === "heron sighting") return finding("d");
      return finding();
    };
    page();
    const box = await searchBox();
    fireEvent.change(box, { target: { value: "heron" } });
    await waitFor(() => expect(asked[asked.length - 1]?.query).toBe("heron"));
    fireEvent.change(box, { target: { value: "heron sighting" } });
    await waitFor(() => expect(shownIds()).toEqual(["d"]));
    const shown = screen.getByTestId("kanban-shown");
    expect(shown.textContent).toBe("1 of 5 cards");

    // The answer to the old words lands last. It is not for the box.
    heron.settle(finding("a", "b"));
    await heron.later;
    // Let the page take whatever it would from it.
    await new Promise((r) => setTimeout(r, 50));
    expect(shownIds()).toEqual(["d"]);
    expect(shown.textContent).toBe("1 of 5 cards");
  }, 60_000);

  it("drops a late failure for older words when the newer answer came first", async () => {
    const heron = held();
    answer = (request) => {
      if (request.query === "heron") return heron.later;
      if (request.query === "heron sighting") return finding("d");
      return finding();
    };
    page();
    const box = await searchBox();
    fireEvent.change(box, { target: { value: "heron" } });
    await waitFor(() => expect(asked[asked.length - 1]?.query).toBe("heron"));
    fireEvent.change(box, { target: { value: "heron sighting" } });
    await waitFor(() => expect(shownIds()).toEqual(["d"]));
    const shown = screen.getByTestId("kanban-shown");
    expect(shown.textContent).toBe("1 of 5 cards");

    // The search for the old words fails last. It is not about the box:
    // the answer shown stays, and nothing says a search is still coming.
    heron.fail({
      error: "settings.db write stayed locked for 8 attempts (SQLite code 5)",
      refusal: "other",
    });
    await heron.later.catch(() => {});
    await new Promise((r) => setTimeout(r, 50));
    expect(shownIds()).toEqual(["d"]);
    expect(shown.textContent).toBe("1 of 5 cards");
    expect(screen.queryByTestId("kanban-search-error")).toBeNull();
  }, 60_000);

  /** A desktop whose meaning search is on while `on()` says so, as Settings sets it. */
  function meaningWhile(on: () => boolean) {
    // jsdom lays out nothing; the select scrolls its chosen option into view.
    Element.prototype.scrollIntoView ??= () => {};
    answer = (request) => {
      if (request.mode === "vector" && !on())
        throw {
          error:
            "vector board search needs board embeddings, which are off. Turn them on in the `board.search` setting, or search by keyword.",
          refusal: "embeddings_off",
        };
      return {
        ...finding(...(request.query === undefined ? [] : ["c"])),
        modes: on() ? ["keyword", "vector", "mixed"] : ["keyword"],
      };
    };
  }

  async function chooseMeaning() {
    await searchBox();
    const mode = await screen.findByTestId("kanban-search-mode");
    fireEvent.click(mode);
    fireEvent.click(await screen.findByRole("option", { name: "Meaning" }));
    await waitFor(() =>
      expect(mode.textContent?.replace(/\s+/g, " ").trim()).toBe(
        "Search by: Meaning",
      ),
    );
  }

  it("shows meaning-search readiness and unreachable items without hiding search matches", async () => {
    meaningWhile(() => true);
    const ordinary = answer;
    answer = async (request) => ({
      ...(await ordinary(request)),
      filtered: {
        embedded_now: 0,
        not_yet_embedded: request.query === undefined ? 0 : 1,
        embedding_status:
          "Meaning search preparation failed; saved items remain available by keyword. Durable work will retry.",
        not_embedded:
          request.query === undefined
            ? []
            : ["hylla.work@main/comment/too-long"],
      },
    });
    page();
    await chooseMeaning();
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird watching" },
    });
    await screen.findByText("1 item not yet searchable by meaning.");
    expect(shownIds()).toEqual(["c"]);
    const dialog = await details();
    expect(dialog.textContent).toContain(
      "Meaning search preparation failed; saved items remain available by keyword. Durable work will retry.",
    );
    expect(dialog.textContent).toContain("hylla.work@main/comment/too-long");
    expect(dialog.textContent).not.toContain(
      "items prepared during this search",
    );
    expect(shownIds()).toEqual(["c"]);
  });

  it("keeps preparation counts and missing item details from an older search response", async () => {
    meaningWhile(() => true);
    const ordinary = answer;
    answer = async (request) => ({
      ...(await ordinary(request)),
      filtered: {
        embedded_now: request.query === undefined ? 0 : 3,
        not_embedded:
          request.query === undefined
            ? []
            : ["hylla.work@main/comment/too-long"],
      },
    });
    page();
    await chooseMeaning();
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird watching" },
    });
    await screen.findByText("1 item not yet searchable by meaning.");
    expect(shownIds()).toEqual(["c"]);
    const dialog = await details();
    expect(dialog.textContent).toContain("3 items prepared during this search");
    expect(dialog.textContent).toContain("hylla.work@main/comment/too-long");
  });

  const OFF_NOW =
    "Search by meaning is off now, so the board searches by words. Turn it on in Settings › General › Board.";

  /** Opens the line's Details; returns the dialog. */
  async function details(): Promise<HTMLElement> {
    fireEvent.click(screen.getByRole("button", { name: "Details" }));
    return screen.findByTestId("kanban-search-details");
  }

  it("searches by words, and says why, once meaning is turned off while the board is open", async () => {
    let on = true;
    meaningWhile(() => on);
    page();
    await chooseMeaning();
    const notice = screen.getByTestId("kanban-search-status");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.textContent).toBe("");

    // Turned off in Settings; the board has not been told.
    on = false;
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird watching" },
    });
    // The refusal reads the offer again: meaning is gone from the board, the
    // same words are searched by words, and the person is told why.
    await waitFor(() => expect(shownIds()).toEqual(["c"]));
    expect(asked[asked.length - 1]).toEqual({
      query: "bird watching",
      mode: "keyword",
      every_word: true,
    });
    expect(screen.queryByTestId("kanban-search-mode")).toBeNull();
    // Said short on its line, the whole of it under Details.
    expect(notice.textContent).toBe("Meaning off.");
    expect(screen.queryByTestId("kanban-search-error")).toBeNull();
    expect(screen.getByTestId("kanban-shown").textContent).toBe("1 of 5 cards");
    const dialog = await details();
    expect(dialog.textContent).toContain(OFF_NOW);
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );

    // Never asked by meaning again.
    const before = asked.length;
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird song" },
    });
    await waitFor(() =>
      expect(asked[asked.length - 1]?.query).toBe("bird song"),
    );
    expect(
      asked
        .slice(before)
        .filter((r) => r.mode !== undefined && r.mode !== "keyword"),
    ).toEqual([]);
  }, 60_000);

  it("reads what is offered again when the window comes back to the front", async () => {
    let on = true;
    meaningWhile(() => on);
    page();
    await chooseMeaning();
    const notice = screen.getByTestId("kanban-search-status");

    // Off in the Settings window, then back to this one: words, said why,
    // before any search is refused.
    on = false;
    fireEvent.focus(window);
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-mode")).toBeNull(),
    );
    expect(notice.textContent).toBe("Meaning off.");
    expect((await details()).textContent).toContain(OFF_NOW);
    fireEvent.keyDown(screen.getByTestId("kanban-search-details"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );
    expect(asked.filter((r) => r.query !== undefined)).toEqual([]);

    // On again: offered again, and the notice no longer holds.
    on = true;
    fireEvent.focus(window);
    const mode = await screen.findByTestId("kanban-search-mode");
    expect(mode.textContent?.replace(/\s+/g, " ").trim()).toBe(
      "Search by: Words",
    );
    expect(notice.textContent).toBe("");
  }, 60_000);

  it("asks what is offered on every focus, and never searches the board for it", async () => {
    page();
    await searchBox();
    await waitFor(() => expect(offersRead).toBeGreaterThan(0));
    const before = offersRead;
    for (let i = 0; i < 3; i += 1) fireEvent.focus(window);
    await waitFor(() => expect(offersRead).toBe(before + 3));
    await new Promise((r) => setTimeout(r, 50));
    // A board search reads the whole board on the desktop; what is offered
    // is a settings read, and costs none.
    expect(asked).toEqual([]);
  }, 60_000);

  it("opening a card while words are in the box asks no new search", async () => {
    // A desktop whose mark moves only on a write: opening a card reads its
    // thread, which writes nothing.
    const d = desktop({ hylla_kanban_board: () => board });
    render(<KanbanPage client={d.client} />);
    const worded = (a: Record<string, unknown>) =>
      (a.request as BoardSearchRequest).query !== undefined;
    const searches = () => d.calls("hylla_board_search").filter(worded).length;
    fireEvent.change(await searchBox(), { target: { value: "card" } });
    await waitFor(() => expect(searches()).toBe(1));

    fireEvent.click(
      await screen.findByRole("button", { name: /^Open Card a/ }),
    );
    await screen.findByTestId("kanban-card-detail");
    await waitFor(() =>
      expect(d.calls("hylla_kanban_card").length).toBeGreaterThan(0),
    );
    // Well past the pause after the thread lands.
    await new Promise((r) => setTimeout(r, SEARCH_PAUSE_MS * 3));
    expect(searches()).toBe(1);
  }, 60_000);

  it("says meaning is getting ready last in the finder, as a passing state, and the words go by themselves once it is ready", async () => {
    // Held still, so only the board's own asking again can clear it.
    markMoves = false;
    let ready = false;
    meaningWhile(() => true);
    const meaningOn = answer;
    answer = (request) => {
      if (request.mode === "vector" && !ready)
        throw {
          error:
            "vector board search is getting ready: the board's vector index is still being made. Search by keyword until it is ready.",
          refusal: "getting_ready",
        };
      return meaningOn(request);
    };
    page();
    await chooseMeaning();
    const notice = screen.getByTestId("kanban-search-status");
    expect(notice.textContent).toBe("");
    const box = screen.getByRole("searchbox", { name: "Search cards" });
    fireEvent.change(box, { target: { value: "bird watching" } });
    await waitFor(() => expect(notice.textContent).toBe("Getting ready…"));
    // A quiet status, never an error.
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.hasAttribute("data-tone")).toBe(false);
    expect(notice.className).not.toContain("sr-only");
    expect(screen.queryByTestId("kanban-search-error")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    // After the search's options and the count, so its clearing moves no
    // control.
    for (const id of ["kanban-filters-toggle", "kanban-shown"])
      expect(
        screen.getByTestId(id).compareDocumentPosition(notice) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();

    // The index is made. Nothing is typed: the board asks again by itself.
    const before = asked.length;
    ready = true;
    await waitFor(() => expect(notice.textContent).toBe(""), {
      timeout: GETTING_READY_RETRY_MS * 3,
    });
    expect(asked.length).toBeGreaterThan(before);
    expect(asked[asked.length - 1]).toEqual({
      query: "bird watching",
      mode: "vector",
      every_word: false,
    });
    await waitFor(() => expect(shownIds()).toEqual(["c"]));
    expect(screen.queryByTestId("kanban-search-error")).toBeNull();
  }, 60_000);

  it("says meaning could not get ready, with why, asks again only on Try again, and clears once ready", async () => {
    markMoves = false;
    let state: "failed" | "ready" = "failed";
    meaningWhile(() => true);
    const meaningOn = answer;
    const WHY =
      "the board's vector index could not be made: attempt to write a readonly database";
    answer = (request) => {
      if (request.mode === "vector" && state === "failed")
        throw {
          error: `vector board search could not get ready: ${WHY}. Try again, or search by keyword.`,
          refusal: "index_failed",
          reason: WHY,
          cause: "read_only",
        };
      return meaningOn(request);
    };
    page();
    await chooseMeaning();
    const box = screen.getByRole("searchbox", { name: "Search cards" });
    fireEvent.change(box, { target: { value: "bird watching" } });
    const failed = await screen.findByTestId("kanban-search-meaning-failed");
    expect(failed.getAttribute("role")).toBe("alert");
    expect(failed.getAttribute("data-tone")).toBe("error");
    expect(failed.textContent).toBe("Not ready.");
    // The rest under Details: what failed, why in plain words, and the
    // storage's own words only on asking.
    const dialog = await details();
    expect(dialog.textContent).toContain(
      "Search by meaning could not get ready. Try again, or search by words.",
    );
    expect(
      within(dialog).getByTestId("kanban-search-details-why").textContent,
    ).toBe("Why: Hylla is not allowed to change the board's file.");
    const detail = within(dialog).getByText(/readonly/);
    expect(detail.closest("[hidden]")).not.toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(detail.closest("[hidden]")).toBeNull());
    // Not getting ready, and not the search's own error.
    expect(screen.getByTestId("kanban-search-status").textContent).toBe("");
    expect(screen.queryByTestId("kanban-search-error")).toBeNull();

    // Nothing is trying on the host, so nothing is asked again by itself.
    const settled = asked.length;
    await new Promise((r) => setTimeout(r, GETTING_READY_RETRY_MS * 2));
    expect(asked.length).toBe(settled);
    expect(retries).toBe(0);

    // Try again: asked of the host, said as getting ready, searched again.
    // The dialog closes, and focus goes to the search box, Details being
    // gone with the failure.
    state = "ready";
    fireEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
    expect(retries).toBe(1);
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-meaning-failed")).toBeNull(),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(box));
    await waitFor(() => expect(shownIds()).toEqual(["c"]));
    expect(screen.getByTestId("kanban-search-status").textContent).toBe("");
    expect(asked.length).toBeGreaterThan(settled);
  }, 60_000);

  it("stops saying getting ready and stops asking again once a search by meaning fails, until the person acts", async () => {
    // Held still, so only the board's own asking again could ask again.
    markMoves = false;
    meaningWhile(() => true);
    const meaningOn = answer;
    // Getting ready at first; once the index is made, the meaning model is
    // down, so every search by meaning fails.
    let ready = false;
    const DOWN =
      "board embedding with fixture/text-embedding-fixture failed: llm transport error: error sending request for url (http://127.0.0.1:9/v1/embeddings)";
    answer = (request) => {
      if (request.mode !== "vector") return meaningOn(request);
      if (!ready)
        throw {
          error:
            "vector board search is getting ready: the board's vector index is still being made. Search by keyword until it is ready.",
          refusal: "getting_ready",
        };
      throw { error: DOWN, refusal: "failed", cause: "model" };
    };
    page();
    await chooseMeaning();
    const notice = screen.getByTestId("kanban-search-status");
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird watching" },
    });
    await waitFor(() => expect(notice.textContent).toBe("Getting ready…"));

    // Ready, and the board asks again by itself: the search fails.
    ready = true;
    const alert = await screen.findByTestId(
      "kanban-search-error",
      {},
      { timeout: GETTING_READY_RETRY_MS * 3 },
    );
    // What failed is what is said, alone: never beside getting ready.
    expect(notice.textContent).toBe("");
    expect(screen.getAllByRole("alert")).toEqual([alert]);
    expect(alert.textContent).toBe("Search failed.");
    // In plain words; the provider's own only on asking.
    const dialog = await details();
    expect(dialog.textContent).toContain(
      "The search could not finish. Cards that hold your words still show.",
    );
    expect(
      within(dialog).getByTestId("kanban-search-details-why").textContent,
    ).toBe("Why: The meaning model did not answer, or could not be used.");
    const raw = within(dialog).getByText(/llm transport error/);
    expect(raw.closest("[hidden]")).not.toBeNull();
    // No Try again: nothing on the host is getting ready.
    expect(within(dialog).queryByRole("button", { name: "Try again" })).toBe(
      null,
    );
    // Escape gives focus back to Details.
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("button", { name: "Details" }),
      ),
    );

    // Nothing asks the host again by itself: each search by meaning embeds
    // the words against the model that is down.
    const failedAt = asked.filter((r) => r.mode === "vector").length;
    await new Promise((r) => setTimeout(r, GETTING_READY_RETRY_MS * 3));
    expect(asked.filter((r) => r.mode === "vector").length).toBe(failedAt);

    // New words ask again, once.
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "bird song" },
    });
    await waitFor(() =>
      expect(asked[asked.length - 1]?.query).toBe("bird song"),
    );
    await new Promise((r) => setTimeout(r, GETTING_READY_RETRY_MS * 2));
    expect(asked.filter((r) => r.mode === "vector").length).toBe(failedAt + 1);
    expect(notice.textContent).toBe("");
  }, 60_000);

  it("says a refused Try again alone, never beside getting ready, and the board's own asking again does not hide it", async () => {
    // The board's mark moves on every read, so each poll searches again.
    meaningWhile(() => true);
    const meaningOn = answer;
    const WHY =
      "the board's vector index could not be made: attempt to write a readonly database";
    answer = (request) => {
      if (request.mode === "vector")
        throw {
          error: `vector board search could not get ready: ${WHY}. Try again, or search by keyword.`,
          refusal: "index_failed",
          reason: WHY,
          cause: "read_only",
        };
      return meaningOn(request);
    };
    // As a host that runs no workflows refuses it.
    const REFUSED = "this host runs no workflows, so no answer can resume one";
    retryRefusal = REFUSED;
    page();
    await chooseMeaning();
    const box = screen.getByRole("searchbox", { name: "Search cards" });
    fireEvent.change(box, { target: { value: "bird watching" } });
    await screen.findByTestId("kanban-search-meaning-failed");
    const ready = screen.getByTestId("kanban-search-status");

    fireEvent.click(
      within(await details()).getByRole("button", { name: "Try again" }),
    );
    expect(retries).toBe(1);
    const said = `${REFUSED.charAt(0).toUpperCase()}${REFUSED.slice(1)}`;
    await screen.findByTestId("kanban-search-meaning-failed");
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );
    expect((await details()).textContent).toContain(said);
    expect(ready.textContent).toBe("");

    // The board reads again and searches again; the host still says the
    // index failed. The refused Try again stays what is said, alone.
    const settled = asked.length;
    await waitFor(() => expect(asked.length).toBeGreaterThan(settled + 1), {
      timeout: GETTING_READY_RETRY_MS * 4,
    });
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByTestId("kanban-search-details").textContent).toContain(
      said,
    );
    expect(ready.textContent).toBe("");
    // The open dialog hides the page from readers, so counted by role here.
    expect(document.querySelectorAll('[role="alert"]')).toHaveLength(1);
  }, 60_000);

  it("never lets an old answer bring back a mode turned off since", async () => {
    let on = true;
    meaningWhile(() => on);
    const meaningOn = answer;
    // The offer read when the window first comes back is held: it was asked
    // while meaning was on, and answers after it was turned off.
    const stale = held();
    let offers = 0;
    answer = (request) => {
      if (request.query === undefined && ++offers === 2) return stale.later;
      return meaningOn(request);
    };
    page();
    await searchBox();
    await screen.findByTestId("kanban-search-mode");

    fireEvent.focus(window);
    await waitFor(() => expect(offers).toBe(2));
    on = false;
    fireEvent.focus(window);
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-mode")).toBeNull(),
    );

    // The older answer lands last, still offering meaning. It is not the
    // host's word now.
    stale.settle({ ...finding(), modes: ["keyword", "vector", "mixed"] });
    await stale.later;
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByTestId("kanban-search-mode")).toBeNull();
  }, 60_000);

  it("shows no answer for other words: a space after the last word searches again (DL-560)", async () => {
    const whole = held();
    answer = (request) => {
      if (request.query === "pel") return finding("d");
      if (request.query === "pel ") return whole.later;
      return finding();
    };
    page();
    const box = await searchBox();
    fireEvent.change(box, { target: { value: "pel" } });
    await waitFor(() => expect(shownIds()).toEqual(["d"]));
    const shown = screen.getByTestId("kanban-shown");
    expect(shown.textContent).toBe("1 of 5 cards");

    // The same letters, now a whole word: the answer for "pel" is not its
    // answer, so it shows nothing of it and says the search is coming.
    fireEvent.change(box, { target: { value: "pel " } });
    expect(shownIds()).toEqual([]);
    expect(shown.textContent).toBe("0 of 5 cards. Searching more…");
    await waitFor(() => expect(asked[asked.length - 1]?.query).toBe("pel "));
    expect(shownIds()).toEqual([]);
    expect(shown.textContent).toBe("0 of 5 cards. Searching more…");

    whole.settle(finding("c"));
    await waitFor(() => expect(shownIds()).toEqual(["c"]));
    expect(shown.textContent).toBe("1 of 5 cards");
  }, 60_000);

  it("says a failed search out loud and shows no card as a match", async () => {
    // A failure of no kind the board knows is said plainly, the desktop's
    // own words kept for asking.
    const locked = {
      error: "settings.db write stayed locked for 8 attempts (SQLite code 5)",
      refusal: "other",
    };
    answer = (request) => {
      if (request.query !== undefined) throw locked;
      return finding();
    };
    page();
    fireEvent.change(await searchBox(), { target: { value: "anything" } });
    const alert = await screen.findByTestId("kanban-search-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe("Search failed.");
    const dialog = await details();
    expect(
      within(dialog).getByText(
        "The search could not finish. Cards that hold your words still show.",
      ),
    ).toBeTruthy();
    const raw = within(dialog).getByText(
      "Settings.db write stayed locked for 8 attempts (SQLite code 5)",
    );
    expect(raw.closest("[hidden]")).not.toBeNull();
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-search-details")).toBeNull(),
    );
    expect(shownIds()).toEqual([]);
    // A card whose own text holds the words still shows: the failure adds
    // nothing, and takes nothing away.
    fireEvent.change(screen.getByRole("searchbox", { name: "Search cards" }), {
      target: { value: "card a" },
    });
    await screen.findByTestId("kanban-search-error");
    expect(shownIds()).toEqual(["a"]);
  }, 60_000);
});

describe("what waits on you is a column, not a section (DL-531 item 1)", () => {
  it("shows no list of asking cards above the columns, even for a card in Done", async () => {
    board.columns = [
      { name: "waiting_on_human", label: "Waiting on you", position: 0 },
      ...board.columns.map((c) => ({ ...c, position: c.position + 1 })),
    ];
    board.free_cards[0] = {
      ...board.free_cards[0],
      column: "waiting_on_human",
    };
    page();
    const strip = await screen.findByTestId("kanban-board");
    // Every card asks a question, two of them from Done: each shows once,
    // in its own column, and nowhere else on the page.
    for (const card of board.free_cards) {
      expect(
        screen.getAllByRole("button", {
          name: new RegExp(`^Open ${card.title},`),
        }),
      ).toHaveLength(1);
      expect(screen.getAllByText(card.title)).toHaveLength(1);
    }
    expect(screen.queryByTestId("kanban-waiting")).toBeNull();
    expect(
      screen.queryByRole("heading", { name: "Waiting on you" }),
    ).toBeNull();
    expect(screen.queryByText(/^\+\d+ more$/)).toBeNull();
    // The one "Waiting on you" on the page, beside the finder's filter, is
    // the column, and it is the first, furthest left.
    const waiting = screen
      .getAllByText("Waiting on you")
      .filter((el) => !el.closest("[data-board-header]"));
    expect(waiting).toHaveLength(1);
    const first = strip.querySelector("[data-column]");
    expect(first?.getAttribute("data-column")).toBe("waiting_on_human");
    expect(waiting[0].closest("[data-column]")).toBe(first);
  });
});
