// @vitest-environment jsdom

import { NO_PROJECT } from "@/features/attachments/AddFiles";
import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanAttachment, KanbanFreeCard } from "@/lib/hylla";
import { RemoteError } from "@/lib/remote/rpcClient";
import { useWorkingFolder } from "@/lib/workingFolder";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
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
import { AttachmentList } from "../Attachments";
import { type Answer, desktop } from "../desktop.test-support";
import { KanbanCardDetail } from "../KanbanCardDetail";
import { useMarkupStore } from "./markupStore";
import { UnsentMarkup } from "./PhoneMarkupViews";
import { answerPhoneMarkup, FakePhoneMarkup } from "./phoneMarkup.test-support";

// The card, its sheet, the markup store and Hylla's own client run for real;
// the desktop and the phone's own commands answer through Tauri's IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  useMarkupStore.setState({
    pending: [],
    sending: null,
    step: { kind: "idle" },
  });
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const CARD = "hylla.work@main/card/shots";
const SHOT = "hylla.work@main/attachment/shot";
const FOLDER = "/work/hylla/.hylla/attachments";
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1]);
const INKED = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 9, 9,
]);
const DEFAULT_TO = ["lead"];

/**
 * The one reason Send is held is the only one seen under it: a second line
 * about where files go, shown beside it, reads as another thing to fix.
 */
function onlyTheHeldReasonSeen(sheet: HTMLElement): void {
  const place = within(sheet).getByTestId("add-files-place");
  const seen = place.closest(".sr-only") === null;
  expect(seen ? place.textContent : "").toBe("");
  expect(
    within(sheet)
      .queryAllByText(NO_PROJECT)
      .filter((el) => el.closest(".sr-only") === null),
  ).toEqual([]);
}

function file(
  name: string,
  mediaType: string,
  extra: Partial<KanbanAttachment> = {},
): KanbanAttachment {
  return {
    attachment_id:
      name === "shot.png" ? SHOT : `hylla.work@main/attachment/${name}`,
    file_name: name,
    size: PNG.byteLength,
    sha256: "a".repeat(64),
    media_type: mediaType,
    author: "orchestrator",
    added_at: "2026-10-07T12:00:00Z",
    folder: FOLDER,
    ...extra,
  };
}

function card(files: KanbanAttachment[]): KanbanFreeCard {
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
    attachments: files,
    // A reply starts with the card's own recipients.
    to: [...DEFAULT_TO],
  };
}

/**
 * The desktop: one git project at /work/hylla, the card's file trusted and
 * read by id, and comments answered by `comment`.
 */
function desk(
  comment: Answer = () => ({
    node_id: "hylla.work@main/comment/marked",
    card_id: CARD,
    attached: 1,
  }),
) {
  const files = new FakeAttachments("/work/hylla", true);
  const d = desktop({
    hylla_card_comment: comment,
    hylla_attachment_trust: ({ attachmentId }) => ({
      attachment_id: attachmentId,
      state: "trusted",
      file_name: "shot.png",
      path: `${FOLDER}/shot.png`,
      size: PNG.byteLength,
      media_type: "image/png",
      sha256: "a".repeat(64),
      attached_by: "orchestrator",
      attached_to: "card",
    }),
    hylla_attachment_read: ({ offset }) =>
      PNG.slice(Number(offset)).buffer as ArrayBuffer,
  });
  answerAttachments(files);
  const phone = new FakePhoneMarkup();
  answerPhoneMarkup(phone);
  return { ...d, files, phone };
}

/** Where the card last opened a file, as the app's open receives it. */
let opened = vi.fn<(path: string, linked: LinkedFile) => void>();

function open(
  d: ReturnType<typeof desk>,
  files: KanbanAttachment[],
  onOpenFile = vi.fn<(path: string, linked: LinkedFile) => void>(),
  onAnswered = vi.fn(),
) {
  opened = onOpenFile;
  render(
    <KanbanCardDetail
      card={card(files)}
      person="developer"
      recipientsDefault={DEFAULT_TO}
      client={d.client}
      onAnswered={onAnswered}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onOpenFile={onOpenFile}
    />,
  );
  return { onOpenFile, onAnswered };
}

/**
 * Opens card file `name` where every file opens and presses its Mark up,
 * which opens Apple's markup on it (DL-664). The button itself, drawn with
 * the open file, is held by `CardFilePager.test.tsx`.
 */
async function markUp(name: string): Promise<void> {
  fireEvent.click(
    screen.getByRole("button", { name: `Open linked file ${name}` }),
  );
  await waitFor(() => expect(opened).toHaveBeenCalled());
  const linked = opened.mock.lastCall?.[1];
  expect(linked?.card?.markUp).toBeTypeOf("function");
  act(() => linked?.card?.markUp?.());
}

describe("marking up a file from a card on the phone", () => {
  it("Mark up opens the picture in Apple's markup, and a saved copy goes on a new comment linked to the original", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    const { onOpenFile, onAnswered } = open(d, [file("shot.png", "image/png")]);

    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    expect(onOpenFile).toHaveBeenCalledTimes(1);
    expect(within(sheet).getByText("What should change?")).toBeTruthy();
    expect(
      within(sheet).getByText(/Marked copy\s+of\s+shot\.png/),
    ).toBeTruthy();
    expect(within(sheet).getByText("shot-markup.png")).toBeTruthy();
    // The phone kept the file the desktop sent, by id, and where it came from.
    const [id] = [...d.phone.kept.keys()];
    expect(d.phone.original(id)).toEqual(PNG);
    expect(d.phone.kept.get(id)?.markup).toMatchObject({
      card_id: CARD,
      attachment_id: SHOT,
      file_name: "shot.png",
      folder: FOLDER,
    });

    const send = within(sheet).getByRole("button", { name: "Send" });
    expect(send.hasAttribute("aria-disabled")).toBe(true);
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "The title is cut off here" },
    });
    fireEvent.click(send);

    await waitFor(() =>
      expect(d.calls("hylla_card_comment")).toEqual([
        {
          request: {
            card_id: CARD,
            key: id,
            text: "The title is cut off here",
            to: DEFAULT_TO,
            markups: [
              {
                path: `${FOLDER}/shot-markup.png`,
                original: { kind: "attachment", attachment_id: SHOT },
              },
            ],
          },
        },
      ]),
    );
    // Sent naming the original's folder, which names the project it goes to.
    expect(d.files.parts.map((p) => [p.dir, p.name])).toEqual([
      [FOLDER, "shot-markup.png"],
    ]);
    expect(d.files.saved[0].size).toBe(INKED.byteLength);
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    await waitFor(() => expect(d.phone.kept.size).toBe(0));
    expect(screen.queryByTestId("markup-sheet")).toBeNull();
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Marked copy sent.",
    );
  });

  it("leaves nothing behind when the person looks and marks nothing", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    await waitFor(() => expect(d.phone.sent).toContain("markup_discard"));
    expect(d.phone.kept.size).toBe(0);
    expect(screen.queryByTestId("markup-sheet")).toBeNull();
    expect(d.calls("hylla_card_comment")).toEqual([]);
  });

  it("opens a picture where every file opens, Apple's markup only on Mark up, and the desktop never uses the device's viewer", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile } = open(d, [file("shot.png", "image/png")]);
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    await waitFor(() => expect(onOpenFile).toHaveBeenCalled());
    expect(onOpenFile.mock.calls[0][0]).toBe(`${FOLDER}/shot.png`);
    expect(d.phone.sent).toEqual([]);

    cleanup();
    vi.unstubAllEnvs();
    const desktopOnly = desk();
    const second = open(desktopOnly, [file("shot.png", "image/png")]);
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    await waitFor(() => expect(second.onOpenFile).toHaveBeenCalled());
    expect(second.onOpenFile.mock.calls[0][1].card).toBeUndefined();
    expect(desktopOnly.phone.sent).toEqual([]);
  });

  // Wrong fix: a fresh key on the first send, so the copies saved under the
  // markup's id are never settled by it.
  it("sends first under the markup's own id", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    const [id] = [...d.phone.kept.keys()];
    const box = within(sheet).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Fix this" } });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    const [sent] = d.calls("hylla_card_comment");
    expect((sent?.request as { key: string }).key).toBe(id);
  });

  // The core's own words, as `hylla_work::NOT_READ_NOTE` says them: the
  // one note a comment from the desktop gets, which always names its
  // recipients.
  it("says what the core told about names it could not check", async () => {
    vi.stubEnv("MODE", "mobile");
    const note =
      "Hylla could not check who holds these names now; the message is stored";
    const d = desk(() => ({
      node_id: "hylla.work@main/comment/marked",
      card_id: CARD,
      attached: 1,
      not_held: { names: [], note },
    }));
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Fix this" },
    });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(screen.queryByTestId("markup-sheet")).toBeNull(),
    );
    const status = screen.getByTestId("kanban-answer-status");
    expect(status.getAttribute("role")).toBe("status");
    expect(status.textContent).toBe(`Marked copy sent. ${note}`);
  });

  // Wrong fix: the words left out of the compare, the bug a comment had.
  it("takes a new key for changed words, and the same key for the same words", async () => {
    vi.stubEnv("MODE", "mobile");
    let tries = 0;
    const d = desk(() => {
      tries += 1;
      if (tries <= 2) {
        throw new RemoteError("disconnected", "reply lost after commit");
      }
      return {
        node_id: "hylla.work@main/comment/m",
        card_id: CARD,
        attached: 1,
      };
    });
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    const box = within(sheet).getByRole("textbox") as HTMLTextAreaElement;
    const button = (): HTMLButtonElement =>
      within(sheet).getByRole("button", { name: "Send" }) as HTMLButtonElement;
    const sendAs = async (words: string, nth: number): Promise<void> => {
      fireEvent.change(box, { target: { value: words } });
      await waitFor(() => expect(button().disabled).toBe(false));
      fireEvent.click(button());
      await waitFor(() =>
        expect(d.calls("hylla_card_comment")).toHaveLength(nth),
      );
    };
    await sendAs("Fix this", 1);
    await within(sheet).findByText("No reply yet");
    await sendAs("Fix that", 2);
    await sendAs("Fix this", 3);
    const keys = d
      .calls("hylla_card_comment")
      .map((c) => (c.request as { key: string }).key);
    expect(keys[1]).not.toBe(keys[0]);
    expect(keys[2]).toBe(keys[0]);
  });

  it("keeps the words and the copy when a send fails, and sending again saves the copy once", async () => {
    vi.stubEnv("MODE", "mobile");
    let tries = 0;
    const d = desk(() => {
      tries += 1;
      if (tries === 1) throw { error: "Hylla could not save this." };
      return {
        node_id: "hylla.work@main/comment/m",
        card_id: CARD,
        attached: 1,
      };
    });
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    const box = within(sheet).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Fix this" } });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await within(sheet).findByText("Comment not saved");
    expect(box.value).toBe("Fix this");
    expect(d.phone.kept.size).toBe(1);

    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(d.phone.kept.size).toBe(0));
    expect(d.calls("hylla_card_comment")).toHaveLength(2);
    expect(d.files.saved).toHaveLength(1);
  });

  it("holds Send, saying why, while the original's folder is not open on the Mac, and keeps the drawing and the words", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    d.files.open = ["/elsewhere"];
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    const box = within(sheet).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Fix this" } });
    const send = within(sheet).getByRole("button", { name: "Send" });
    // Said before any press, and read with Send by a screen reader.
    const why = await within(sheet).findByTestId("composer-held");
    expect(why.textContent).toBe(
      `Hylla on your Mac can't save this copy. The folder ${FOLDER} isn't open there. On your Mac, open it in Hylla, then come back here.`,
    );
    expect(send.getAttribute("aria-disabled")).toBe("true");
    expect(send.getAttribute("aria-describedby")).toBe(why.id);
    await waitFor(() =>
      expect(within(sheet).getByTestId("add-files-place").textContent).not.toBe(
        "Finding where files go…",
      ),
    );
    onlyTheHeldReasonSeen(sheet);
    fireEvent.click(send);
    await act(async () => {});
    expect(d.files.saved).toEqual([]);
    expect(d.calls("hylla_card_comment")).toEqual([]);
    expect(box.value).toBe("Fix this");
    expect(d.phone.kept.size).toBe(1);

    // Opened on the Mac, and the phone back in front: Send goes through.
    d.files.open = undefined;
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() =>
      expect(within(sheet).queryByTestId("composer-held")).toBeNull(),
    );
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(d.phone.kept.size).toBe(0));
    expect(d.files.saved).toHaveLength(1);
  });

  it("holds Send, saying why, while nothing says where the copy is saved", async () => {
    vi.stubEnv("MODE", "mobile");
    useWorkingFolder.getState().set(null);
    const d = desk();
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png", { folder: undefined })]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Fix this" },
    });
    const why = await within(sheet).findByTestId("composer-held");
    expect(why.textContent).toBe(
      "Hylla does not know where to save the marked copy. Choose a project with the + below.",
    );
    onlyTheHeldReasonSeen(sheet);
    expect(
      within(sheet)
        .getByRole("button", { name: "Send" })
        .getAttribute("aria-disabled"),
    ).toBe("true");
  });

  it("says what to do on the Mac when no folder is chosen for files there", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const notes = new FakeAttachments("/work/notes", false);
    answerAttachments(notes);
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Fix this" },
    });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    const alert = (await within(sheet).findByText("Comment not saved")).closest(
      "[role=alert]",
    ) as HTMLElement;
    expect(alert.textContent).toContain(
      "Hylla on your Mac can't save this copy. Files from /work/notes need a folder inside its .hylla folder. On your Mac, add a file to a card and choose one there when Hylla asks, then press Send again.",
    );
    expect(alert.textContent).not.toContain("No folder is chosen");
    expect(alert.textContent).toContain("Your drawing and text are kept.");
    expect(d.phone.kept.size).toBe(1);
  });

  it("says what to do on the Mac when the folder chosen there is outside the project's .hylla", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const notes = new FakeAttachments("/work/notes", true, {
      chosen: "/work/notes/docs",
    });
    answerAttachments(notes);
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.change(within(sheet).getByRole("textbox"), {
      target: { value: "Fix this" },
    });
    fireEvent.click(within(sheet).getByRole("button", { name: "Send" }));
    const alert = (await within(sheet).findByText("Comment not saved")).closest(
      "[role=alert]",
    ) as HTMLElement;
    expect(alert.textContent).toContain(
      "Hylla on your Mac can't save this copy. Files from /work/notes need a folder inside its .hylla folder. On your Mac, add a file to a card and choose one there when Hylla asks, then press Send again.",
    );
    expect(alert.textContent).not.toContain("No folder is chosen");
    expect(alert.textContent).toContain("Your drawing and text are kept.");
    expect(d.phone.kept.size).toBe(1);
    expect(notes.saved).toEqual([]);
  });

  it("opens the sheet again from the card when it was closed unsent, as a second Done closes it", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.keyDown(sheet, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("markup-sheet")).toBeNull(),
    );
    expect(d.phone.kept.size).toBe(1);

    const offer = (await screen.findByText("Unsent markup: shot.png")).closest(
      "[data-markup-id]",
    ) as HTMLElement;
    fireEvent.click(within(offer).getByRole("button", { name: "Send" }));
    expect(await screen.findByTestId("markup-sheet")).toBeTruthy();
    expect(screen.queryByText("Unsent markup: shot.png")).toBeNull();
  });

  it("discards the copy only after asking", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    d.phone.viewer = () => [{ name: "shot-markup.png", bytes: INKED }];
    open(d, [file("shot.png", "image/png")]);
    await markUp("shot.png");
    const sheet = await screen.findByTestId("markup-sheet");
    fireEvent.click(
      within(sheet).getByRole("button", { name: "Discard markup" }),
    );
    expect(d.phone.kept.size).toBe(1);
    fireEvent.click(within(sheet).getByRole("button", { name: "Keep it" }));
    fireEvent.click(
      within(sheet).getByRole("button", { name: "Discard markup" }),
    );
    fireEvent.click(within(sheet).getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(d.phone.kept.size).toBe(0));
    expect(screen.queryByTestId("markup-sheet")).toBeNull();
    expect(d.calls("hylla_card_comment")).toEqual([]);
  });
});

describe("a marked copy a kill left on the phone", () => {
  const left = {
    id: "0f1e2d3c-4b5a-4968-8776-655443322110",
    card_id: CARD,
    attachment_id: SHOT,
    file_name: "shot.png",
    media_type: "image/png",
    folder: FOLDER,
    copies: [],
  };

  it("is offered on the board: Send opens its card with the sheet", async () => {
    const d = desk();
    d.phone.leave(left, [{ name: "shot-markup.png", bytes: INKED }]);
    const onOpenCard = vi.fn();
    render(<UnsentMarkup onOpenCard={onOpenCard} />);
    const offer = await screen.findByText("Unsent markup: shot.png");
    fireEvent.click(
      within(offer.closest("[data-markup-id]") as HTMLElement).getByRole(
        "button",
        { name: "Send" },
      ),
    );
    expect(onOpenCard).toHaveBeenCalledWith(CARD);
    expect(useMarkupStore.getState().sending).toBe(left.id);
  });

  it("is thrown away only after asking", async () => {
    const d = desk();
    d.phone.leave(left, [{ name: "shot-markup.png", bytes: INKED }]);
    render(<UnsentMarkup onOpenCard={vi.fn()} />);
    const offer = (await screen.findByText("Unsent markup: shot.png")).closest(
      "[data-markup-id]",
    ) as HTMLElement;
    fireEvent.click(within(offer).getByRole("button", { name: "Discard" }));
    expect(within(offer).getByText("Discard it?")).toBeTruthy();
    expect(d.phone.kept.size).toBe(1);
    fireEvent.click(within(offer).getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(d.phone.kept.size).toBe(0));
    await waitFor(() =>
      expect(screen.queryByText("Unsent markup: shot.png")).toBeNull(),
    );
  });
});

describe("a marked copy on the board", () => {
  it("says which file it is a copy of", () => {
    render(
      <AttachmentList
        attachments={[
          file("shot.png", "image/png"),
          file("shot-markup.png", "image/png", {
            author: "developer",
            copy_of: { attachment_id: SHOT, file_name: "shot.png" },
          }),
        ]}
      />,
    );
    const said = screen.getAllByTestId("attachment-copy-of");
    expect(said.map((s) => s.textContent)).toEqual(["Marked copy of shot.png"]);
  });
});
