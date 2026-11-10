// @vitest-environment jsdom
import { desktop } from "@/features/kanban/desktop.test-support";
import type {
  BoardDeliverySettings,
  HyllaClient,
  KanbanColumn,
} from "@/lib/hylla";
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

type DeliveryClient = Pick<
  HyllaClient,
  "boardDeliverySettingsGet" | "boardDeliverySettingsSet" | "boardColumns"
>;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (cause: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

/** The desktop's declared columns, as `boardColumns` answers: no card order. */
function declared(columns: KanbanColumn[]): KanbanColumn[] {
  return columns.map((column) => ({ ...column, order: [] }));
}

function expectControlsDisabled(disabled: boolean) {
  for (const group of screen.getAllByRole("group")) {
    expect((group as HTMLFieldSetElement).disabled).toBe(disabled);
  }
  for (const checkbox of screen.getAllByRole("checkbox")) {
    expect(checkbox.matches(":disabled")).toBe(disabled);
  }
}

function checked(name: string) {
  return (screen.getByRole("checkbox", { name }) as HTMLInputElement).checked;
}

it("reads the columns alone and never the whole board", async () => {
  const d = desktop({
    hylla_board_delivery_settings_get: () => ({
      skip_states: [],
      skip_columns: ["done"],
    }),
    // Answered so that a whole-board read would succeed and be counted,
    // never refused into an alert that hides it.
    hylla_kanban_board: () => ({
      columns: [{ name: "done", label: "Finished", position: 0 }],
      runs: [],
      cards: [],
      free_cards: [],
    }),
    hylla_board_columns: () =>
      declared([{ name: "done", label: "Finished", position: 0 }]),
  });
  await act(async () => {
    render(<BoardDeliverySetting client={d.client} />);
  });
  expect(checked("Finished")).toBe(true);
  expect(d.calls("hylla_board_columns")).toHaveLength(1);
  expect(d.calls("hylla_kanban_board")).toHaveLength(0);
  expect(d.calls("hylla_kanban_board_since")).toHaveLength(0);
});

it("lets a person declare an absent policy without an implicit fallback", async () => {
  let stored: unknown = null;
  const d = desktop({
    hylla_board_delivery_settings_get: () => null,
    hylla_board_columns: () => [],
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

it("reads persisted exclusions after unmount and reopening", async () => {
  let stored = { skip_states: ["archived"], skip_columns: [] as string[] };
  const d = desktop({
    hylla_board_delivery_settings_get: () => stored,
    hylla_board_columns: () => [],
    hylla_board_delivery_settings_set: ({ settings }) => {
      stored = settings as typeof stored;
      return stored;
    },
  });
  let view: ReturnType<typeof render>;
  await act(async () => {
    view = render(<BoardDeliverySetting client={d.client} />);
  });
  fireEvent.click(screen.getByRole("checkbox", { name: "Active" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  view!.unmount();
  await act(async () => {
    render(<BoardDeliverySetting client={d.client} />);
  });
  expect(
    (screen.getByRole("checkbox", { name: "Active" }) as HTMLInputElement)
      .checked,
  ).toBe(true);
  expect(
    (screen.getByRole("checkbox", { name: "Archived" }) as HTMLInputElement)
      .checked,
  ).toBe(true);
});

it("does not claim a rejected reply means the write did not happen", async () => {
  let stored = { skip_states: ["archived"], skip_columns: [] as string[] };
  const d = desktop({
    hylla_board_delivery_settings_get: () => stored,
    hylla_board_columns: () => [],
    hylla_board_delivery_settings_set: ({ settings }) => {
      stored = settings as typeof stored;
      throw "Reply lost after write";
    },
  });
  await act(async () => {
    render(<BoardDeliverySetting client={d.client} />);
  });
  fireEvent.click(screen.getByRole("checkbox", { name: "Active" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  expect(stored.skip_states).toContain("active");
  expect(screen.getByRole("alert").textContent).not.toContain("Not saved");
  expect(screen.getByRole("alert").textContent).toContain("Could not confirm");
});

it("saves declared column ids and reports a refusal without claiming saved", async () => {
  let stored = { skip_states: ["archived"], skip_columns: [] as string[] };
  let refuse = false;
  const d = desktop({
    hylla_board_delivery_settings_get: () => stored,
    hylla_board_columns: () =>
      declared([{ name: "done", label: "Finished", position: 0 }]),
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

it("keeps deferred reads unchecked and disabled until a policy is explicitly declared", async () => {
  const settings = deferred<BoardDeliverySettings | null>();
  const columns = deferred<KanbanColumn[]>();
  const client: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(() => settings.promise),
    boardColumns: vi.fn(() => columns.promise),
    boardDeliverySettingsSet: vi.fn(
      async (value: BoardDeliverySettings) => value,
    ),
  };
  render(<BoardDeliverySetting client={client} />);

  expect(screen.getByRole("status").textContent).toBe(
    "Loading delivery settings…",
  );
  expect(screen.queryByText("Delivery settings saved.")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Declare a delivery policy" }),
  ).toBeNull();
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expectControlsDisabled(true);
  expect(screen.getAllByRole("checkbox")).toHaveLength(3);
  for (const name of ["Active", "Archived", "Waiting for an answer"]) {
    expect(checked(name)).toBe(false);
  }

  await act(async () => {
    settings.resolve(null);
  });
  expect(screen.getByRole("status").textContent).toBe(
    "Loading delivery settings…",
  );
  expect(
    screen.queryByRole("button", { name: "Declare a delivery policy" }),
  ).toBeNull();
  await act(async () => {
    columns.resolve(
      declared([
        { name: "done", label: "Finished", position: 0 },
        { name: "ready", position: 1 },
      ]),
    );
  });
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("alert").textContent).toContain("not declared");
  expect(checked("Finished")).toBe(false);
  expect(checked("ready")).toBe(false);
  expectControlsDisabled(true);
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expect(client.boardDeliverySettingsSet).not.toHaveBeenCalled();

  fireEvent.click(
    screen.getByRole("button", { name: "Declare a delivery policy" }),
  );
  expectControlsDisabled(false);
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(false);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("status")).toBeNull();
  for (const input of screen.getAllByRole("checkbox")) {
    expect((input as HTMLInputElement).checked).toBe(false);
  }
  expect(client.boardDeliverySettingsSet).not.toHaveBeenCalled();
});

it("locks controls while saving and clears a rejected reply when retrying", async () => {
  const first = deferred<BoardDeliverySettings>();
  const retry = deferred<BoardDeliverySettings>();
  const policy: BoardDeliverySettings = {
    skip_states: ["archived"],
    skip_columns: ["done"],
  };
  const save = vi
    .fn<DeliveryClient["boardDeliverySettingsSet"]>()
    .mockReturnValueOnce(first.promise)
    .mockReturnValueOnce(retry.promise);
  const client: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(async () => policy),
    boardColumns: vi.fn(async () =>
      declared([{ name: "done", label: "Finished", position: 0 }]),
    ),
    boardDeliverySettingsSet: save,
  };
  await act(async () => {
    render(<BoardDeliverySetting client={client} />);
  });
  fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  expect(
    (
      screen.getByRole("button", {
        name: "Saving…",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  expect(screen.queryByRole("button", { name: "Save delivery" })).toBeNull();
  expectControlsDisabled(true);
  expect(screen.queryByRole("status")).toBeNull();
  expect(save).toHaveBeenNthCalledWith(1, policy);

  await act(async () => {
    first.reject(new Error("Reply lost after write"));
  });
  expect(screen.getByRole("alert").textContent).toContain(
    "Could not confirm the save.",
  );
  expect(screen.getByRole("alert").textContent).toContain(
    "Reply lost after write",
  );
  expect(screen.queryByRole("status")).toBeNull();
  expectControlsDisabled(false);
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(false);

  fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  expect(screen.queryByRole("alert")).toBeNull();
  expect(
    (
      screen.getByRole("button", {
        name: "Saving…",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  expectControlsDisabled(true);
  expect(save).toHaveBeenNthCalledWith(2, policy);
  await act(async () => {
    retry.resolve(policy);
  });
  expect(screen.getByRole("status").textContent).toBe(
    "Delivery settings saved.",
  );
  expect(screen.queryByRole("alert")).toBeNull();
  expectControlsDisabled(false);
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(false);
});

it("removes only the selected state and column and persists their peers", async () => {
  let stored: BoardDeliverySettings = {
    skip_states: ["active", "archived"],
    skip_columns: ["done", "ready"],
  };
  const save = vi.fn<DeliveryClient["boardDeliverySettingsSet"]>(
    async (value: BoardDeliverySettings) => {
      stored = value;
      return stored;
    },
  );
  const client: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(async () => stored),
    boardColumns: vi.fn(async () =>
      declared([
        { name: "done", label: "Finished", position: 0 },
        { name: "ready", label: "Ready to start", position: 1 },
      ]),
    ),
    boardDeliverySettingsSet: save,
  };
  await act(async () => {
    render(<BoardDeliverySetting client={client} />);
  });
  for (const name of ["Active", "Archived", "Finished", "Ready to start"]) {
    expect(checked(name)).toBe(true);
  }
  expect(checked("Waiting for an answer")).toBe(false);
  fireEvent.click(screen.getByRole("checkbox", { name: "Active" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Finished" }));
  expect(checked("Active")).toBe(false);
  expect(checked("Archived")).toBe(true);
  expect(checked("Finished")).toBe(false);
  expect(checked("Ready to start")).toBe(true);
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save delivery" }));
  });
  expect(stored).toEqual({
    skip_states: ["archived"],
    skip_columns: ["ready"],
  });
  expect(save).toHaveBeenCalledExactlyOnceWith({
    skip_states: ["archived"],
    skip_columns: ["ready"],
  });
  expect(checked("Active")).toBe(false);
  expect(checked("Archived")).toBe(true);
  expect(checked("Finished")).toBe(false);
  expect(checked("Ready to start")).toBe(true);
});

it.each([
  "success",
  "rejection",
] as const)("ignores stale client A %s after client B has loaded", async (outcome) => {
  const settingsA = deferred<BoardDeliverySettings | null>();
  const boardA = deferred<KanbanColumn[]>();
  const settingsB = deferred<BoardDeliverySettings | null>();
  const boardB = deferred<KanbanColumn[]>();
  const clientA: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(() => settingsA.promise),
    boardColumns: vi.fn(() => boardA.promise),
    boardDeliverySettingsSet: vi.fn(
      async (value: BoardDeliverySettings) => value,
    ),
  };
  const clientB: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(() => settingsB.promise),
    boardColumns: vi.fn(() => boardB.promise),
    boardDeliverySettingsSet: vi.fn(
      async (value: BoardDeliverySettings) => value,
    ),
  };
  const view = render(<BoardDeliverySetting client={clientA} />);
  expect(clientA.boardDeliverySettingsGet).toHaveBeenCalledTimes(1);
  expect(clientA.boardColumns).toHaveBeenCalledTimes(1);
  view.rerender(<BoardDeliverySetting client={clientB} />);
  expect(clientB.boardDeliverySettingsGet).toHaveBeenCalledTimes(1);
  expect(clientB.boardColumns).toHaveBeenCalledTimes(1);
  await act(async () => {
    settingsB.resolve({ skip_states: ["waiting"], skip_columns: ["new"] });
    boardB.resolve(
      declared([{ name: "new", label: "Current column", position: 0 }]),
    );
  });
  expect(checked("Waiting for an answer")).toBe(true);
  expect(checked("Archived")).toBe(false);
  expect(checked("Current column")).toBe(true);
  expect(screen.queryByRole("status")).toBeNull();
  await act(async () => {
    if (outcome === "success") {
      settingsA.resolve({ skip_states: ["archived"], skip_columns: ["old"] });
    } else {
      settingsA.reject(new Error("Stale client read failed"));
    }
    boardA.resolve(
      declared([{ name: "old", label: "Stale column", position: 0 }]),
    );
  });
  expect(checked("Waiting for an answer")).toBe(true);
  expect(checked("Archived")).toBe(false);
  expect(checked("Current column")).toBe(true);
  expect(screen.queryByRole("checkbox", { name: "Stale column" })).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("status")).toBeNull();
});

it.each([
  "settings",
  "board",
] as const)("ends loading and shows an alert when the initial %s read rejects", async (source) => {
  const settings = deferred<BoardDeliverySettings | null>();
  const columns = deferred<KanbanColumn[]>();
  const client: DeliveryClient = {
    boardDeliverySettingsGet: vi.fn(() => settings.promise),
    boardColumns: vi.fn(() => columns.promise),
    boardDeliverySettingsSet: vi.fn(
      async (value: BoardDeliverySettings) => value,
    ),
  };
  render(<BoardDeliverySetting client={client} />);
  expect(screen.getByRole("status").textContent).toBe(
    "Loading delivery settings…",
  );
  await act(async () => {
    if (source === "settings") {
      settings.reject(new Error("Settings unavailable"));
      columns.resolve(declared([{ name: "done", position: 0 }]));
    } else {
      settings.resolve(null);
      columns.reject("Board unavailable");
    }
  });
  expect(screen.getByRole("alert").textContent).toBe(
    source === "settings" ? "Settings unavailable" : "Board unavailable",
  );
  expect(screen.getByRole("alert").getAttribute("data-tone")).toBe("error");
  expect(screen.queryByRole("status")).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Declare a delivery policy" }),
  ).toBeNull();
  expect(
    screen.queryByText("Board delivery is not declared.", { exact: false }),
  ).toBeNull();
  expect(
    (screen.getByRole("button", { name: "Save delivery" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expectControlsDisabled(true);
  expect(client.boardDeliverySettingsSet).not.toHaveBeenCalled();
});
