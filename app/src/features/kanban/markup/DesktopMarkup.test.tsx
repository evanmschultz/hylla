// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanAttachment, KanbanFreeCard, NotHeld } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "../desktop.test-support";
import { KanbanCardDetail } from "../KanbanCardDetail";
import { useDesktopMarkup } from "./DesktopMarkup";
import { FakeMarkupDesktop } from "./desktopMarkup.test-support";

// The card, its sheet and Hylla's own client run for real; the desktop
// answers through Tauri's IPC mock. Preview itself is the real-app tier's.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeEach(() => {
  stubDraftStorage();
  useDesktopMarkup.setState({ draft: null, failed: null });
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/shots";
const SHOT = "hylla.work@main/attachment/shot";
const FOLDER = "/work/hylla/.hylla/attachments";
const COPY = `${FOLDER}/shot-markup.png`;

const shot: KanbanAttachment = {
  attachment_id: SHOT,
  file_name: "shot.png",
  size: 9,
  sha256: "a".repeat(64),
  media_type: "image/png",
  author: "orchestrator",
  folder: FOLDER,
};

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Screenshots",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    attachments: [shot],
    // A reply starts with the card's own recipients.
    to: ["lead"],
  };
}

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1]);
const INKED = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 9, 9,
]);

/**
 * The desktop: the card's file in its project's attachments folder, and the
 * markup commands answered as the real desktop answers them. `open` stands
 * in for Preview opening, the one thing outside the app. `notHeld` is what
 * the core tells a comment about names nobody holds.
 */
function desk(open?: () => unknown, notHeld?: NotHeld) {
  const markup = new FakeMarkupDesktop(FOLDER, [
    { attachment_id: SHOT, file_name: "shot.png", bytes: PNG },
  ]);
  const answer =
    (cmd: string): Answer =>
    (args) =>
      markup.handle(cmd, args);
  const d = desktop({
    hylla_markup_copy: answer("hylla_markup_copy"),
    hylla_markup_open_elsewhere: open ?? answer("hylla_markup_open_elsewhere"),
    hylla_markup_copy_now: answer("hylla_markup_copy_now"),
    hylla_card_comment:
      notHeld === undefined
        ? answer("hylla_card_comment")
        : (args) => ({
            ...(markup.handle("hylla_card_comment", args) as object),
            not_held: notHeld,
          }),
  });
  return { ...d, markup };
}

function show(d: ReturnType<typeof desk>, onAnswered = vi.fn()) {
  render(
    <KanbanCardDetail
      card={card()}
      person="developer"
      recipientsDefault={["lead"]}
      client={d.client}
      onAnswered={onAnswered}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  return onAnswered;
}

describe("marking up a file on the desktop", () => {
  it("opens a copy in Preview, and Send waits until it is saved there", async () => {
    const d = desk();
    const onAnswered = show(d);
    fireEvent.click(screen.getByRole("button", { name: "Mark up shot.png" }));
    const sheet = await screen.findByTestId("markup-sheet");
    const [made] = d.calls("hylla_markup_copy");
    expect(made).toEqual({
      attachmentId: SHOT,
      send: expect.stringMatching(/^[0-9a-f-]{36}$/),
    });
    expect(d.markup.opened).toEqual([COPY]);
    expect(d.markup.disk.get(COPY)).toEqual(PNG);
    expect(
      within(sheet).getByText("Save there, then press Send here."),
    ).toBeTruthy();
    await within(sheet).findByText("Not saved in Preview yet.");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Cut off here" },
    });
    const send = within(sheet).getByRole("button", { name: "Send" });
    expect(send.hasAttribute("aria-disabled")).toBe(true);

    d.markup.saveInPreview(COPY, INKED);
    await within(sheet).findByText("Saved. Ready to send.", undefined, {
      timeout: 4000,
    });
    expect(send.hasAttribute("aria-disabled")).toBe(false);
    fireEvent.click(send);
    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: {
            card_id: CARD,
            // The comment is the send the copy was saved for.
            key: made.send,
            text: "Cut off here",
            to: ["lead"],
            markups: [
              {
                path: COPY,
                original: { kind: "attachment", attachment_id: SHOT },
              },
            ],
          },
        },
      ]),
    );
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    expect(screen.queryByTestId("markup-sheet")).toBeNull();
    expect(d.markup.disk.get(COPY)).toEqual(INKED);
  });

  // The core's own words, as `hylla_work::NOT_READ_NOTE` says them: the
  // one note a comment from the desktop gets, which always names its
  // recipients.
  it("says what the core told about names it could not check", async () => {
    const note =
      "Hylla could not check who holds these names now; the message is stored";
    const d = desk(undefined, { names: [], note });
    show(d);
    fireEvent.click(screen.getByRole("button", { name: "Mark up shot.png" }));
    const sheet = await screen.findByTestId("markup-sheet");
    await within(sheet).findByText("Not saved in Preview yet.");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Cut off here" },
    });
    d.markup.saveInPreview(COPY, INKED);
    await within(sheet).findByText("Saved. Ready to send.", undefined, {
      timeout: 4000,
    });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(screen.queryByTestId("markup-sheet")).toBeNull(),
    );
    const status = screen.getByTestId("kanban-answer-status");
    expect(status.getAttribute("role")).toBe("status");
    expect(status.textContent).toBe(`Marked copy sent. ${note}`);
  });

  it("says where the copy is when Preview does not open", async () => {
    const d = desk(() => {
      throw { error: "Preview did not open the copy." };
    });
    show(d);
    fireEvent.click(screen.getByRole("button", { name: "Mark up shot.png" }));
    const sheet = await screen.findByTestId("markup-sheet");
    expect(within(sheet).getByText(/^Preview did not open\./)).toBeTruthy();
    fireEvent.click(within(sheet).getByText("Where the copy is"));
    expect(await within(sheet).findByText(COPY)).toBeTruthy();
  });

  it("is not offered on the phone, where a file is marked up as it opens", () => {
    vi.stubEnv("MODE", "mobile");
    show(desk());
    expect(
      screen.queryByRole("button", { name: "Mark up shot.png" }),
    ).toBeNull();
  });
});
