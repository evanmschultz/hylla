// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type BoardSearchAnswer,
  type BoardSearchRequest,
  createHyllaClient,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { loadAppDesign } from "@/styles/tailwindDesign";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import KanbanPage, { WAITING_SHOWN } from "./KanbanPage";

// The page, its finder and Hylla's own client and board reader run for real.
// Only the desktop answers, through Tauri's own IPC mock, at the true
// boundary. Installed before any module loads: some ask the desktop as they
// import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

let board: KanbanBoard;
/** Every board search the page asked the desktop, in order. */
let asked: BoardSearchRequest[];
/** What the desktop's board search answers. */
let answer: (request: BoardSearchRequest) => BoardSearchAnswer;
beforeEach(() => {
  stubDraftStorage();
  board = five();
  asked = [];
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
        mark += 1;
        return { mark: String(mark) };
      case "hylla_workflow_events":
        return { items: [], truncated: false };
      case "hylla_board_search": {
        const request = (args as { request: BoardSearchRequest }).request;
        asked.push(request);
        return answer(request);
      }
      default:
        throw `the test's desktop has no ${cmd}`;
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

const waitingShown = () =>
  [
    ...screen
      .getByTestId("kanban-waiting")
      .querySelectorAll("[data-waiting-card-id]"),
  ].map((e) => e.getAttribute("data-waiting-card-id")?.split("/").pop());

describe("the board's finder (DL-517)", () => {
  it("sits under the heading and above what waits on you, in a bar that holds at the top", async () => {
    const { container } = page();
    const bar = await screen.findByTestId("kanban-finder-bar");
    const heading = screen.getByRole("heading", { level: 1 });
    const waiting = screen.getByTestId("kanban-waiting");
    expect(
      heading.compareDocumentPosition(bar) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      bar.compareDocumentPosition(waiting) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(within(bar).getByTestId("kanban-finder")).toBeTruthy();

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
    const sort = await screen.findByTestId("kanban-sort");
    await waitFor(() =>
      expect(sort.textContent?.replace(/\s+/g, " ").trim()).toBe(
        "Sort: Newest first",
      ),
    );
    // Named by the word it shows; the order is its value.
    expect(sort.getAttribute("aria-label")).toBeNull();
    expect(screen.getByRole("combobox", { name: "Sort:" })).toBe(sort);
    expect(sort.querySelector("svg[aria-hidden='true']")).toBeTruthy();
  });

  it("looks pressed while the filters are open, and shows each one on as a chip that takes it off", async () => {
    page();
    const toggle = await screen.findByRole("button", { name: "Filters" });
    expect(toggle.querySelector("svg[aria-hidden='true']")).toBeTruthy();
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByTestId("kanban-filter-chips")).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const design = await loadAppDesign();
    const pressed = [...toggle.classList]
      .filter((c) => c.startsWith("aria-expanded:"))
      .map((c) => design.candidatesToCss([c])[0] ?? "")
      .join("\n");
    expect(pressed).toMatch(/background-color/);
    expect(pressed).toMatch(/border-color/);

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
    const box = await screen.findByRole("searchbox", { name: "Search cards" });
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

  it("says a refused search out loud and shows no card as a match", async () => {
    answer = (request) => {
      if (request.query !== undefined)
        throw "vector board search needs board embeddings, which are off. Turn them on in the `board.search` setting, or search by keyword.";
      return {
        at_seq: 1,
        cards: [],
        matched: 0,
        truncated: false,
        next_cursor: null,
        modes: ["keyword"],
      };
    };
    page();
    fireEvent.change(
      await screen.findByRole("searchbox", { name: "Search cards" }),
      { target: { value: "anything" } },
    );
    const alert = await screen.findByTestId("kanban-search-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("board.search");
    expect(shownIds()).toEqual([]);
  }, 60_000);
});

describe("what waits on you (DL-517 item 2)", () => {
  it("lists the first three, then +N more, which shows the rest and folds them again", async () => {
    page();
    await screen.findByTestId("kanban-waiting");
    expect(WAITING_SHOWN).toBe(3);
    expect(waitingShown()).toEqual(["a", "b", "c"]);
    const more = screen.getByRole("button", { name: "+2 more" });
    expect(more.getAttribute("aria-expanded")).toBe("false");
    expect(more.getAttribute("aria-controls")).toBe(
      screen.getByTestId("kanban-waiting").querySelector("ul")?.id,
    );
    fireEvent.click(more);
    expect(waitingShown()).toEqual(["a", "b", "c", "d", "e"]);
    const fewer = screen.getByRole("button", { name: "Show fewer" });
    expect(fewer.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(fewer);
    expect(waitingShown()).toEqual(["a", "b", "c"]);
  });

  it("offers no +N more when three or fewer wait", async () => {
    board.free_cards = board.free_cards.slice(0, 3);
    page();
    await screen.findByTestId("kanban-waiting");
    expect(waitingShown()).toEqual(["a", "b", "c"]);
    expect(screen.queryByTestId("kanban-waiting-more")).toBeNull();
  });
});
