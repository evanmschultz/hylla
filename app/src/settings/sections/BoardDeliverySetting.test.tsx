// @vitest-environment jsdom
import { desktop } from "@/features/kanban/desktop.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, expect, it, vi } from "vitest";
import { BoardDeliverySetting } from "./BoardDeliverySetting";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});
afterEach(() => {
  cleanup();
  clearMocks();
});

it("lets a person declare an absent policy without an implicit fallback", async () => {
  let stored: unknown = null;
  const d = desktop({
    hylla_board_delivery_settings_get: () => null,
    hylla_kanban_board: () => ({ columns: [], cards: [] }),
    hylla_board_delivery_settings_set: ({ settings }) => {
      stored = settings;
      return settings;
    },
  });
  await act(async () => {
    render(<BoardDeliverySetting client={d.client} />);
  });
  expect(screen.getByRole("alert").textContent).toContain("not declared");
  expect(stored).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Declare a delivery policy" }),
  );
  fireEvent.click(screen.getByRole("checkbox", { name: "Archived" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  expect(stored).toEqual({ skip_states: ["archived"], skip_columns: [] });
});

it("saves declared column ids and reports a refusal without claiming saved", async () => {
  let stored = { skip_states: ["archived"], skip_columns: [] as string[] };
  let refuse = false;
  const d = desktop({
    hylla_board_delivery_settings_get: () => stored,
    hylla_kanban_board: () => ({
      columns: [{ name: "done", label: "Finished" }],
      cards: [],
    }),
    hylla_board_delivery_settings_set: ({ settings }) => {
      if (refuse) throw "Storage is read-only";
      stored = settings as typeof stored;
      return stored;
    },
  });
  await act(async () => {
    render(<BoardDeliverySetting client={d.client} />);
  });
  expect(
    (screen.getByRole("checkbox", { name: "Archived" }) as HTMLInputElement)
      .checked,
  ).toBe(true);
  fireEvent.click(screen.getByRole("checkbox", { name: "Finished" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  expect(stored.skip_columns).toEqual(["done"]);
  expect(screen.getByRole("status").textContent).toContain("saved");
  refuse = true;
  fireEvent.click(screen.getByRole("checkbox", { name: "Active" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  expect(screen.getByRole("alert").textContent).toContain(
    "Storage is read-only",
  );
  expect(stored.skip_states).toEqual(["archived"]);
  expect(screen.queryByRole("status")).toBeNull();
});
