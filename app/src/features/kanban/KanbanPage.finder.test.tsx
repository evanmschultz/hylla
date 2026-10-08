// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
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
import KanbanPage from "./KanbanPage";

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
beforeEach(() => {
  stubDraftStorage();
  board = five();
  let mark = 0;
  mockWindows("main");
  mockIPC((cmd) => {
    switch (cmd) {
      case "hylla_kanban_board":
        return board;
      case "hylla_kanban_board_mark":
        mark += 1;
        return { mark: String(mark) };
      case "hylla_workflow_events":
        return { items: [], truncated: false };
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

/** The header row's magnifier opens the finder in that row (DL-557). */
async function openFinder(): Promise<void> {
  fireEvent.click(await screen.findByRole("button", { name: "Search cards" }));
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
    await openFinder();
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
