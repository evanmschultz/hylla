// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanColumn } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import { NewCardPanel } from "./NewCard";

// The panel, its file picker and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock. Its attachment commands are
// the shared fake the real-app tier checks against a real desktop.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const COLUMNS: KanbanColumn[] = [
  { name: "done", label: "Done", position: 30 },
  { name: "todo", label: "To do", position: 10 },
];

const FOLDER = "/work/hylla/.hylla/attachments";

/**
 * The desktop: a git project at /work/hylla whose files go in its own
 * `.hylla/attachments`, making cards with `create`.
 */
function desk(
  create: Answer = () => ({
    node_id: "hylla.work@main/card/new",
    card_id: "hylla.work@main/card/new",
    attached: 1,
  }),
) {
  const d = desktop({ hylla_card_create: create });
  answerAttachments(new FakeAttachments("/work/hylla", true));
  return d;
}

function open(c: HyllaClient) {
  const onCreated = vi.fn();
  const onClose = vi.fn();
  render(
    <NewCardPanel
      client={c}
      columns={COLUMNS}
      onClose={onClose}
      onCreated={onCreated}
    />,
  );
  const form = screen.getByTestId("kanban-new-card-form");
  return { form, onCreated, onClose };
}

describe("a new card", () => {
  it("is made in the first column with its title, Details and the files added in the composer", async () => {
    const d = desk();
    const { form, onCreated } = open(d.client);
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
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: {
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
            title: "Fix the login",
            body: "It fails on the phone.",
            column: "todo",
            attachments: [`${FOLDER}/shot.png`],
          },
        },
      ]),
    );
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "Fix the login",
        "hylla.work@main/card/new",
      ),
    );
  });

  it("keeps what was typed when it is refused, and says why", async () => {
    const d = desk(() => {
      throw { error: "That column is not on this board. Pick another." };
    });
    const { form, onCreated } = open(d.client);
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

  it("goes back to the board on Back and on Escape", () => {
    const { onClose } = open(desk().client);
    fireEvent.click(screen.getByTestId("kanban-new-card-back"));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(screen.getByLabelText("Title"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
