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
import { BoardSessionsSetting } from "./BoardSessionsSetting";

// The row and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock, as its `hylla_board_sessions_*` commands do.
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

/**
 * The desktop holding `start` days as its window. Its set command stores what
 * it is sent, or throws `refuse`'s words, storing nothing.
 */
function desk(start: number | null, refuse: string | null = null) {
  const stored = { current: start };
  const d = desktop({
    hylla_board_sessions_get: () =>
      stored.current === null ? null : { shown_days: stored.current },
    hylla_board_sessions_set: ({ sessions }) => {
      if (refuse !== null) throw refuse;
      stored.current = (sessions as { shown_days: number }).shown_days;
      return { shown_days: stored.current };
    },
  });
  return { client: d.client, stored };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<BoardSessionsSetting client={d.client} />);
  });
}

const NAME = "Sessions listed for";

async function open() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: NAME }), {
    key: "ArrowDown",
  });
  return within(await screen.findByRole("listbox")).getAllByRole("option");
}

describe("sessions listed for (card 28e9f4e5 item 1)", () => {
  it("shows the stored window and stores the one picked", async () => {
    const d = desk(7);
    await mount(d);
    expect(screen.getByRole("combobox", { name: NAME }).textContent).toBe(
      "7 days",
    );
    const options = await open();
    expect(options.map((o) => o.textContent)).toEqual([
      "1 day",
      "3 days",
      "7 days",
      "14 days",
      "30 days",
      "90 days",
    ]);
    await act(async () => {
      fireEvent.click(options[0]);
    });
    expect(d.stored.current).toBe(1);
    expect(screen.getByRole("combobox", { name: NAME }).textContent).toBe(
      "1 day",
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps a window set elsewhere in the list", async () => {
    await mount(desk(5));
    expect((await open()).map((o) => o.textContent)).toContain("5 days");
  });

  it("says plainly when none is set", async () => {
    await mount(desk(null));
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "Not set, so the To list cannot show sessions. Pick one.",
    );
  });

  it("a refused save is said, never dropped", async () => {
    const d = desk(7, "board names refused: `shown_days` is 0");
    await mount(d);
    const options = await open();
    await act(async () => {
      fireEvent.click(options[1]);
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "Not saved. board names refused: `shown_days` is 0",
    );
    expect(d.stored.current).toBe(7);
  });
});
