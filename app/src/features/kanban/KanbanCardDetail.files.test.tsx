// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  type KanbanFreeCard,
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
import { KanbanCardDetail } from "./KanbanCardDetail";

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const CARD = "hylla.work@main/card/shots";
const Q = "hylla.work@main/question/which";

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Screenshots",
    column: "waiting_on_human",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: Q,
        author: "orchestrator",
        title: null,
        body: "Which layout?",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  };
}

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
    cardAttach: vi.fn(async () => []),
    kanbanCardComment: vi.fn(async () => ({
      node_id: "hylla.work@main/comment/c",
      card_id: CARD,
      attached: 1,
    })),
    kanbanCardAnswer: vi.fn(async () => ({
      answer_id: "hylla.work@main/answer/a",
      run_id: null,
      step_key: null,
      run_status: null,
    })),
    kanbanCardDelete: vi.fn(),
  } as unknown as HyllaClient;
}

function pickInto(group: HTMLElement, name: string): void {
  const input = within(group).getByTestId(
    "add-files-input",
  ) as HTMLInputElement;
  Object.defineProperty(input, "files", {
    value: [new File(["png"], name, { type: "image/png" })],
    configurable: true,
  });
  fireEvent.change(input);
}

/** Whom the board says the reader's writes go to unless picked otherwise. */
const DEFAULT_TO = ["lead"];

function panel(c: HyllaClient, onStale = vi.fn()) {
  render(
    <KanbanCardDetail
      card={boardCard()}
      person="developer"
      recipientsDefault={DEFAULT_TO}
      client={c}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onStale={onStale}
    />,
  );
  return onStale;
}

describe("a new file on a card", () => {
  it("goes with a comment, saved in the working folder's project, and the board is read again", async () => {
    const c = client();
    const onAnswered = vi.fn();
    render(
      <KanbanCardDetail
        card={boardCard()}
        person="developer"
        recipientsDefault={DEFAULT_TO}
        client={c}
        onAnswered={onAnswered}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    // No file hangs on the card with no words: the card's "+" is its pinned
    // box's, beside Send, and says where files go with the button.
    expect(screen.queryByRole("region", { name: /^Linked files/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    const group = within(form).getByTestId("add-files");
    const place = await within(group).findByText(
      "Saves to hylla/.hylla/attachments",
    );
    expect(
      within(group)
        .getByRole("button", { name: "Add file" })
        .getAttribute("aria-describedby")
        ?.split(" "),
    ).toContain(place.id);
    pickInto(group, "layout.png");
    await within(form).findByText("layout.png");
    expect(c.attachmentSave).toHaveBeenCalledWith(
      "/work/hylla/app",
      expect.any(File),
      "layout.png",
    );
    const send = within(form).getByRole("button", { name: "Send comment" });
    expect(send.hasAttribute("disabled")).toBe(true);

    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "The layout I mean" },
    });
    fireEvent.click(send);
    await waitFor(() =>
      expect(c.kanbanCardComment).toHaveBeenCalledWith(
        CARD,
        expect.stringMatching(/^[0-9a-f-]{36}$/),
        "The layout I mean",
        DEFAULT_TO,
        [saved("layout.png").path],
      ),
    );
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Comment saved.",
    );
    // Sent: the box is empty and its files are gone from it.
    expect(
      (within(form).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe("");
    expect(within(form).queryByText("layout.png")).toBeNull();
    expect(c.cardAttach).not.toHaveBeenCalled();
  });

  it("keeps the text and files when the comment is refused, and sends again under the same key", async () => {
    const c = client();
    const refused = new HyllaClientError(
      "http",
      "Hylla will not attach this file.",
      {
        status: 409,
        body: { error: "Hylla will not attach this file.", detail: "File: x" },
      },
    );
    (c.kanbanCardComment as ReturnType<typeof vi.fn>)
      .mockRejectedValueOnce(refused)
      .mockResolvedValueOnce({ node_id: "n", card_id: CARD, attached: 0 });
    panel(c);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Try this" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    const alert = await within(form).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Comment not saved");
    expect(alert.textContent).toContain("Hylla will not attach this file.");
    expect(alert.textContent).toContain("Your text is kept.");
    expect(
      (within(form).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe("Try this");

    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(c.kanbanCardComment).toHaveBeenCalledTimes(2));
    const keys = (
      c.kanbanCardComment as ReturnType<typeof vi.fn>
    ).mock.calls.map((call) => call[1]);
    expect(keys[0]).toBe(keys[1]);
  });
});

describe("a new file on a reply", () => {
  it("rides with the reply, can be left out before sending, and is gone from the box once sent", async () => {
    const c = client();
    panel(c);
    const form = screen.getByTestId("kanban-answer-form");
    const group = within(form).getByTestId("add-files");
    await within(group).findByText(/Saves to/);
    pickInto(group, "a.png");
    await within(form).findByText("a.png");
    pickInto(group, "b.png");
    await within(form).findByText("b.png");
    fireEvent.click(
      within(form).getByRole("button", { name: "Do not send a.png" }),
    );
    expect(within(form).queryByText("a.png")).toBeNull();

    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "the second" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    await waitFor(() =>
      expect(c.kanbanCardAnswer).toHaveBeenCalledWith(
        CARD,
        Q,
        "the second",
        // Whoever asked, then the default recipients.
        ["orchestrator", ...DEFAULT_TO],
        [saved("b.png").path],
      ),
    );
    // The card's own files were not touched by the reply's.
    expect(c.cardAttach).not.toHaveBeenCalled();
  });
});
