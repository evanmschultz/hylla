// @vitest-environment jsdom

import type {
  AttachmentPlace,
  HyllaClient,
  KanbanFreeCard,
  SavedAttachment,
} from "@/lib/hylla";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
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

function panel(c: HyllaClient, onStale = vi.fn()) {
  render(
    <KanbanCardDetail
      card={boardCard()}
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
  it("is saved in the working folder's project and linked to the card, and the board is read again", async () => {
    const c = client();
    const onStale = panel(c);
    const section = screen.getByRole("region", { name: "Linked files (0)" });
    const [group] = within(section).getAllByTestId("add-files");
    await within(group).findByText("Saves to hylla/.hylla/attachments");
    // Nothing on a card waits on a decision any more.
    expect(within(group).queryByTestId("add-files-waits")).toBeNull();
    pickInto(group, "layout.png");
    await waitFor(() =>
      expect(c.cardAttach).toHaveBeenCalledWith(CARD, null, [
        saved("layout.png").path,
      ]),
    );
    expect(c.attachmentSave).toHaveBeenCalledWith(
      "/work/hylla/app",
      expect.any(File),
      "layout.png",
    );
    await waitFor(() => expect(onStale).toHaveBeenCalled());
  });
});

describe("a new file on an answer", () => {
  it("rides with the answer, can be left out before sending, and is gone from the box once sent", async () => {
    const c = client();
    panel(c);
    const form = screen.getByTestId("kanban-answer-form");
    const group = within(form).getByTestId("add-files");
    await within(group).findByText(/Saves to/);
    expect(within(group).queryByTestId("add-files-waits")).toBeNull();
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
    fireEvent.click(within(form).getByRole("button", { name: "Send answer" }));
    await waitFor(() =>
      expect(c.kanbanCardAnswer).toHaveBeenCalledWith(CARD, Q, "the second", [
        saved("b.png").path,
      ]),
    );
    // The card's own files were not touched by the answer's.
    expect(c.cardAttach).not.toHaveBeenCalled();
  });
});
