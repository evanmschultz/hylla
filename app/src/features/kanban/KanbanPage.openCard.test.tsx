// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard, KanbanQuestion } from "@/lib/hylla";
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
import { replyDesktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";

/**
 * AN OPEN CARD ALWAYS SHOWS ITS TRUE STATE: a thread that could not be read
 * says so, with a way to try again, and a card that left the board is read
 * again, so what it shows is what the desktop holds.
 */

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

const POLL_INTERVAL_MS = TEST_BOARD_SYNC.mark_poll_ms;
/** Longer than one poll, so the next read has landed. */
const NEXT_READ = { timeout: POLL_INTERVAL_MS * 3 };
const CARD = "hylla.work@main/card/k1";
const OTHER = "hylla.work@main/card/k2";
const FAILED = "the card read failed";

beforeEach(() => {
  stubDraftStorage();
  vi.spyOn(console, "warn").mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
});

function freeCard(
  id: string,
  title: string,
  comments: readonly string[],
): KanbanFreeCard {
  return {
    id,
    title,
    column: "backlog",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: comments.map((body, i) => ({
      id: `${id}/c${i}`,
      author: "builder",
      body,
    })),
    questions: [],
    outcomes: [],
  };
}

function boardOf(cards: KanbanFreeCard[]): KanbanBoard {
  return {
    columns: [{ name: "backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/** The card as the desktop reads it once archived, with these comments. */
const archived = (...comments: string[]): KanbanFreeCard => ({
  ...freeCard(CARD, "Release name", comments),
  archived: true,
});

/** An open question, so the notice says whether a reply can be saved. */
const question: KanbanQuestion = {
  id: `${CARD}/q1`,
  author: "orchestrator",
  title: "Which name?",
  body: "Fjord or Lagom.",
  caused_by: null,
  answers: [],
};

/**
 * The page over a board the test changes. A whole read of the card off the
 * board finds `off`: the card archived, or null once deleted. With `fail`
 * set, every whole read fails with those words.
 */
function page() {
  const world = {
    cards: [
      freeCard(CARD, "Release name", ["First note."]),
      freeCard(OTHER, "Icon", ["Icon note."]),
    ],
    off: null as KanbanFreeCard | null,
    fail: null as string | null,
  };
  const { client, wrote, calls } = replyDesktop(vi.fn(), vi.fn(), {
    hylla_kanban_board: () => boardOf(world.cards),
    hylla_kanban_card: ({ cardId }) => {
      if (world.fail !== null) throw { error: world.fail };
      return {
        card: null,
        free_card:
          world.cards.find((c) => c.id === cardId) ??
          (cardId === CARD ? world.off : null),
      };
    },
  });
  render(<KanbanPage client={client} />);
  /** Whole reads of card `id` asked for so far. */
  const reads = (id = CARD) =>
    calls("hylla_kanban_card").filter((a) => a.cardId === id).length;
  const open = async (title: string) => {
    fireEvent.click(
      await screen.findByRole("button", { name: new RegExp(`^Open ${title}`) }),
    );
    return screen.findByRole("region", { name: title });
  };
  /** Somebody else's write: the board's mark moves. */
  const change = (edit: () => void) => {
    edit();
    wrote();
  };
  const leave = () =>
    change(() => {
      world.cards = world.cards.filter((c) => c.id !== CARD);
    });
  const touchOther = (title: string) =>
    change(() => {
      world.cards = world.cards.map((c) =>
        c.id === OTHER ? { ...c, title, version: `${c.version}+` } : c,
      );
    });
  return { world, reads, open, change, leave, touchOther };
}

/** Real time passing, with the page's polls landing inside it. */
async function pollsPass(n: number): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * n));
  });
}

/** The card kept open after it left the board, the question about it answered. */
async function keepOpen(): Promise<void> {
  const ask = await screen.findByRole(
    "alertdialog",
    { name: "This card is no longer on the board" },
    NEXT_READ,
  );
  fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
}

describe("an open card's thread read", () => {
  it("says a failed read in the panel, never Loading, and Try again reads it", async () => {
    const t = page();
    t.world.fail = FAILED;
    const panel = await t.open("Release name");
    const failed = await within(panel).findByTestId("kanban-card-thread-error");
    expect(failed.getAttribute("role")).toBe("alert");
    expect(failed.getAttribute("data-tone")).toBe("error");
    expect(within(failed).getByText("Thread unavailable")).toBeTruthy();
    expect(failed.textContent).toContain(FAILED);
    expect(failed.textContent).toContain("retrying…");
    expect(within(panel).queryByTestId("kanban-thread-loading")).toBe(null);
    expect(panel.textContent).not.toContain("Loading");

    t.world.fail = null;
    const before = t.reads();
    fireEvent.click(within(failed).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(t.reads()).toBe(before + 1), { timeout: 200 });
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    expect(within(panel).queryByTestId("kanban-card-thread-error")).toBe(null);
  }, 15_000);

  it("keeps the thread shown when a later read fails, and says the latest could not be read", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.fail = FAILED;
    t.change(() => {
      t.world.cards = t.world.cards.map((c) =>
        c.id === CARD
          ? {
              ...freeCard(CARD, "Release name", ["First note.", "Second."]),
              version: "v2",
            }
          : c,
      );
    });
    const failed = await within(panel).findByTestId(
      "kanban-card-thread-error",
      undefined,
      NEXT_READ,
    );
    expect(within(failed).getByText("Latest thread unavailable")).toBeTruthy();
    expect(failed.textContent).toContain(FAILED);
    expect(panel.textContent).toContain("First note.");
    expect(within(panel).queryByTestId("kanban-thread-loading")).toBe(null);

    t.world.fail = null;
    await waitFor(
      () =>
        expect(within(panel).queryByTestId("kanban-card-thread-error")).toBe(
          null,
        ),
      NEXT_READ,
    );
    expect(panel.textContent).toContain("Second.");
  }, 15_000);

  it("stops reading a card once it is closed, and a card opened next starts clean", async () => {
    const t = page();
    t.world.fail = FAILED;
    const panel = await t.open("Release name");
    await within(panel).findByTestId("kanban-card-thread-error");
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
    );
    const closedAt = t.reads();
    await pollsPass(2);
    expect(t.reads()).toBe(closedAt);

    t.world.fail = null;
    const icon = await t.open("Icon");
    await waitFor(() => expect(icon.textContent).toContain("Icon note."));
    expect(within(icon).queryByTestId("kanban-card-thread-error")).toBe(null);
    expect(t.reads()).toBe(closedAt);
  }, 15_000);

  it("reads a card on the board once while it is open, whatever else changes", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    await pollsPass(2);
    t.touchOther("Icon, again");
    // The board stays drawn behind the open card, hidden.
    await waitFor(
      () =>
        expect(
          screen.getByRole("button", {
            name: /^Open Icon, again/,
            hidden: true,
          }),
        ),
      NEXT_READ,
    );
    await pollsPass(1);
    expect(t.reads()).toBe(1);
  }, 15_000);
});

describe("a card open as it leaves the board", () => {
  it("is read again as it leaves, and shows what that read found", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    expect(t.reads()).toBe(1);

    t.world.off = archived("First note.", "Written before the archive.");
    t.leave();
    await keepOpen();
    await waitFor(() =>
      expect(panel.textContent).toContain("Written before the archive."),
    );
    expect(t.reads()).toBe(2);
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone archived it.",
    );

    // A quiet board reads nothing more.
    await pollsPass(2);
    expect(t.reads()).toBe(2);
  }, 15_000);

  it("says an archived card can still save a reply once its read finds it archived", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.off = { ...archived("First note."), questions: [question] };
    t.leave();
    await keepOpen();
    await waitFor(() => expect(panel.textContent).toContain("Which name?"));
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone archived it.It can still save a reply.",
    );
  }, 15_000);

  it("says both cases while no read of it has landed", async () => {
    const t = page();
    t.world.cards = t.world.cards.map((c) =>
      c.id === CARD ? { ...c, questions: [question] } : c,
    );
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("Which name?"));
    t.world.fail = FAILED;
    t.leave();
    await keepOpen();
    await within(panel).findByTestId("kanban-card-thread-error");
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone archived or deleted it.An archived card can still save a reply.A deleted card cannot. Your text stays here.",
    );
  }, 15_000);

  it("is read again on each later change to the board", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.off = archived("First note.");
    t.leave();
    await keepOpen();
    await waitFor(() => expect(t.reads()).toBe(2));

    t.world.off = archived("First note.", "Written after the archive.");
    t.touchOther("Icon, again");
    await waitFor(
      () => expect(panel.textContent).toContain("Written after the archive."),
      NEXT_READ,
    );
    expect(t.reads()).toBe(3);
    expect(screen.getByTestId("kanban-card-gone")).toBeTruthy();
  }, 15_000);

  it("says the card was deleted when its read finds no card", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.off = null;
    t.leave();
    await keepOpen();
    await waitFor(() =>
      expect(screen.getByTestId("kanban-card-gone").textContent).toContain(
        "Someone deleted it.",
      ),
    );
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone deleted it.",
    );
    expect(t.reads()).toBe(2);
    // What it held stays shown.
    expect(panel.textContent).toContain("First note.");
  }, 15_000);

  // Pins what the panel does today: a read with less of the thread is taken
  // as the card being deleted (`lostThread`), so the copy on screen stays,
  // and no later read replaces it while that entry is missing.
  it("keeps the copy on screen when a later read holds less of its thread", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.off = archived("First note.", "Second note.");
    t.leave();
    await keepOpen();
    await waitFor(() => expect(panel.textContent).toContain("Second note."));
    expect(t.reads()).toBe(2);

    // "Second note." is gone; "Third note." is a new entry, under its own id.
    const [first] = archived("First note.").comments;
    t.world.off = {
      ...archived(),
      comments: [
        first,
        { id: `${CARD}/c2`, author: "builder", body: "Third note." },
      ],
    };
    t.touchOther("Icon, again");
    await waitFor(() => expect(t.reads()).toBe(3), NEXT_READ);
    await pollsPass(1);
    expect(panel.textContent).toContain("Second note.");
    expect(panel.textContent).not.toContain("Third note.");
    expect(screen.getByTestId("kanban-card-gone").textContent).toContain(
      "Someone archived or deleted it.",
    );
    expect(within(panel).queryByTestId("kanban-card-thread-error")).toBe(null);
  }, 15_000);

  it("keeps its thread when the read fails, says so, and Try again reads it", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.fail = FAILED;
    t.leave();
    await keepOpen();
    const failed = await within(panel).findByTestId(
      "kanban-card-thread-error",
      undefined,
      NEXT_READ,
    );
    expect(within(failed).getByText("Latest thread unavailable")).toBeTruthy();
    expect(panel.textContent).toContain("First note.");

    t.world.fail = null;
    t.world.off = archived("First note.", "Written before the archive.");
    fireEvent.click(within(failed).getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(panel.textContent).toContain("Written before the archive."),
    );
    expect(within(panel).queryByTestId("kanban-card-thread-error")).toBe(null);
  }, 15_000);

  it("reads no more once the card is closed", async () => {
    const t = page();
    const panel = await t.open("Release name");
    await waitFor(() => expect(panel.textContent).toContain("First note."));
    t.world.off = archived("First note.");
    t.leave();
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    fireEvent.click(within(ask).getByRole("button", { name: "Close card" }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
    );
    const closedAt = t.reads();
    t.touchOther("Icon, again");
    await waitFor(
      () => expect(screen.getByRole("button", { name: /^Open Icon, again/ })),
      NEXT_READ,
    );
    await pollsPass(1);
    expect(t.reads()).toBe(closedAt);
  }, 15_000);
});
