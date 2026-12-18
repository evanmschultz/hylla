// @vitest-environment jsdom

import type {
  KanbanColumn,
  LinkCandidate,
  LinkCandidates,
  LinkCandidatesRequest,
  LinkMode,
} from "@/lib/hylla";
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
import { BoardColumnsContext } from "./boardNames";
import { desktop } from "./desktop.test-support";
import { LinkPicker } from "./LinkPicker";

// The picker, its filters and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock. The desktop here stands in
// for the Rust half: it answers `in_column` and `archived` as agreed.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  // cmdk and Radix keep the chosen row in sight; jsdom draws nothing.
  Element.prototype.scrollIntoView = () => {};
  // Radix Select asks for it; jsdom lacks it.
  Element.prototype.hasPointerCapture = () => false;
  // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const COLUMNS: KanbanColumn[] = [
  { name: "backlog", label: "Backlog", position: 0 },
  { name: "in_progress", label: "Running", position: 1 },
  { name: "done", position: 2 },
];

type Card = Extract<LinkCandidate, { kind: "card" }>;

function card(title: string, column: string, archived = false): Card {
  return {
    kind: "card",
    id: title,
    title,
    column,
    ...(archived ? { archived: true } : {}),
  };
}

const CARDS: Card[] = [
  card("Alpha", "backlog"),
  card("Beta", "in_progress"),
  card("Gamma", "backlog"),
  card("Old one", "done", true),
];

/** The stand-in's page: cards in the column asked, archived ones if asked. */
function answer(r: LinkCandidatesRequest): LinkCandidates {
  if (r.mode === "comment") {
    return {
      mode: "comment",
      items: [
        {
          kind: "comment",
          id: "c1",
          card_id: r.in_card ?? "",
          entry: "comment",
          author: "planner",
          first_line: "A comment line.",
        },
      ],
      start: 0,
      total: 1,
    };
  }
  if (r.mode === "file") {
    return { mode: "file", items: [], start: 0, total: 0, project: "/p" };
  }
  if (
    r.in_column !== undefined &&
    !COLUMNS.some((c) => c.name === r.in_column)
  ) {
    throw { error: `This board has no column "${r.in_column}".` };
  }
  const items = CARDS.filter(
    (c) =>
      (r.in_column === undefined || c.column === r.in_column) &&
      (r.archived === true || c.archived !== true) &&
      c.title.toLowerCase().includes(r.query.toLowerCase()),
  );
  return { mode: "card", items, start: 0, total: items.length };
}

function openPicker({
  phone = false,
  columns = COLUMNS,
  respond = answer,
  boardColumns = [],
}: {
  phone?: boolean;
  columns?: KanbanColumn[];
  respond?: (r: LinkCandidatesRequest) => LinkCandidates;
  /** The columns of the board the picker is open on. */
  boardColumns?: KanbanColumn[];
} = {}) {
  const asked: LinkCandidatesRequest[] = [];
  const d = desktop({
    hylla_link_candidates: ({ request }) => {
      const r = request as LinkCandidatesRequest;
      asked.push(r);
      return respond(r);
    },
    hylla_board_columns: () => columns,
    hylla_kanban_card: ({ cardId }) => ({
      card: null,
      free_card: {
        archived: CARDS.find((c) => c.id === cardId)?.archived === true,
      },
    }),
  });
  const onPick = vi.fn();
  const onClose = vi.fn();
  const picker = (
    <BoardColumnsContext.Provider value={boardColumns}>
      <LinkPicker
        client={d.client}
        linking={{ links: [], setLinks: () => {} }}
        phone={phone}
        onPick={onPick}
        onClose={onClose}
        listMax={300}
      />
    </BoardColumnsContext.Provider>
  );
  const view = render(picker);
  return { asked, onPick, onClose, view, picker, desk: d };
}

function field(): HTMLInputElement {
  return screen.getByRole("combobox", { name: "Link to" }) as HTMLInputElement;
}

function filtersButton(): HTMLElement {
  return screen.getByRole("button", { name: /^Filters/ });
}

function row(title: string): HTMLElement {
  return screen.getByRole("option", { name: new RegExp(`^${title}`) });
}

/** The newest card-list ask. */
function lastCardAsk(asked: LinkCandidatesRequest[]): LinkCandidatesRequest {
  const card = asked.filter((r) => r.mode === "card");
  const last = card[card.length - 1];
  if (last === undefined) throw new Error("no card list was asked");
  return last;
}

/** Opens the row by pointer: `detail` 1 is a click, 0 a key. */
function openRow(by: "pointer" | "key" = "pointer"): void {
  fireEvent.click(filtersButton(), { detail: by === "pointer" ? 1 : 0 });
}

async function chooseColumn(words: string): Promise<void> {
  const list = await screen.findByRole("combobox", { name: "Column" });
  fireEvent.keyDown(list, { key: "ArrowDown" });
  const choice = await screen.findByRole("option", { name: words });
  await act(async () => {
    fireEvent.click(choice);
  });
}

function toMode(mode: LinkMode): void {
  const words = { file: "File", card: "Card", comment: "Comment" }[mode];
  fireEvent.click(screen.getByRole("tab", { name: words }));
}

/** The row the combobox names as chosen. */
async function chosenIs(title: string): Promise<void> {
  await waitFor(() => {
    const at = document.getElementById(
      field().getAttribute("aria-activedescendant") ?? "",
    );
    expect(at).toBe(row(title));
  });
}

describe("the [[ picker's Filters button", () => {
  it("is named Filters, with no row open and no filter, as the picker was", async () => {
    openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    const button = filtersButton();
    expect(button.getAttribute("aria-label")).toBe("Filters");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("combobox", { name: "Column" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Archived too" })).toBeNull();
  });

  it("opens one row with the columns and Archived too, and closes it again", async () => {
    openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    openRow();
    expect(filtersButton().getAttribute("aria-expanded")).toBe("true");
    const list = await screen.findByRole("combobox", { name: "Column" });
    expect(list.textContent).toContain("All columns");
    fireEvent.keyDown(list, { key: "ArrowDown" });
    const names = (await screen.findAllByRole("option"))
      .map((o) => o.textContent)
      .filter((t) => t !== null && !/^(Alpha|Beta|Gamma)/.test(t));
    expect(names).toEqual(["All columns", "Backlog", "Running", "Done"]);
    fireEvent.keyDown(screen.getByRole("option", { name: "Backlog" }), {
      key: "Escape",
    });
    expect(screen.getByRole("switch", { name: "Archived too" })).toBeTruthy();
    openRow();
    expect(screen.queryByRole("combobox", { name: "Column" })).toBeNull();
    expect(filtersButton().getAttribute("aria-expanded")).toBe("false");
  });

  it("asks the first page again with the same words for the column chosen, and says Filters, on", async () => {
    const { asked } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    fireEvent.change(field(), { target: { value: "a" } });
    await screen.findByRole("option", { name: /^Beta/ });
    openRow();
    await chooseColumn("Backlog");
    await waitFor(() =>
      expect(screen.queryByRole("option", { name: /^Beta/ })).toBeNull(),
    );
    const ask = lastCardAsk(asked);
    expect(ask.in_column).toBe("backlog");
    expect(ask.query).toBe("a");
    expect(ask.cursor).toBeUndefined();
    expect(filtersButton().getAttribute("aria-label")).toBe("Filters, on");
    expect(row("Alpha")).toBeTruthy();
  });

  it("sends archived: true with Archived too, and marks an archived row Archived in words", async () => {
    const { asked } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    expect(screen.queryByRole("option", { name: /^Old one/ })).toBeNull();
    expect(lastCardAsk(asked).archived).toBeUndefined();
    openRow();
    fireEvent.click(screen.getByRole("switch", { name: "Archived too" }));
    const old = await screen.findByRole("option", { name: /^Old one/ });
    expect(lastCardAsk(asked).archived).toBe(true);
    expect(within(old).getByText("Archived")).toBeTruthy();
    expect(within(row("Alpha")).queryByText("Archived")).toBeNull();
    expect(filtersButton().getAttribute("aria-label")).toBe("Filters, on");
  });

  it("links an archived card picked with Archived too", async () => {
    const { onPick } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    openRow();
    fireEvent.click(screen.getByRole("switch", { name: "Archived too" }));
    fireEvent.click(await screen.findByRole("option", { name: /^Old one/ }));
    await waitFor(() =>
      expect(onPick).toHaveBeenCalledWith("Old one", {
        kind: "card",
        id: "Old one",
      }),
    );
  });

  it("starts with no filter each time the picker opens", async () => {
    const { asked, view, picker } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    openRow();
    await chooseColumn("Running");
    fireEvent.click(screen.getByRole("switch", { name: "Archived too" }));
    await waitFor(() =>
      expect(filtersButton().getAttribute("aria-label")).toBe("Filters, on"),
    );
    view.rerender(<div />);
    view.rerender(picker);
    await screen.findByRole("option", { name: /^Alpha/ });
    expect(filtersButton().getAttribute("aria-label")).toBe("Filters");
    expect(screen.queryByRole("combobox", { name: "Column" })).toBeNull();
    const ask = lastCardAsk(asked);
    expect(ask.in_column).toBeUndefined();
    expect(ask.archived).toBeUndefined();
  });

  it("is not shown in the File tab, nor inside a picked card's comments", async () => {
    const { asked } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    toMode("file");
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /^Filters/ })).toBeNull(),
    );
    toMode("comment");
    // The card step of the Comment tab is filtered as the Card tab is.
    openRow();
    await chooseColumn("Backlog");
    await waitFor(() => expect(lastCardAsk(asked).in_column).toBe("backlog"));
    fireEvent.click(await screen.findByRole("option", { name: /^Gamma/ }));
    await screen.findByRole("option", { name: /A comment line/ });
    expect(screen.queryByRole("button", { name: /^Filters/ })).toBeNull();
    const inCard = asked[asked.length - 1];
    expect(inCard?.mode).toBe("comment");
    expect(inCard?.in_column).toBeUndefined();
  });

  it("shows the board's refusal of a column it does not know where a failed page is said", async () => {
    openPicker({
      columns: [...COLUMNS, { name: "gone", label: "Gone", position: 3 }],
    });
    await screen.findByRole("option", { name: /^Alpha/ });
    openRow();
    await chooseColumn("Gone");
    expect((await screen.findByRole("alert")).textContent).toBe(
      'This board has no column "gone".',
    );
  });

  it("chooses the best match again after a filter changes, as after new words", async () => {
    openPicker({
      respond: (r) => {
        const page = answer({ ...r, in_column: undefined });
        if (r.in_column === undefined) return page;
        // The stand-in ranks this column's cards in another order.
        return { ...page, items: [...page.items].reverse() };
      },
    });
    await screen.findByRole("option", { name: /^Alpha/ });
    await chosenIs("Alpha");
    fireEvent.keyDown(field(), { key: "ArrowDown" });
    await chosenIs("Beta");
    openRow();
    await chooseColumn("Backlog");
    await waitFor(() =>
      expect(screen.getAllByRole("option")[0]).toBe(row("Gamma")),
    );
    await chosenIs("Gamma");
  });

  it("keeps focus in the search field when opened by pointer, and moves it into the row by key", async () => {
    openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    field().focus();
    expect(
      fireEvent.mouseDown(filtersButton()),
      "a press must not take focus from the field",
    ).toBe(false);
    openRow("pointer");
    await screen.findByRole("combobox", { name: "Column" });
    expect(document.activeElement).toBe(field());
    openRow("pointer");
    filtersButton().focus();
    openRow("key");
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("combobox", { name: "Column" }),
      ),
    );
  });

  it("leaves Escape to close the picker from the row, and an open column list closes alone", async () => {
    const { onClose } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    openRow();
    const list = await screen.findByRole("combobox", { name: "Column" });
    fireEvent.keyDown(list, { key: "ArrowDown" });
    fireEvent.keyDown(await screen.findByRole("option", { name: "Backlog" }), {
      key: "Escape",
    });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("switch", { name: "Archived too" }), {
      key: "Escape",
    });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(filtersButton(), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("takes no row's Return from the Filters button", async () => {
    const { onPick } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    await chosenIs("Alpha");
    fireEvent.keyDown(filtersButton(), { key: "Enter" });
    await new Promise((r) => setTimeout(r, 20));
    expect(onPick).not.toHaveBeenCalled();
  });

  it("reads the columns only once the row first opens", async () => {
    const { desk } = openPicker();
    await screen.findByRole("option", { name: /^Alpha/ });
    expect(desk.calls("hylla_board_columns")).toHaveLength(0);
    openRow();
    await screen.findByRole("combobox", { name: "Column" });
    await waitFor(() =>
      expect(desk.calls("hylla_board_columns")).toHaveLength(1),
    );
  });
});

describe("a card row's column", () => {
  const waiting = (column: string): LinkCandidates => {
    const items = [card("Alpha", column)];
    return { mode: "card", items, start: 0, total: items.length };
  };

  it("is the board's own name for it, in the row's words and its name", async () => {
    openPicker({
      respond: () => waiting("waiting_on_human"),
      boardColumns: [
        { name: "waiting_on_human", label: "Waiting on you", position: 0 },
      ],
    });
    const alpha = await screen.findByRole("option", { name: /^Alpha/ });
    expect(alpha.textContent).toBe("AlphaWaiting on you");
    expect(alpha.textContent).not.toContain("waiting_on_human");
    expect(screen.getByRole("option", { name: /Waiting on you$/ })).toBe(alpha);
    expect(
      screen.queryByRole("option", { name: /waiting_on_human/ }),
    ).toBeNull();
  });

  it("is named from its id, as the board names it, where the board declares no such column", async () => {
    openPicker({
      respond: () => waiting("role_constitutions"),
      boardColumns: [{ name: "backlog", label: "Backlog", position: 0 }],
    });
    const alpha = await screen.findByRole("option", { name: /^Alpha/ });
    expect(alpha.textContent).toBe("AlphaRole constitutions");
  });
});

describe("the filter row's list budget", () => {
  it.each([
    { phone: false, row: "(2rem + 0.5rem)" },
    { phone: true, row: "(var(--touch-target) + 0.5rem)" },
  ])("reserves one control and both padding edges (phone=$phone)", async ({
    phone,
    row,
  }) => {
    openPicker({ phone });
    await screen.findByRole("option", { name: /^Alpha/ });
    const list = screen.getByRole("listbox", { name: "What you can link" });
    openRow();
    await screen.findByRole("combobox", { name: "Column" });
    expect(list.style.maxHeight).toBe(`calc(min(18rem, 300px) - ${row})`);
  });
});

describe("the picker's filters on the phone", () => {
  it("are finger size, and the open row takes one list row's room", async () => {
    openPicker({ phone: true });
    await screen.findByRole("option", { name: /^Alpha/ });
    // The shared finger size, `--touch-target`, which the real app measures.
    expect(filtersButton().getAttribute("data-size")).toBe("touch");
    const list = screen.getByRole("listbox", { name: "What you can link" });
    const closedRoom = list.style.maxHeight;
    openRow();
    const column = await screen.findByRole("combobox", { name: "Column" });
    expect(column.className).toContain("h-(--touch-target)");
    const archived = screen.getByRole("switch", { name: "Archived too" });
    expect(archived.closest("label")?.className).toContain(
      "min-h-(--touch-target)",
    );
    expect(list.style.maxHeight).not.toBe(closedRoom);
    expect(list.style.maxHeight).toContain("var(--touch-target)");
  });
});
