// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";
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
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The panel, its file picker and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock. Its attachment commands are
// the shared fake the real-app tier checks against a real desktop.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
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

const CARD = "hylla.work@main/card/shots";
const Q = "hylla.work@main/question/which";
const FOLDER = "/work/hylla/.hylla/attachments";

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
    // A reply starts with the card's own recipients.
    to: ["lead"],
  };
}

/**
 * The desktop: a git project at /work/hylla whose files go in its own
 * `.hylla/attachments`, taking comments with `comment` and replies as saved.
 */
function desk(
  comment: Answer = () => ({
    node_id: "hylla.work@main/comment/c",
    card_id: CARD,
    attached: 1,
  }),
  events = false,
) {
  const files = new FakeAttachments("/work/hylla", true);
  const d = desktop(
    {
      hylla_card_comment: comment,
      hylla_card_answer: () => ({
        answer_id: "hylla.work@main/answer/a",
        run_id: null,
        step_key: null,
        run_status: null,
      }),
      hylla_card_attach: () => [],
      // The drop's catcher kept nothing: Finder's files stay where they are.
      file_drop_kept: () => null,
    },
    { events },
  );
  answerAttachments(files);
  return { ...d, files };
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
  // The box starts folded; the person opens it to write.
  openPinnedBox();
  return onStale;
}

describe("a new file on a card", () => {
  it("goes with a comment, saved in the working folder's project, and the board is read again", async () => {
    const d = desk();
    const onAnswered = vi.fn();
    render(
      <KanbanCardDetail
        card={boardCard()}
        person="developer"
        recipientsDefault={DEFAULT_TO}
        client={d.client}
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
    // Drawn on the line beside Send, where it can be changed before adding.
    const place = await within(form).findByText(
      "Saves to hylla/.hylla/attachments",
    );
    expect(
      within(form).getByRole("button", { name: "Change where files go" }),
    ).toBeTruthy();
    expect(
      within(group)
        .getByRole("button", { name: "Add file" })
        .getAttribute("aria-describedby")
        ?.split(" "),
    ).toContain(place.id);
    pickInto(group, "layout.png");
    await within(form).findByText("layout.png");
    // Saved from the working folder: the desktop finds its project.
    expect(d.files.parts.map((p) => [p.dir, p.name])).toEqual([
      ["/work/hylla/app", "layout.png"],
    ]);
    const send = within(form).getByRole("button", { name: "Send comment" });
    expect(send.hasAttribute("aria-disabled")).toBe(true);

    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "The layout I mean" },
    });
    fireEvent.click(send);
    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: {
            card_id: CARD,
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
            text: "The layout I mean",
            to: DEFAULT_TO,
            attachments: [`${FOLDER}/layout.png`],
          },
        },
      ]),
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
    expect(d.calls("hylla_card_attach")).toEqual([]);
  });

  it("lets a file be taken off a comment before sending, keeping what was typed", async () => {
    const d = desk();
    panel(d.client);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Typed before the file" } });
    const group = within(form).getByTestId("add-files");
    await within(form).findByText(/Saves to/);
    pickInto(group, "wrong.png");
    await within(form).findByText("wrong.png");
    const remove = within(form).getByRole("button", {
      name: "Do not send wrong.png",
    });
    // Its press keeps focus in the box: on the phone, focus leaving the box
    // drops the keyboard and moves the button from under the finger.
    expect(fireEvent.mouseDown(remove)).toBe(false);
    fireEvent.click(remove);
    expect(within(form).queryByText("wrong.png")).toBeNull();
    expect(box.value).toBe("Typed before the file");

    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: {
            card_id: CARD,
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
            text: "Typed before the file",
            to: DEFAULT_TO,
          },
        },
      ]),
    );
    // The file was saved for this comment, so the desktop removes the one
    // taken out once the comment lands.
    const sent = d.calls("hylla_card_comment")[0] as {
      request: { key: string };
    };
    expect(d.files.parts.map((p) => p.send)).toEqual([sent.request.key]);
  });

  it("keeps the text and files when the comment is refused, and sends again under the same key", async () => {
    let tries = 0;
    const d = desk(() => {
      tries += 1;
      if (tries === 1)
        throw {
          error: "Hylla will not attach this file.",
          detail: "File: x",
        };
      return { node_id: "n", card_id: CARD, attached: 0 };
    });
    panel(d.client);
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
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(2));
    const keys = d
      .calls("hylla_card_comment")
      .map((call) => (call.request as { key: string }).key);
    expect(keys[0]).toBe(keys[1]);
  });
});

describe("a file dropped from Finder", () => {
  const unlaid = document.elementFromPoint;
  afterEach(() => {
    document.elementFromPoint = unlaid;
  });
  const NOTES = new TextEncoder().encode("# notes");

  async function dropOn(el: Element, path: string): Promise<void> {
    document.elementFromPoint = () => el;
    const position = { x: 10, y: 10 };
    await act(async () => {
      await emit("tauri://drag-enter", { paths: [path], position });
    });
    await act(async () => {
      await emit("tauri://drag-drop", { paths: [path], position });
    });
  }

  it("anywhere on the card, or on its comment box, waits to go with the comment", async () => {
    const d = desk(undefined, true);
    d.files.offer("/Users/me/Desktop/body.md", NOTES);
    d.files.offer("/Users/me/Desktop/box.md", NOTES);
    panel(d.client);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    await within(form).findByText(/Saves to/);
    const card = screen.getByTestId("kanban-card-detail");

    // While the drag is over the card, the card says what a drop does.
    document.elementFromPoint = () => screen.getByTestId("kanban-card-body");
    await act(async () => {
      await emit("tauri://drag-enter", {
        paths: ["/Users/me/Desktop/body.md"],
        position: { x: 10, y: 10 },
      });
    });
    expect(
      within(card).getByText("Drop files to send with your comment"),
    ).toBeTruthy();

    await dropOn(
      screen.getByTestId("kanban-card-body"),
      "/Users/me/Desktop/body.md",
    );
    expect(
      screen.queryByText("Drop files to send with your comment"),
    ).toBeNull();
    const waiting = await screen.findByRole("list", {
      name: "Files sent with your comment",
    });
    await within(waiting).findByText("body.md");
    await dropOn(within(form).getByRole("textbox"), "/Users/me/Desktop/box.md");
    await within(waiting).findByText("box.md");

    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Both files" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: expect.objectContaining({
            attachments: [`${FOLDER}/body.md`, `${FOLDER}/box.md`],
          }),
        },
      ]),
    );
  });

  it("while the comment sends, is held, said, and waits for the next one once it is sent", async () => {
    let release = (): void => {};
    const sent = new Promise<void>((resolve) => {
      release = resolve;
    });
    const d = desk(async () => {
      await sent;
      return {
        node_id: "hylla.work@main/comment/c",
        card_id: CARD,
        attached: 0,
      };
    }, true);
    d.files.offer("/Users/me/Desktop/late.md", NOTES);
    panel(d.client);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    await within(form).findByText(/Saves to/);
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Sent first" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await within(form).findByRole("button", { name: "Sending…" });

    await dropOn(
      screen.getByTestId("kanban-card-body"),
      "/Users/me/Desktop/late.md",
    );
    // Seen beside Send while it waits: the drop is never silently lost.
    expect(
      (await within(form).findByTestId("add-files-held")).textContent,
    ).toBe("Adding once sent: late.md");
    expect(d.files.saved).toEqual([]);

    await act(async () => {
      release();
      await sent;
    });
    const waiting = await screen.findByRole("list", {
      name: "Files sent with your comment",
    });
    await within(waiting).findByText("late.md");
    expect(within(form).queryByTestId("add-files-held")).toBeNull();
    // It did not ride on the comment already going.
    expect(d.calls("hylla_card_comment")).toEqual([
      {
        request: {
          card_id: CARD,
          key: expect.stringMatching(/^[0-9a-f-]{36}$/),
          text: "Sent first",
          to: DEFAULT_TO,
        },
      },
    ]);
  });

  it("while replying, waits to go with the reply", async () => {
    const d = desk(undefined, true);
    d.files.offer("/Users/me/Desktop/body.md", NOTES);
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    await within(form).findByText(/Saves to/);
    await dropOn(
      screen.getByTestId("kanban-card-body"),
      "/Users/me/Desktop/body.md",
    );
    const waiting = await screen.findByRole("list", {
      name: "Files sent with your reply",
    });
    expect(within(waiting).getByText("body.md")).toBeTruthy();
  });
});

describe("a new file on a reply", () => {
  it("rides with the reply, can be left out before sending, and is gone from the box once sent", async () => {
    const d = desk();
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    const group = within(form).getByTestId("add-files");
    await within(form).findByText(/Saves to/);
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
      expect(d.calls("hylla_card_answer")).toEqual([
        {
          request: {
            card_id: CARD,
            question_id: Q,
            text: "the second",
            // Whoever asked, then the default recipients.
            to: ["orchestrator", ...DEFAULT_TO],
            attachments: [`${FOLDER}/b.png`],
          },
        },
      ]),
    );
    // The card's own files were not touched by the reply's.
    expect(d.calls("hylla_card_attach")).toEqual([]);
  });
});
