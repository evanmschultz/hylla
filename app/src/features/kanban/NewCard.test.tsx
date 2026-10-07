// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  type KanbanColumn,
  type SavedAttachment,
} from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NewCardPanel } from "./NewCard";

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const COLUMNS: KanbanColumn[] = [
  { name: "done", label: "Done", position: 30 },
  { name: "todo", label: "To do", position: 10 },
];

const PLACE: AttachmentPlace = {
  project: "/work/hylla",
  in_repo: true,
  folder: "/work/hylla/.hylla/attachments",
  chosen: false,
};

function saved(name: string): SavedAttachment {
  return {
    path: `${PLACE.folder}/${name}`,
    file_name: name,
    size: 3,
    sha256: "d".repeat(64),
    media_type: "image/png",
  };
}

function client(): HyllaClient {
  return {
    attachmentPlace: vi.fn(async () => PLACE),
    attachmentSave: vi.fn(async (_d: string, _b: Blob, name: string) =>
      saved(name),
    ),
    kanbanCardCreate: vi.fn(async () => ({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 1,
    })),
  } as unknown as HyllaClient;
}

/** Whom the board says a new card goes to unless picked otherwise. */
const DEFAULT_TO = ["lead", "reviewer"];

function open(c: HyllaClient, defaults: readonly string[] = DEFAULT_TO) {
  const onCreated = vi.fn();
  const onClose = vi.fn();
  render(
    <NewCardPanel
      client={c}
      columns={COLUMNS}
      person="developer"
      recipientsDefault={defaults}
      onClose={onClose}
      onCreated={onCreated}
    />,
  );
  const form = screen.getByTestId("kanban-new-card-form");
  return { form, onCreated, onClose };
}

describe("a new card", () => {
  it("is made in the first column with its title, Details and the files added in the composer", async () => {
    const c = client();
    const { form, onCreated } = open(c);
    // The title is where the person starts.
    expect(document.activeElement).toBe(within(form).getByLabelText("Title"));
    expect(
      within(screen.getByTestId("kanban-new-card-column")).getByText("To do"),
    ).toBeTruthy();
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("disabled")).toBe(true);

    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "  Fix the login  " },
    });
    fireEvent.change(within(form).getByLabelText("Details"), {
      target: { value: "It fails on the phone." },
    });
    const group = within(form).getByTestId("add-files");
    await within(group).findByText("Saves to hylla/.hylla/attachments");
    const input = within(group).getByTestId(
      "add-files-input",
    ) as HTMLInputElement;
    Object.defineProperty(input, "files", {
      value: [new File(["png"], "shot.png", { type: "image/png" })],
      configurable: true,
    });
    fireEvent.change(input);
    await within(form).findByText("shot.png");

    fireEvent.click(create);
    await waitFor(() =>
      expect(c.kanbanCardCreate).toHaveBeenCalledWith({
        key: expect.stringMatching(/^[0-9a-f-]{36}$/),
        title: "Fix the login",
        body: "It fails on the phone.",
        column: "todo",
        to: DEFAULT_TO,
        attachments: [saved("shot.png").path],
      }),
    );
    expect(onCreated).toHaveBeenCalledWith(
      "Fix the login",
      "hylla.work@main/card/new",
    );
  });

  it("keeps what was typed when it is refused, and says why", async () => {
    const c = client();
    (c.kanbanCardCreate as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
      new HyllaClientError(
        "http",
        "That column is not on this board. Pick another.",
        {
          status: 400,
          body: { error: "That column is not on this board. Pick another." },
        },
      ),
    );
    const { form, onCreated } = open(c);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    const alert = await within(form).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Card not saved");
    expect(alert.textContent).toContain(
      "That column is not on this board. Pick another.",
    );
    expect(onCreated).not.toHaveBeenCalled();
    expect(
      (within(form).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Plan");
  });

  it("starts addressed to the default recipients, each a chip with its own named ×", () => {
    const { form } = open(client(), ["lead", "developer", "reviewer"]);
    const to = within(form).getByRole("group", { name: "To" });
    // The person is never offered: nobody sends to themself.
    expect(
      within(to)
        .getAllByRole("button", { name: /^Remove / })
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Remove lead", "Remove reviewer"]);
    // The row sits above the box it addresses.
    const box = within(form).getByLabelText("Details");
    expect(
      to.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("holds Create back while it goes to no one, and says to pick someone", async () => {
    const c = client();
    const { form } = open(c);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("disabled")).toBe(false);
    for (const name of DEFAULT_TO) {
      fireEvent.click(
        within(form).getByRole("button", { name: `Remove ${name}` }),
      );
    }
    expect(create.hasAttribute("disabled")).toBe(true);
    expect(within(form).getByTestId("composer-to-none").textContent).toBe(
      "Pick who gets this.",
    );
    fireEvent.keyDown(within(form).getByLabelText("Details"), {
      key: "Enter",
      ctrlKey: true,
    });
    expect(c.kanbanCardCreate).not.toHaveBeenCalled();

    // Add puts one back, from the names offered, and only that one.
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    const offered = within(menu).getAllByRole("menuitemcheckbox");
    expect(offered.map((o) => o.textContent)).toEqual(DEFAULT_TO);
    expect(offered.map((o) => o.getAttribute("aria-checked"))).toEqual([
      "false",
      "false",
    ]);
    fireEvent.click(
      within(menu).getByRole("menuitemcheckbox", { name: "reviewer" }),
    );
    fireEvent.click(create);
    await waitFor(() =>
      expect(c.kanbanCardCreate).toHaveBeenCalledWith(
        expect.objectContaining({ to: ["reviewer"] }),
      ),
    );
  });

  it("goes back to the board on Back and on Escape", () => {
    const { onClose } = open(client());
    fireEvent.click(screen.getByTestId("kanban-new-card-back"));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(screen.getByLabelText("Title"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
