// @vitest-environment jsdom

import type { KanbanColumn } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BoardColumns, columnId } from "./BoardColumns";
import { desktop } from "./desktop.test-support";
import { WRITES_OFF } from "./WritesOff";

afterEach(() => {
  cleanup();
  clearMocks();
});

const COLUMNS: KanbanColumn[] = [
  { name: "waiting", label: "Waiting on you", position: 0 },
  { name: "running", label: "Running", position: 1 },
  { name: "done", label: null, position: 2, hidden: true },
];

function open(
  answers: Parameters<typeof desktop>[0] = {},
  columns = COLUMNS,
  writesOff: string | null = null,
) {
  const desk = desktop({
    hylla_board_column: (args) => {
      const request = (args as { request: Record<string, unknown> }).request;
      if (request.op === "add" && request.name === "taken")
        throw "column taken is already declared";
      return columns;
    },
    hylla_board_archived_lane: (args) => ({
      shown: (args as { request: { shown: boolean } }).request.shown,
    }),
    ...answers,
  });
  const onChanged = vi.fn();
  render(
    <BoardColumns
      client={desk.client}
      columns={columns}
      archivedShown={false}
      archivedCount={2}
      writesOff={writesOff}
      open
      onOpenChange={() => {}}
      returnFocus={() => null}
      onChanged={onChanged}
    />,
  );
  const dialog = screen.getByRole("dialog", { name: "Columns" });
  return { desk, onChanged, dialog };
}

/** The row of the column shown as `label`. */
function row(dialog: HTMLElement, label: string): HTMLElement {
  return within(dialog)
    .getByText(label, { selector: "[data-column-row-label]" })
    .closest("[data-column-row]") as HTMLElement;
}

describe("BoardColumns", () => {
  it("lists every column in order, hidden ones included and marked", () => {
    const { dialog } = open();
    const labels = [...dialog.querySelectorAll("[data-column-row-label]")].map(
      (e) => e.textContent,
    );
    expect(labels).toEqual(["Waiting on you", "Running", "Done"]);
    const shown = within(row(dialog, "Done")).getByRole("checkbox", {
      name: "Show Done",
    });
    expect(shown.getAttribute("aria-checked")).toBe("false");
    expect(
      within(row(dialog, "Running"))
        .getByRole("checkbox", { name: "Show Running" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("hides and shows a column, through the desktop", async () => {
    const { desk, onChanged, dialog } = open();
    fireEvent.click(
      within(row(dialog, "Running")).getByRole("checkbox", {
        name: "Show Running",
      }),
    );
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
      request: { op: "hide", name: "running", hidden: true },
    });
    fireEvent.click(
      within(row(dialog, "Done")).getByRole("checkbox", { name: "Show Done" }),
    );
    await waitFor(() =>
      expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
        request: { op: "hide", name: "done", hidden: false },
      }),
    );
  });

  // A finger aims at the name, not a 16 px box: the name is part of the target.
  it("tapping a column's name shows or hides it, like its box", async () => {
    const { desk, onChanged, dialog } = open();
    fireEvent.click(
      within(dialog).getByText("Running", {
        selector: "[data-column-row-label]",
      }),
    );
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
      request: { op: "hide", name: "running", hidden: true },
    });
  });

  it("tapping the Archived name shows the lane, like its box", async () => {
    const { desk, dialog } = open();
    fireEvent.click(
      within(dialog).getByText("Archived", {
        exact: false,
        selector: "[data-archived-label]",
      }),
    );
    await waitFor(() =>
      expect(desk.calls("hylla_board_archived_lane")).toEqual([
        { request: { shown: true } },
      ]),
    );
  });

  it("moves a column up or down with its own buttons, and says where the ends are", async () => {
    const { desk, dialog } = open();
    const up = within(row(dialog, "Waiting on you")).getByRole("button", {
      name: "Move Waiting on you up",
    });
    expect((up as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(
      within(row(dialog, "Running")).getByRole("button", {
        name: "Move Running down",
      }),
    );
    await waitFor(() =>
      expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
        request: { op: "reorder", names: ["waiting", "done", "running"] },
      }),
    );
  });

  it("renames a column", async () => {
    const { desk, dialog } = open();
    fireEvent.click(
      within(row(dialog, "Running")).getByRole("button", {
        name: "Rename Running",
      }),
    );
    const box = within(dialog).getByRole("textbox", { name: "New name" });
    fireEvent.change(box, { target: { value: "In flight" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save name" }));
    await waitFor(() =>
      expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
        request: { op: "rename", name: "running", label: "In flight" },
      }),
    );
  });

  it("adds a column by its name, and shows a refusal in the desktop's words", async () => {
    const { desk, dialog } = open();
    const box = within(dialog).getByRole("textbox", { name: "New column" });
    fireEvent.change(box, { target: { value: "Ideas & notes" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add column" }));
    await waitFor(() =>
      expect(desk.calls("hylla_board_column").slice(-1)[0]).toEqual({
        request: { op: "add", name: "ideas_notes", label: "Ideas & notes" },
      }),
    );
    fireEvent.change(box, { target: { value: "taken" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add column" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("already declared");
  });

  it("refuses a name with no letters or digits before asking the desktop", () => {
    const { desk, dialog } = open();
    const box = within(dialog).getByRole("textbox", { name: "New column" });
    fireEvent.change(box, { target: { value: "  ---  " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add column" }));
    expect(desk.calls("hylla_board_column")).toEqual([]);
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "letter or a digit",
    );
  });

  it("shows the Archived lane, saying how many cards it holds", async () => {
    const { desk, onChanged, dialog } = open();
    const lane = within(dialog).getByRole("checkbox", {
      name: "Show Archived (2 cards)",
    });
    fireEvent.click(lane);
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(desk.calls("hylla_board_archived_lane")).toEqual([
      { request: { shown: true } },
    ]);
  });

  it("switches sub-cards to their own cards and back, through the desktop, the name a target too", async () => {
    const { desk, onChanged, dialog } = open({
      hylla_board_sub_cards: (args) => ({
        separate: (args as { request: { separate: boolean } }).request.separate,
      }),
    });
    const box = within(dialog).getByRole("checkbox", {
      name: "Sub-cards as their own cards",
      description: "Off: a sub-card shows inside its parent.",
    });
    expect(box.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(box);
    await waitFor(() => expect(box.getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(within(dialog).getByText("Sub-cards as their own cards"));
    await waitFor(() =>
      expect(desk.calls("hylla_board_sub_cards")).toEqual([
        { request: { separate: true } },
        { request: { separate: false } },
      ]),
    );
    expect(onChanged).toHaveBeenCalledTimes(2);
  });

  // Showing the lane is saved on the desktop: with no way to reach it, the
  // box is off and names the line that says why, as Restore does.
  it("with changes off, the Archived box says why and sends nothing", async () => {
    const { desk, dialog } = open({}, COLUMNS, WRITES_OFF);
    const lane = within(dialog).getByRole("checkbox", {
      name: "Show Archived (2 cards)",
    });
    expect(lane.hasAttribute("disabled")).toBe(true);
    expect(lane.getAttribute("aria-describedby")).toBe(
      within(dialog).getByText(WRITES_OFF).id,
    );
    fireEvent.click(lane);
    fireEvent.click(
      within(dialog).getByText("Archived", {
        exact: false,
        selector: "[data-archived-label]",
      }),
    );
    // Long enough for a send to reach the desktop, were one made.
    await new Promise((r) => setTimeout(r, 50));
    expect(desk.calls("hylla_board_archived_lane")).toEqual([]);
  });

  // Every column change is saved on the desktop too: offline, each control is
  // off and names the line that says why, so nothing is pressed only to fail.
  // The modal hides the board behind it, so the line is said inside it, first.
  it("with changes off, the dialog says why at its top, every control points there, and nothing is sent", async () => {
    const { desk, dialog } = open({}, COLUMNS, WRITES_OFF);
    const said = within(dialog).getByText(WRITES_OFF);
    expect(said.id).not.toBe("");
    expect(said.hidden).toBe(false);
    // Before the list and the new-column box: read first, seen first.
    const list = within(dialog).getByRole("list", { name: "Board columns" });
    expect(
      said.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    const running = row(dialog, "Running");
    const controls = [
      within(running).getByRole("checkbox", { name: "Show Running" }),
      within(running).getByRole("button", { name: "Move Running up" }),
      within(running).getByRole("button", { name: "Move Running down" }),
      within(running).getByRole("button", { name: "Rename Running" }),
      within(dialog).getByRole("checkbox", { name: /^Show Archived/ }),
      within(dialog).getByRole("textbox", { name: "New column" }),
      within(dialog).getByRole("button", { name: "Add column" }),
    ];
    for (const c of controls) {
      expect(c.hasAttribute("disabled"), c.outerHTML).toBe(true);
      expect(c.getAttribute("aria-describedby"), c.outerHTML).toBe(said.id);
      fireEvent.click(c);
    }
    fireEvent.click(
      within(dialog).getByText("Running", {
        selector: "[data-column-row-label]",
      }),
    );
    expect(within(dialog).queryByRole("textbox", { name: "New name" })).toBe(
      null,
    );
    await new Promise((r) => setTimeout(r, 50));
    expect(desk.calls("hylla_board_column")).toEqual([]);
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("with changes on, says nothing about the connection and points nowhere", () => {
    const { dialog } = open();
    expect(within(dialog).queryByText(WRITES_OFF)).toBeNull();
    for (const c of within(dialog).getAllByRole("button", {
      name: /^(Move|Rename|Add)/,
    })) {
      expect(c.hasAttribute("aria-describedby"), c.outerHTML).toBe(false);
    }
  });

  it("says when no column is shown, and each can still be ticked back", () => {
    const { dialog } = open(
      {},
      COLUMNS.map((c) => ({ ...c, hidden: true })),
    );
    expect(within(dialog).getByText(/No column is shown/)).toBeTruthy();
    expect(
      within(row(dialog, "Running"))
        .getByRole("checkbox", { name: "Show Running" })
        .hasAttribute("disabled"),
    ).toBe(false);
  });

  it("says nothing of that while a column shows", () => {
    const { dialog } = open();
    expect(within(dialog).queryByText(/No column is shown/)).toBeNull();
  });
});

describe("columnId", () => {
  it("makes a plain id from the words", () => {
    expect(columnId("Ideas & notes")).toBe("ideas_notes");
    expect(columnId("  Code Review 2 ")).toBe("code_review_2");
    expect(columnId("Café")).toBe("cafe");
    expect(columnId("---")).toBe("");
  });
});
