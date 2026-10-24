// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { BoardArchiveSetting } from "./BoardArchiveSetting";

// The rows and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock, as its `hylla_board_archive_*` commands do.
// Installed before any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  clearMocks();
});

type Wire = {
  auto_archive_days: { days: number } | null;
  auto_archive_notice: { on: boolean } | null;
  auto_delete_days: { days: number | "never" } | null;
  size_notice: { cards: number | "off" } | null;
};

const SHIPPED: Wire = {
  auto_archive_days: { days: 7 },
  auto_archive_notice: { on: false },
  auto_delete_days: { days: 30 },
  size_notice: { cards: "off" },
};

/**
 * The desktop holding `start`. Its set command stores each row it is sent,
 * leaving the rest, or throws `refuse`'s words, storing nothing.
 */
function desk(start: Wire, refuse: string | null = null) {
  const stored = { current: { ...start } };
  const sent: unknown[] = [];
  const d = desktop({
    hylla_board_archive_get: () => stored.current,
    hylla_board_archive_set: ({ change }) => {
      sent.push(change);
      if (refuse !== null) throw refuse;
      const c = change as Partial<Wire>;
      stored.current = {
        auto_archive_days:
          c.auto_archive_days ?? stored.current.auto_archive_days,
        auto_archive_notice:
          c.auto_archive_notice ?? stored.current.auto_archive_notice,
        auto_delete_days: c.auto_delete_days ?? stored.current.auto_delete_days,
        size_notice: c.size_notice ?? stored.current.size_notice,
      };
      return stored.current;
    },
  });
  return { client: d.client, stored, sent };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<BoardArchiveSetting client={d.client} />);
  });
}

const DAYS = "Archive done cards after";
const NOTICE = "Notice when cards are archived";
const DELETE = "Delete archived cards after";
const SIZE = "Notice when the archive holds";

async function options(name: string) {
  fireEvent.keyDown(screen.getByRole("combobox", { name }), {
    key: "ArrowDown",
  });
  return within(await screen.findByRole("listbox")).getAllByRole("option");
}

async function pick(name: string, label: string) {
  const option = (await options(name)).find((o) => o.textContent === label);
  if (option === undefined) throw new Error(`${name} offers no ${label}`);
  await act(async () => {
    fireEvent.click(option);
  });
}

describe("board archive settings (DL-703 item 1)", () => {
  it("shows each stored row by its name", async () => {
    await mount(desk(SHIPPED));
    expect(screen.getByRole("combobox", { name: DAYS }).textContent).toBe(
      "7 days",
    );
    expect(
      screen.getByRole("switch", { name: NOTICE }).getAttribute("aria-checked"),
    ).toBe("false");
    expect(screen.getByRole("combobox", { name: DELETE }).textContent).toBe(
      "30 days",
    );
    expect(screen.getByRole("combobox", { name: SIZE }).textContent).toBe(
      "Off",
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("stores the one row picked and leaves the others", async () => {
    const d = desk(SHIPPED);
    await mount(d);
    expect((await options(DAYS)).map((o) => o.textContent)).toEqual([
      "1 day",
      "3 days",
      "7 days",
      "14 days",
      "30 days",
    ]);
    await act(async () => {
      fireEvent.keyDown(screen.getByRole("listbox"), { key: "Escape" });
    });
    await pick(DAYS, "1 day");
    expect(d.sent).toEqual([{ auto_archive_days: { days: 1 } }]);
    expect(d.stored.current).toEqual({
      ...SHIPPED,
      auto_archive_days: { days: 1 },
    });
    expect(screen.getByRole("combobox", { name: DAYS }).textContent).toBe(
      "1 day",
    );
  });

  it("offers never and off, and stores them as words", async () => {
    const d = desk(SHIPPED);
    await mount(d);
    await pick(DELETE, "Never");
    await pick(SIZE, "500 cards");
    expect(d.sent).toEqual([
      { auto_delete_days: { days: "never" } },
      { size_notice: { cards: 500 } },
    ]);
    expect(screen.getByRole("combobox", { name: DELETE }).textContent).toBe(
      "Never",
    );
    expect(screen.getByRole("combobox", { name: SIZE }).textContent).toBe(
      "500 cards",
    );
  });

  it("turns the notice on from the keyboard", async () => {
    const d = desk(SHIPPED);
    await mount(d);
    const notice = screen.getByRole("switch", { name: NOTICE });
    notice.focus();
    expect(document.activeElement).toBe(notice);
    await act(async () => {
      fireEvent.click(notice);
    });
    expect(d.sent).toEqual([{ auto_archive_notice: { on: true } }]);
    expect(
      screen.getByRole("switch", { name: NOTICE }).getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("keeps a value set elsewhere in its list", async () => {
    await mount(
      desk({
        ...SHIPPED,
        auto_archive_days: { days: 5 },
        size_notice: { cards: 42 },
      }),
    );
    expect((await options(DAYS)).map((o) => o.textContent)).toContain("5 days");
    await act(async () => {
      fireEvent.keyDown(screen.getByRole("listbox"), { key: "Escape" });
    });
    expect((await options(SIZE)).map((o) => o.textContent)).toContain(
      "42 cards",
    );
  });

  it("says plainly which row is not set", async () => {
    await mount(desk({ ...SHIPPED, auto_delete_days: null }));
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      `${DELETE} is not set, so archived cards cannot be cleaned up. Pick one.`,
    );
  });

  it("a refused save is said, never dropped", async () => {
    const d = desk(
      SHIPPED,
      "`board.done.auto_archive_days` refused: days is 0",
    );
    await mount(d);
    await pick(DAYS, "3 days");
    expect(screen.getByRole("alert").textContent).toBe(
      "Not saved. `board.done.auto_archive_days` refused: days is 0",
    );
    expect(d.stored.current).toEqual(SHIPPED);
    expect(screen.getByRole("combobox", { name: DAYS }).textContent).toBe(
      "7 days",
    );
  });
});
