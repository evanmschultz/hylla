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
  act,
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

function panel(c: HyllaClient, onStale = vi.fn()) {
  render(
    <KanbanCardDetail
      card={boardCard()}
      client={c}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onStale={onStale}
    />,
  );
  return onStale;
}

// Which project a card's files go to waits on the developer's ruling, so
// both Add file controls on a card say so and add nothing.
const WAITS = "Adding files to cards waits on a decision.";

describe("a new file on a card", () => {
  it("waits on a decision: the control says so, and nothing is saved or linked", async () => {
    const c = client();
    panel(c);
    const section = screen.getByRole("region", { name: "Linked files (0)" });
    const [group] = within(section).getAllByTestId("add-files");
    expect(within(group).getByTestId("add-files-waits").textContent).toBe(
      WAITS,
    );
    const button = within(group).getByRole("button", { name: "Add file" });
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(within(group).queryByTestId("add-files-input")).toBeNull();
    await act(async () => {});
    expect(c.attachmentPlace).not.toHaveBeenCalled();
    expect(c.attachmentSave).not.toHaveBeenCalled();
    expect(c.cardAttach).not.toHaveBeenCalled();
  });
});

describe("a new file on an answer", () => {
  it("waits on a decision, and the answer is still sent without files", async () => {
    const c = client();
    panel(c);
    const form = screen.getByTestId("kanban-answer-form");
    const group = within(form).getByTestId("add-files");
    expect(within(group).getByTestId("add-files-waits").textContent).toBe(
      WAITS,
    );
    expect(
      within(group).getByRole("button").getAttribute("aria-disabled"),
    ).toBe("true");
    expect(within(group).queryByTestId("add-files-input")).toBeNull();

    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "the second" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send answer" }));
    await waitFor(() =>
      expect(c.kanbanCardAnswer).toHaveBeenCalledWith(CARD, Q, "the second"),
    );
    expect(c.attachmentSave).not.toHaveBeenCalled();
    expect(c.cardAttach).not.toHaveBeenCalled();
  });
});
