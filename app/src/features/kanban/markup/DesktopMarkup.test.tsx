// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanAttachment, KanbanFreeCard } from "@/lib/hylla";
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
import { desktop } from "../desktop.test-support";
import { KanbanCardDetail } from "../KanbanCardDetail";
import { useDesktopMarkup } from "./DesktopMarkup";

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
  };
}

function saved(sha: string) {
  return {
    path: COPY,
    file_name: "shot-markup.png",
    size: 9,
    sha256: sha,
    media_type: "image/png",
  };
}

/** The desktop, with the copy's hash as Preview last left it. */
function desk(open: () => unknown = () => null) {
  const copy = { sha: "b".repeat(64) };
  const d = desktop({
    hylla_markup_copy: () => saved("b".repeat(64)),
    hylla_markup_open_elsewhere: open,
    hylla_markup_copy_now: () => saved(copy.sha),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/m",
      card_id: CARD,
      attached: 1,
    }),
  });
  return { ...d, copy };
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
    expect(d.calls("hylla_markup_copy")).toEqual([{ attachmentId: SHOT }]);
    expect(d.calls("hylla_markup_open_elsewhere")).toEqual([{ path: COPY }]);
    expect(
      within(sheet).getByText("Save there, then press Send here."),
    ).toBeTruthy();
    await within(sheet).findByText("Not saved in Preview yet.");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Cut off here" },
    });
    const send = within(sheet).getByRole("button", { name: "Send" });
    expect(send.hasAttribute("disabled")).toBe(true);

    d.copy.sha = "c".repeat(64);
    await within(sheet).findByText("Saved. Ready to send.", undefined, {
      timeout: 4000,
    });
    expect(send.hasAttribute("disabled")).toBe(false);
    fireEvent.click(send);
    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: {
            card_id: CARD,
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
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
