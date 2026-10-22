// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { ExplorerSearch, SEARCH_PAGE } from "./ExplorerSearch";
import { FakeDisk, type FakeEntry } from "./fsBoundary.test-support";

/**
 * Every match a search finds is reachable from the list: the desktop answers a
 * page at a time (`fs_search`'s `limit` and `offset`), and the list asks for
 * the next one when the reader does. The desktop's own paging is proven on
 * the real app (`tests/real-app/explorer.test.ts`).
 *
 * The list pages small here: rendering hundreds of hits in jsdom is what made
 * these tests outrun their bound under load, and paging is the same at any size.
 */

const N = 7;
/** The page the list asks the desktop for here. */
const PAGE_SIZE = 3;
const DISK = new FakeDisk({
  "/w": [
    ...Array.from(
      { length: N },
      (_, i): FakeEntry => ({
        name: `f${String(i).padStart(3, "0")}.txt`,
        kind: "file",
      }),
    ),
    { name: "Pictures", kind: "dir", protected: true },
  ],
  "/w/Pictures": [{ name: "f999.txt", kind: "file" }],
});

/** Every page asked for: from where, and how many. */
let pages: { offset: unknown; limit: unknown }[] = [];

beforeEach(() => {
  pages = [];
  mockIPC((cmd, args) => {
    if (cmd === "fs_search") {
      const a = args as Record<string, unknown>;
      pages.push({ offset: a.offset, limit: a.limit });
    }
    const answer = DISK.handle(cmd, args);
    if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
    return answer;
  });
});

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const hits = () => document.querySelectorAll("[data-search-hit]").length;

describe("a search with more matches than one page", () => {
  it("asks the desktop for 200 hits at a time unless told otherwise", async () => {
    expect(SEARCH_PAGE).toBe(200);
    render(
      <ExplorerSearch
        rootPath="/w"
        onOpenFile={() => {}}
        open
        onRequestClose={() => {}}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "f" },
    });
    await waitFor(() => expect(hits()).toBe(N));
    expect(pages).toEqual([{ offset: 0, limit: 200 }]);
  });

  it("shows how many there are, and every one is a tap or two away", async () => {
    render(
      <ExplorerSearch
        rootPath="/w"
        onOpenFile={() => {}}
        open
        onRequestClose={() => {}}
        touch
        pageSize={PAGE_SIZE}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "f" },
    });
    await waitFor(() => expect(hits()).toBe(3));
    expect(screen.getByText("3 of 7")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(hits()).toBe(6));
    expect(screen.getByText("6 of 7")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(hits()).toBe(N));
    // All shown: no count, no button, and no word of a partial list.
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
    expect(screen.queryByText(/ of 7/)).toBeNull();
    expect(screen.queryByText(/Some results only|Type more/)).toBeNull();
    // Each page carried on from the last; none asked for everything at once.
    expect(pages).toEqual([
      { offset: 0, limit: 3 },
      { offset: 3, limit: 3 },
      { offset: 6, limit: 3 },
    ]);
    // Each match once, and nothing from the guarded folder.
    const names = [...document.querySelectorAll("[data-search-hit]")].map(
      (el) => el.getAttribute("data-search-hit"),
    );
    expect(new Set(names).size).toBe(N);
    expect(names).not.toContain("Pictures/f999.txt");
    expect(
      screen.getByTestId("explorer-search-skipped-protected").textContent,
    ).toBe("1 protected folder skipped");
  });

  it("a new word starts again from the first page", async () => {
    render(
      <ExplorerSearch
        rootPath="/w"
        onOpenFile={() => {}}
        open
        onRequestClose={() => {}}
        pageSize={PAGE_SIZE}
      />,
    );
    const box = screen.getByRole("textbox", { name: "Search files" });
    fireEvent.change(box, { target: { value: "f" } });
    await waitFor(() => expect(hits()).toBe(3));
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(hits()).toBe(6));
    fireEvent.change(box, { target: { value: "f001" } });
    const fewer = (
      DISK.handle("fs_search", { root: "/w", query: "f001" }) as {
        total: number;
      }
    ).total;
    expect(fewer).toBeLessThan(PAGE_SIZE);
    await waitFor(() => expect(hits()).toBe(fewer));
    expect(screen.queryByText(/ of /)).toBeNull();
    expect(pages[pages.length - 1]).toEqual({ offset: 0, limit: 3 });
  });
});

describe("a search the desktop refuses", () => {
  /** While set, `fs_search` refuses every page from `fromOffset` on. */
  let refusing = true;
  const refuseFrom = (fromOffset: number) => {
    refusing = true;
    clearMocks();
    mockIPC((cmd, args) => {
      if (cmd === "fs_search" && refusing) {
        const offset = Number((args as Record<string, unknown>).offset);
        if (offset >= fromOffset) throw new Error("walk refused");
      }
      const answer = DISK.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    });
  };

  beforeEach(() => {
    // The refusal is logged by design; it is not this test's output.
    vi.spyOn(console, "error").mockImplementation(() => {});
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("says the search failed, never that nothing matched", async () => {
    refuseFrom(0);
    render(
      <ExplorerSearch
        rootPath="/w"
        onOpenFile={() => {}}
        open
        onRequestClose={() => {}}
        touch
        pageSize={PAGE_SIZE}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "f" },
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Search failed");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(screen.queryByText("No matches")).toBeNull();
    expect(screen.queryByText("Searching…")).toBeNull();
    expect(hits()).toBe(0);
  });

  it("a refused next page says so and keeps the hits already shown", async () => {
    refuseFrom(PAGE_SIZE);
    render(
      <ExplorerSearch
        rootPath="/w"
        onOpenFile={() => {}}
        open
        onRequestClose={() => {}}
        touch
        pageSize={PAGE_SIZE}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "f" },
    });
    await waitFor(() => expect(hits()).toBe(PAGE_SIZE));
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("More not loaded");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(hits()).toBe(PAGE_SIZE);
    expect(screen.queryByText("No matches")).toBeNull();
    expect(screen.queryByText("Search failed")).toBeNull();
    // The reader can ask again.
    const more = screen.getByRole("button", {
      name: "Show more",
    }) as HTMLButtonElement;
    expect(more.disabled).toBe(false);

    // Asked again and answered: the refusal is withdrawn.
    refusing = false;
    fireEvent.click(more);
    await waitFor(() => expect(hits()).toBe(2 * PAGE_SIZE));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
