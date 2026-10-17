// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanAttachment, KanbanFreeCard } from "@/lib/hylla";
import { relinkCardFile } from "@/modules/editor/lib/cardFileLink";
import {
  forgetLinkedFiles,
  type LinkedFile,
  linkedFile,
  linkFile,
} from "@/modules/editor/lib/linkedFiles";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { useMarkupStore } from "./markup/markupStore";
import {
  answerPhoneMarkup,
  FakePhoneMarkup,
} from "./markup/phoneMarkup.test-support";

// The card, its file open, the markup store and Hylla's own client run for
// real; the desktop and the phone's own commands answer through Tauri's IPC
// mock, at the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeEach(() => {
  stubDraftStorage();
  useMarkupStore.setState({
    pending: [],
    sending: null,
    step: { kind: "idle" },
  });
});
afterEach(() => {
  cleanup();
  clearMocks();
  forgetLinkedFiles();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/files";
const FOLDER = "/work/hylla/.hylla/attachments";
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1]);

function file(name: string, mediaType: string): KanbanAttachment {
  return {
    attachment_id: `hylla.work@main/attachment/${name}`,
    file_name: name,
    size: PNG.byteLength,
    sha256: "a".repeat(64),
    media_type: mediaType,
    author: "orchestrator",
    added_at: "2026-10-16T12:00:00Z",
    folder: FOLDER,
  };
}

const NOTES = file("notes.txt", "text/plain");
const PAPER = file("paper.pdf", "application/pdf");
const SHOT = file("shot.heic", "image/heic");

/**
 * Added in this order; the card lists its pictures first, so it shows them
 * as shot.heic, notes.txt, paper.pdf.
 */
const FILES = [NOTES, PAPER, SHOT];
const LISTED = [SHOT, NOTES, PAPER];
const pathOf = (a: KanbanAttachment) => `${FOLDER}/${a.file_name}`;

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Files",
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
    attachments: FILES,
  };
}

/**
 * The desktop: every file trusted but `untrusted`, read by id; the facts of
 * a file in `slow` answered only once `slow` lets them go, as over a slow
 * link.
 */
function desk(
  untrusted: string[] = [],
  slow?: { name: string; until: Promise<void> },
) {
  const d = desktop({
    hylla_attachment_trust: async ({ attachmentId }) => {
      const a = FILES.find((f) => f.attachment_id === attachmentId);
      if (slow !== undefined && a?.file_name === slow.name) await slow.until;
      return {
        attachment_id: attachmentId,
        state: untrusted.includes(String(a?.file_name)) ? "unknown" : "trusted",
        file_name: a?.file_name,
        path: a === undefined ? "" : pathOf(a),
        size: PNG.byteLength,
        media_type: a?.media_type,
        sha256: "a".repeat(64),
        attached_by: "orchestrator",
        attached_to: "card",
      };
    },
    hylla_attachment_trust_set: ({ attachmentId, decision }) => {
      const a = FILES.find((f) => f.attachment_id === attachmentId);
      return {
        attachment_id: attachmentId,
        state: decision,
        file_name: a?.file_name,
        path: a === undefined ? "" : pathOf(a),
        size: PNG.byteLength,
        media_type: a?.media_type,
        sha256: "a".repeat(64),
        attached_by: "orchestrator",
        attached_to: "card",
      };
    },
    hylla_attachment_read: ({ offset }) =>
      PNG.slice(Number(offset)).buffer as ArrayBuffer,
  });
  const phone = new FakePhoneMarkup();
  answerPhoneMarkup(phone);
  return { ...d, phone };
}

function open(d: ReturnType<typeof desk>) {
  const onOpenFile = vi.fn<(path: string, linked: LinkedFile) => void>();
  const view = render(
    <KanbanCardDetail
      card={card()}
      person="developer"
      recipientsDefault={["lead"]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onOpenFile={onOpenFile}
    />,
  );
  return { onOpenFile, view };
}

async function tap(name: string, onOpenFile: ReturnType<typeof vi.fn>) {
  const calls = onOpenFile.mock.calls.length;
  fireEvent.click(
    screen.getByRole("button", {
      name: new RegExp(`^Open linked file ${name.replace(".", "\\.")}`),
    }),
  );
  await waitFor(() => expect(onOpenFile.mock.calls.length).toBe(calls + 1));
  return onOpenFile.mock.calls[calls] as [string, LinkedFile];
}

describe("a card's picture or PDF on the phone (DL-664)", () => {
  it("opens where every file opens, never in Apple's viewer, with the card's files to turn through", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile } = open(d);
    for (const a of [SHOT, PAPER]) {
      const [path, linked] = await tap(a.file_name, onOpenFile);
      expect(path).toBe(pathOf(a));
      expect(linked.card?.attachment).toBe(a);
      expect(linked.card?.files).toEqual(LISTED);
      expect(linked.card?.turned).toBe(false);
      expect(linked.card?.markUp).toBeTypeOf("function");
    }
    expect(d.phone.sent).toEqual([]);
  });

  it("Mark up opens Apple's markup on that file", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile } = open(d);
    const [, linked] = await tap("paper.pdf", onOpenFile);
    act(() => linked.card?.markUp?.());
    await waitFor(() =>
      expect(d.phone.sent).toEqual([
        "markup_stage",
        "markup_open",
        "markup_discard",
      ]),
    );
  });

  it("a text file turns the same way and has no Mark up", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile } = open(d);
    const [, linked] = await tap("notes.txt", onOpenFile);
    expect(linked.card?.files).toEqual(LISTED);
    expect(linked.card?.markUp).toBeUndefined();
  });

  it("the desktop is unchanged: no card to turn through", async () => {
    const d = desk();
    const { onOpenFile } = open(d);
    const [, linked] = await tap("shot.heic", onOpenFile);
    expect(linked.card).toBeUndefined();
    expect(d.phone.sent).toEqual([]);
  });
});

describe("a card's file brought back by a relaunch (S9)", () => {
  it("is linked to its card again once the card opens: its pager and Mark up come back", async () => {
    vi.stubEnv("MODE", "mobile");
    // As the relaunch left it: read by its id, its card named, no card open.
    relinkCardFile(pathOf(PAPER), PAPER, CARD);
    expect(linkedFile(pathOf(PAPER))?.card).toBeUndefined();
    open(desk());
    await waitFor(() =>
      expect(linkedFile(pathOf(PAPER))?.card?.files).toEqual(LISTED),
    );
    const linked = linkedFile(pathOf(PAPER));
    expect(linked?.card?.attachment.attachment_id).toBe(PAPER.attachment_id);
    expect(linked?.card?.turned).toBe(false);
    expect(linked?.card?.markUp).toBeTypeOf("function");
    expect(linked?.cardId).toBe(CARD);
  });

  it("a file of another card is left as it is", async () => {
    vi.stubEnv("MODE", "mobile");
    relinkCardFile(pathOf(PAPER), PAPER, "hylla.work@main/card/other");
    open(desk());
    await screen.findByTestId("kanban-card-detail");
    await new Promise((r) => setTimeout(r, 50));
    expect(linkedFile(pathOf(PAPER))?.card).toBeUndefined();
  });

  it("a file the card opens keeps the card's id, so a relaunch can find it", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile, view } = open(d);
    const [path, linked] = await tap("paper.pdf", onOpenFile);
    expect(linked.cardId).toBe(CARD);
    // Linked where every file opens, as the app does with it.
    linkFile(path, linked);
    // Closed, the file keeps its card's id, though its card is gone.
    view.unmount();
    expect(linkedFile(path)?.card).toBeUndefined();
    expect(linkedFile(path)?.cardId).toBe(CARD);
  });
});

describe("turning to the card's next file (DL-662)", () => {
  it("opens it as a tap does, marked as turned, in the same order", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile } = open(d);
    const [, first] = await tap("shot.heic", onOpenFile);
    const from = document.createElement("button");
    document.body.append(from);
    act(() => {
      void first.card?.open(NOTES, from, "Next file");
    });
    await waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(2));
    const [path, turned] = onOpenFile.mock.calls[1];
    expect(path).toBe(pathOf(NOTES));
    expect(turned.card?.turned).toBe(true);
    expect(turned.card?.files).toBe(first.card?.files);
    expect(turned.card?.focus).toBe("Next file");

    // A tap on the card after is a tap again, not a turn.
    const [, tapped] = await tap("paper.pdf", onOpenFile);
    expect(tapped.card?.turned).toBe(false);
    expect(tapped.card?.focus).toBeUndefined();
  });

  it("asks first about a file not yet trusted, and a turn declined leaves the next tap a tap", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk(["notes.txt"]);
    const { onOpenFile } = open(d);
    const [, first] = await tap("shot.heic", onOpenFile);
    const from = document.createElement("button");
    document.body.append(from);
    act(() => {
      void first.card?.open(NOTES, from, "Next file");
    });
    const question = await screen.findByTestId("card-file-open");
    expect(question.dataset.step).toBe("ask");
    fireEvent.click(screen.getByTestId("file-trust-deny"));
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );
    expect(onOpenFile).toHaveBeenCalledTimes(1);
    const [, tapped] = await tap("paper.pdf", onOpenFile);
    expect(tapped.card?.turned).toBe(false);
    // The declined turn's control is never owed focus by a file opened after.
    expect(tapped.card?.focus).toBeUndefined();
  });

  it("a turn settles once it is over, and a later turn takes the place of one still under way", async () => {
    vi.stubEnv("MODE", "mobile");
    let release = () => {};
    const until = new Promise<void>((r) => {
      release = r;
    });
    const d = desk([], { name: "notes.txt", until });
    const { onOpenFile } = open(d);
    const [, first] = await tap("shot.heic", onOpenFile);
    const from = document.createElement("button");
    document.body.append(from);
    const settled: string[] = [];
    act(() => {
      void first.card?.open(NOTES, from)?.then(() => settled.push("notes"));
    });
    act(() => {
      void first.card?.open(PAPER, from)?.then(() => settled.push("paper"));
    });
    await waitFor(() => expect(settled).toEqual(["notes", "paper"]));
    expect(onOpenFile.mock.calls.map(([p]) => p)).toEqual([
      pathOf(SHOT),
      pathOf(PAPER),
    ]);
    release();
  });

  it("a turn the person leaves before it opens is over, opens nothing late, and the next tap is a tap", async () => {
    vi.stubEnv("MODE", "mobile");
    let release = () => {};
    const until = new Promise<void>((r) => {
      release = r;
    });
    const d = desk([], { name: "notes.txt", until });
    const { onOpenFile } = open(d);
    const [, first] = await tap("shot.heic", onOpenFile);
    const from = document.createElement("button");
    document.body.append(from);
    const settled: string[] = [];
    act(() => {
      void first.card
        ?.open(NOTES, from, "Next file")
        ?.then(() => settled.push("notes"));
    });
    // Back, while the desktop has not yet answered.
    act(() => first.card?.stop());
    await waitFor(() => expect(settled).toEqual(["notes"]));
    // The desktop's late answer opens nothing.
    await act(async () => {
      release();
      await until;
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(onOpenFile.mock.calls.map(([p]) => p)).toEqual([pathOf(SHOT)]);
    // A tap after opens the file tapped, as a tap, owing no focus to the
    // turn left behind.
    const [path, tapped] = await tap("paper.pdf", onOpenFile);
    expect(path).toBe(pathOf(PAPER));
    expect(tapped.card?.turned).toBe(false);
    expect(tapped.card?.focus).toBeUndefined();
    // Leaving the file the turn was made from, later, ends no other open.
    act(() => first.card?.stop());
    const [, again] = await tap("notes.txt", onOpenFile);
    expect(again.card?.turned).toBe(false);
  });

  it("a card that closes leaves its files open, with no way through files of a card gone", async () => {
    vi.stubEnv("MODE", "mobile");
    const d = desk();
    const { onOpenFile, view } = open(d);
    const [path, linked] = await tap("shot.heic", onOpenFile);
    // The app links what it opens.
    const { linkFile } = await import("@/modules/editor/lib/linkedFiles");
    linkFile(path, linked);
    view.unmount();
    const after = linkedFile(path);
    expect(after?.card).toBeUndefined();
    expect(after?.mediaType).toBe("image/heic");
  });
});
