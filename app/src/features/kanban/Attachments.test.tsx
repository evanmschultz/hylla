// @vitest-environment jsdom

import {
  type AttachmentTrust,
  createHyllaClient,
  type KanbanAttachment,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { MobileShell } from "@/mobile/MobileShell";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { StrictMode } from "react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  attachmentView,
  formatSize,
  LINK_NOTE,
  TIME_NOT_RECORDED,
  typeLabel,
} from "./Attachments";
import { attachmentCount } from "./board";
import { unfold } from "./cardOpening.test-support";
import { KanbanBoardView } from "./KanbanBoardView";
import { KanbanCardDetail } from "./KanbanCardDetail";

// The card, its files, the trust question and Hylla's own client run for
// real. Only the desktop answers, through Tauri's own IPC mock, at the true
// boundary, each test its own. Between them, and as modules load, a command
// nobody answered is refused, so a page that asks for something new fails
// loud.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

// jsdom has no blob URLs; each one minted is recorded so a test can see it released.
const minted: string[] = [];
const revoked: string[] = [];
beforeEach(() => {
  minted.length = 0;
  revoked.length = 0;
  URL.createObjectURL = vi.fn(() => {
    const url = `blob:test/${minted.length}`;
    minted.push(url);
    return url;
  });
  URL.revokeObjectURL = vi.fn((url: string) => {
    revoked.push(url);
  });
});

function file(id: string, name: string, media_type: string): KanbanAttachment {
  return {
    attachment_id: `hylla.work@main/attachment/${id}`,
    file_name: name,
    size: 2048,
    sha256: "0".repeat(64),
    media_type,
    author: "orchestrator",
  };
}

/** When SHOT was added, as the desktop sends it. */
const SHOT_ADDED = "2026-10-05T14:25:16Z";

const SHOT = {
  ...file("a1", "shot.png", "image/png"),
  added_at: SHOT_ADDED,
  folder: "/Users/dev/project/.hylla/attachments",
};
const NOTES = file("a2", "notes.md", "text/markdown");
const ZIP = file("a3", "bundle.zip", "application/zip");
// Attached before the time was kept: the desktop sends `null`.
const ON_COMMENT = {
  ...file("a4", "detail.png", "image/png"),
  author: "developer",
  added_at: null,
  folder: "/Users/dev/elsewhere",
};
const PAPER = file("a5", "paper.pdf", "application/pdf");
const ALL = [SHOT, NOTES, ZIP, ON_COMMENT, PAPER];

function boardCard(): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/shots",
    title: "Screenshots",
    column: "todo",
    branch: null,
    body: "",
    attachments: [SHOT, NOTES, ZIP, PAPER],
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 2,
    comments: [
      {
        id: "hylla.work@main/comment/c1",
        author: "orchestrator",
        body: "the detail",
        attachments: [ON_COMMENT],
      },
    ],
    questions: [],
    outcomes: [],
  };
}

/** What the desktop knows about `a`, as it rides a refusal or a trust read. */
function facts(
  a: KanbanAttachment,
  state: AttachmentTrust["state"],
): AttachmentTrust {
  return {
    attachment_id: a.attachment_id,
    state,
    file_name: a.file_name,
    path: `/Users/dev/papers/${a.file_name}`,
    size: a.size,
    media_type: a.media_type,
    sha256: a.sha256,
    attached_by: "research-agent",
    attached_to: "card",
    card_title: "Screenshots",
    // A yes trusts the folder the file lives in (DL-428 item 1).
    folder: "/Users/dev/papers",
  };
}

/**
 * A desktop that holds every file back until the person trusts it, as the
 * real one does, answering the commands the card sends with the shapes the
 * desktop sends. `start` is each file's state before the card opens.
 */
function gatedDesktop(start: Record<string, AttachmentTrust["state"]> = {}) {
  const states = new Map(Object.entries(start));
  const stateOf = (id: string) => states.get(id) ?? "unknown";
  const sent: { cmd: string; args: Record<string, unknown> }[] = [];
  /** A refusal to answer once for the next trust save, as the desktop words it. */
  let failNextSave: string | null = null;
  /** Answered for a trust read in place of the facts, as the desktop words it. */
  let refuseRead: Record<string, unknown> | null = null;
  const find = (id: unknown) => {
    const a = ALL.find((f) => f.attachment_id === id);
    if (a === undefined) throw `no such file ${String(id)}`;
    return a;
  };
  mockWindows("main");
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    sent.push({ cmd, args });
    switch (cmd) {
      case "hylla_attachment_read": {
        const a = find(args.attachmentId);
        const state = stateOf(a.attachment_id);
        if (state !== "trusted") {
          throw {
            error: `The file ${a.file_name} has not been opened before. Hylla asks first.`,
            trust: facts(a, state),
          };
        }
        return args.offset === 0 ? new ArrayBuffer(a.size) : new ArrayBuffer(0);
      }
      case "hylla_attachment_place":
        return {
          project: "/Users/dev/project",
          in_repo: true,
          folder: "/Users/dev/project/.hylla/attachments",
          chosen: false,
          choose_in: "/Users/dev/project/.hylla/attachments",
        };
      case "hylla_attachment_trust": {
        if (refuseRead !== null) throw refuseRead;
        const a = find(args.attachmentId);
        return facts(a, stateOf(a.attachment_id));
      }
      case "hylla_attachment_trust_set": {
        if (failNextSave !== null) {
          const why = failNextSave;
          failNextSave = null;
          throw why;
        }
        const a = find(args.attachmentId);
        const decision = args.decision as "trusted" | "denied";
        states.set(a.attachment_id, decision);
        return facts(a, decision);
      }
      default:
        throw `the test's desktop has no ${cmd}`;
    }
  });
  return {
    sent,
    saves: () => sent.filter((s) => s.cmd === "hylla_attachment_trust_set"),
    failNextSave: (why: string) => {
      failNextSave = why;
    },
    refuseRead: (body: Record<string, unknown>) => {
      refuseRead = body;
    },
  };
}

function panel(
  onOpenFile = vi.fn<(path: string, linked?: LinkedFile) => void>(),
) {
  const onClose = vi.fn();
  render(
    <KanbanCardDetail
      card={boardCard()}
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      onAnswered={vi.fn()}
      onClose={onClose}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onOpenFile={onOpenFile}
    />,
  );
  // The card opens on its comment; its own files are one press away.
  unfold("linked files");
  return { onOpenFile, onClose };
}

/** One finger, in from the left edge and across, as a person swipes back. */
function edgeSwipe(): void {
  const fire = (type: string, x: number) => {
    const e = new Event(type, { bubbles: true });
    const at = [{ clientX: x, clientY: 400 }];
    Object.assign(e, {
      touches: type === "touchend" ? [] : at,
      changedTouches: at,
    });
    document.body.dispatchEvent(e);
  };
  fire("touchstart", 3);
  fire("touchmove", 80);
  fire("touchend", 160);
}

const PAPER_CHIP = "Open linked file paper.pdf, 2.0 KB";

describe("board attachments", () => {
  it("counts every file on a card and its thread", () => {
    expect(attachmentCount(boardCard())).toBe(5);
  });

  it("tells images, text, PDF and other files apart", () => {
    expect(attachmentView("image/png")).toBe("image");
    expect(attachmentView("text/markdown")).toBe("text");
    expect(attachmentView("application/json")).toBe("text");
    expect(attachmentView("application/pdf")).toBe("pdf");
    expect(attachmentView("application/zip")).toBe("other");
    expect(formatSize(2048)).toBe("2.0 KB");
  });

  it("says each file's type, size, who added it, when, and where it was saved", async () => {
    expect(typeLabel("image/png")).toBe("PNG image");
    expect(typeLabel("application/pdf")).toBe("PDF");
    expect(typeLabel("text/markdown")).toBe("Markdown");
    expect(typeLabel("application/zip")).toBe("application/zip");
    gatedDesktop();
    // Working in a folder inside the project: the place is said from the
    // project's name, as where new files go is.
    useWorkingFolder.getState().set("/Users/dev/project/src");
    try {
      panel();
      const when = new Intl.DateTimeFormat(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
      }).format(new Date(SHOT_ADDED));
      const shot = document.querySelector(
        `[data-file-id="${SHOT.attachment_id}"]`,
      ) as HTMLElement;
      const facts = within(shot).getByTestId("attachment-facts");
      await waitFor(() =>
        expect([...facts.children].map((line) => line.textContent)).toEqual([
          "PNG image · 2.0 KB",
          `Added by orchestrator · ${when}`,
          "Saved in project/.hylla/attachments",
        ]),
      );
      // A file is shown with the comment it came with, never on the card's
      // own list.
      const comment = document.querySelector(
        '[data-entry-id="hylla.work@main/comment/c1"]',
      ) as HTMLElement;
      const older = within(comment).getByTestId("attachment-facts");
      expect([...older.children].map((line) => line.textContent)).toEqual([
        "PNG image · 2.0 KB",
        `Added by developer · ${TIME_NOT_RECORDED}`,
        "Saved in /Users/dev/elsewhere",
      ]);
      const cardFiles = screen.getByRole("heading", {
        name: "Linked files (4)",
      }).parentElement as HTMLElement;
      expect(
        cardFiles.querySelector(`[data-file-id="${ON_COMMENT.attachment_id}"]`),
      ).toBeNull();
      // A desktop that sends no time or folder: said, never left blank.
      const chip = document.querySelector(
        `[data-file-id="${PAPER.attachment_id}"]`,
      ) as HTMLElement;
      expect(
        [...within(chip).getByTestId("attachment-facts").children].map(
          (line) => line.textContent,
        ),
      ).toEqual([
        "PDF · 2.0 KB",
        `Added by orchestrator · ${TIME_NOT_RECORDED}`,
      ]);
    } finally {
      useWorkingFolder.getState().set(null);
    }
  });

  it("shows trusted images as thumbnails and every other file as a chip", async () => {
    gatedDesktop({ [SHOT.attachment_id]: "trusted" });
    panel();
    const card = screen.getByTestId("kanban-card-detail");
    expect(
      within(card).getByRole("heading", { name: "Linked files (4)" }),
    ).toBeTruthy();
    const thumb = within(card).getByRole("button", {
      name: "Open linked file shot.png",
    });
    within(card).getByRole("button", {
      name: "Open linked file notes.md, 2.0 KB",
    });
    within(card).getByRole("button", { name: "Open linked file detail.png" });
    await waitFor(() => expect(thumb.querySelector("img")).toBeTruthy());
    expect(thumb.querySelector("img")?.getAttribute("src")).toMatch(/^blob:/);
  });

  it("opens every kind of file where every file opens, the PDF and the zip too", async () => {
    gatedDesktop(
      Object.fromEntries(ALL.map((a) => [a.attachment_id, "trusted"])),
    );
    const { onOpenFile } = panel();
    const names = [
      "Open linked file notes.md, 2.0 KB",
      "Open linked file bundle.zip, 2.0 KB",
      PAPER_CHIP,
      "Open linked file shot.png",
    ];
    for (const [i, name] of names.entries()) {
      fireEvent.click(screen.getByRole("button", { name }));
      await waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(i + 1));
    }
    expect(onOpenFile.mock.calls.map(([path]) => path)).toEqual([
      "/Users/dev/papers/notes.md",
      "/Users/dev/papers/bundle.zip",
      "/Users/dev/papers/paper.pdf",
      "/Users/dev/papers/shot.png",
    ]);
    // Nothing of the card's own: no window, no frame, no PDF engine's canvas.
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.querySelector("iframe, embed, object, canvas")).toBeNull();
  });

  // The phone has no path to a desktop file: what the editor shows of a
  // picture or a PDF comes by the card's attachment id, as the card's own
  // thumbnails do, over the same client on both devices.
  it("hands the editor the file's bytes by its attachment id, never by its path", async () => {
    const desktop = gatedDesktop({ [PAPER.attachment_id]: "trusted" });
    const onOpenFile = vi.fn<(path: string, linked?: LinkedFile) => void>();
    panel(onOpenFile);
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    await waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(1));
    const [path, linked] = onOpenFile.mock.calls[0];
    expect(path).toBe("/Users/dev/papers/paper.pdf");
    expect(linked?.mediaType).toBe("application/pdf");
    // The card's thumbnails read their own files; only the paper's matter here.
    const paperReads = () =>
      desktop.sent.filter(
        (s) =>
          s.cmd === "hylla_attachment_read" &&
          s.args.attachmentId === PAPER.attachment_id,
      ).length;
    expect(paperReads()).toBe(0);
    const bytes = await linked?.read();
    expect(bytes?.byteLength).toBe(PAPER.size);
    expect(paperReads()).toBeGreaterThan(0);
  });

  it("names a refused file by its name, and shows its path only behind More", async () => {
    const desktop = gatedDesktop();
    desktop.refuseRead({
      error:
        "The file shot.png can't be read where it was attached. Select More to see why.",
      detail: "File: /Users/dev/Desktop/shot.png\nWhy: No such file",
    });
    const { onOpenFile } = panel();
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    const open = await screen.findByTestId("card-file-open");
    const alert = await within(open).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    // "More" is the one fold arrow every fold on a card uses (DL-546 item 1),
    // never a native disclosure.
    expect(alert.querySelector("details, summary")).toBeNull();
    const more = within(alert).getByTestId("attachment-refusal-more");
    const arrow = within(more).getByRole("button", { name: "Show more" });
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    // Everything shown is the short sentence, with no path in it.
    const outside = alert.cloneNode(true) as HTMLElement;
    for (const hidden of outside.querySelectorAll("[hidden]")) hidden.remove();
    const shown = outside.textContent ?? "";
    expect(shown).toContain(
      "The file shot.png can't be read where it was attached.",
    );
    expect(shown).not.toContain("/");
    const path = within(more).getByText(/\/Users\/dev\/Desktop\/shot\.png/);
    expect(path.closest("[hidden]")).not.toBeNull();
    fireEvent.click(arrow);
    expect(path.closest("[hidden]")).toBeNull();
    expect(onOpenFile).not.toHaveBeenCalled();
    // No "Back to card": closing returns to the card.
    expect(within(open).queryByText("Back to card")).toBeNull();
    fireEvent.click(within(open).getByRole("button", { name: "Close" }));
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
  });

  it("says every file is a link, in words and with a link icon", () => {
    gatedDesktop();
    panel();
    const card = screen.getByTestId("kanban-card-detail");
    expect(within(card).getByText(LINK_NOTE)).toBeTruthy();
    const files = card.querySelectorAll("button[data-attachment-id]");
    expect(files).toHaveLength(5);
    for (const f of files) {
      expect(
        f.querySelector('[data-testid="attachment-link-icon"]'),
        f.getAttribute("aria-label") ?? "",
      ).toBeTruthy();
      expect(f.getAttribute("aria-label")).toMatch(/^Open linked file /);
    }
  });

  it("says in a board card's details how many linked files it holds", () => {
    render(
      <KanbanBoardView
        board={{
          columns: [{ name: "todo", position: 0 }],
          runs: [],
          cards: [],
          free_cards: [boardCard()],
        }}
        runId={null}
      />,
    );
    expect(
      screen.getByRole("button", { name: "Open Screenshots, 5 linked files" }),
    ).toBeTruthy();
    // Not on the card's face: in its details, closed until asked for.
    expect(screen.queryByTestId("kanban-card-files")).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Show card data of Screenshots" }),
    );
    const badge = screen.getByTestId("kanban-card-files");
    expect(badge.textContent).toBe("5 linked files");
    expect(
      badge.querySelector('[data-testid="attachment-link-icon"]'),
    ).toBeTruthy();
  });

  it("on the phone, a swipe in from the left edge closes the question, then the card", async () => {
    gatedDesktop();
    const onClose = vi.fn();
    render(
      <MobileShell>
        <KanbanCardDetail
          card={boardCard()}
          client={createHyllaClient({ transport: { kind: "tauri" } })}
          onAnswered={vi.fn()}
          onClose={onClose}
          onDeleted={vi.fn()}
          onArchived={vi.fn()}
          onMoved={vi.fn()}
          onOpenFile={vi.fn()}
        />
      </MobileShell>,
    );
    unfold("linked files");
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    await screen.findByTestId("card-file-open");

    edgeSwipe();
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );
    // Back lands on exactly the screen before: the card, on the file.
    expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(chip);

    edgeSwipe();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("under StrictMode, opens a trusted file once per press", async () => {
    gatedDesktop({ [NOTES.attachment_id]: "trusted" });
    const onOpenFile = vi.fn();
    render(
      <StrictMode>
        <KanbanCardDetail
          card={boardCard()}
          client={createHyllaClient({ transport: { kind: "tauri" } })}
          onAnswered={vi.fn()}
          onClose={vi.fn()}
          onDeleted={vi.fn()}
          onArchived={vi.fn()}
          onMoved={vi.fn()}
          onOpenFile={onOpenFile}
        />
      </StrictMode>,
    );
    unfold("linked files");
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file notes.md, 2.0 KB" }),
    );
    await waitFor(() => expect(onOpenFile).toHaveBeenCalled());
    await act(async () => {});
    expect(onOpenFile).toHaveBeenCalledTimes(1);
  });

  it("keeps every file in the Tab order, in the order they are shown", () => {
    gatedDesktop();
    panel();
    const card = screen.getByTestId("kanban-card-detail");
    const shown = [...card.querySelectorAll("button[data-attachment-id]")];
    // What a real Tab walks: focusable, not removed from the order, not
    // hidden, and no positive tabindex jumping ahead of document order.
    const tabbable = [
      ...card.querySelectorAll<HTMLElement>(
        "a[href], button, input, textarea, select, summary, [tabindex]",
      ),
    ].filter(
      (el) =>
        el.tabIndex >= 0 &&
        !el.hidden &&
        !(el as HTMLButtonElement).disabled &&
        el.closest("[aria-hidden=true]") === null,
    );
    expect(tabbable.filter((el) => el.tabIndex > 0)).toEqual([]);
    expect(tabbable.filter((el) => shown.includes(el))).toEqual(shown);
    expect(shown.map((b) => b.getAttribute("aria-label"))).toEqual([
      "Open linked file shot.png",
      "Open linked file notes.md, 2.0 KB",
      "Open linked file bundle.zip, 2.0 KB",
      "Open linked file paper.pdf, 2.0 KB",
      "Open linked file detail.png",
    ]);
  });

  it("releases every blob when the card closes", async () => {
    gatedDesktop({
      [SHOT.attachment_id]: "trusted",
      [ON_COMMENT.attachment_id]: "trusted",
    });
    panel();
    await waitFor(() => expect(minted.length).toBe(2));
    cleanup();
    expect(revoked.sort()).toEqual([...minted].sort());
  });
});

describe("trust this file?", () => {
  // The same question on both builds: the phone asks over its link.
  it.each([
    ["desktop", "development"],
    ["phone", "mobile"],
  ])("asks before a file opens on the %s, shows what Hylla knows, and puts nothing of the file on the page", async (_where, mode) => {
    vi.stubEnv("MODE", mode);
    const desktop = gatedDesktop();
    const { onOpenFile } = panel();
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const open = await screen.findByTestId("card-file-open");
    const prompt = await within(open).findByTestId("file-trust-prompt");

    expect(open.getAttribute("data-step")).toBe("ask");
    expect(
      within(open).getByRole("heading", { name: "Trust this folder?" }),
    ).toBeTruthy();
    expect(
      document.getElementById(open.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe(
      "This file is outside every folder you trust. Open it only if you trust where it came from.",
    );
    // Every fact, as a labelled pair: DL-428 item 4's list, with the folder
    // a yes would trust.
    const pairs = [
      ...within(prompt).getByTestId("file-trust-facts").querySelectorAll("dt"),
    ].map((dt) => [dt.textContent, dt.nextElementSibling?.textContent]);
    expect(pairs).toEqual([
      ["File", "paper.pdf"],
      ["Where it is", "/Users/dev/papers/paper.pdf"],
      ["Folder you would trust", "/Users/dev/papers"],
      ["Size and type", "2.0 KB · PDF (application/pdf)"],
      ["Attached by", "research-agent"],
      ["Attached to", "the card “Screenshots”"],
      ["In a trusted folder", "No"],
    ]);
    expect(prompt.textContent).toContain("Hylla cannot make a bad file safe.");
    expect(prompt.textContent).toContain(
      "Trusting the folder opens this file and every file in it",
    );
    expect(
      within(prompt).getByTestId("file-trust-remembered").textContent,
    ).toBe(
      `"Don't open" is kept for this file only. ${
        mode === "mobile"
          ? "Change your answer in Hylla's Settings on your computer."
          : "Change your answer in Settings > Trusted folders."
      }`,
    );

    // Nothing of the file: nothing opened, no frame, a question not a failure.
    expect(onOpenFile).not.toHaveBeenCalled();
    expect(document.querySelector("iframe, embed, object, canvas")).toBeNull();
    expect(within(open).queryByRole("alert")).toBeNull();

    // Two answers, the safe one holding focus; Close leaves it undecided.
    // The reasons' fold comes first, above the answers.
    expect(
      within(open)
        .getAllByRole("button")
        .map((b) => b.textContent?.trim() || b.getAttribute("aria-label")),
    ).toEqual([
      "Show why does Hylla ask?",
      "Don't open",
      "Trust folder and open",
      "Close",
    ]);
    const deny = within(open).getByRole("button", { name: "Don't open" });
    expect(document.activeElement).toBe(deny);
    expect(deny.hasAttribute("data-focus-ring")).toBe(true);
    expect(
      within(open)
        .getAllByTestId(/^file-trust-(deny|allow)$/)
        .map((b) => [
          b.dataset.testid,
          b.getAttribute("data-variant"),
          b.getAttribute("data-size"),
        ]),
    ).toEqual([
      ["file-trust-deny", "default", "touch"],
      ["file-trust-allow", "outline", "touch"],
    ]);
    expect(desktop.saves()).toEqual([]);
  });

  it("explains why it asks, closed until opened, and ends by asking for help", async () => {
    gatedDesktop();
    panel();
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const why = await screen.findByTestId("file-trust-why");
    const press = within(why).getByRole("button", {
      name: "Show why does Hylla ask?",
    });
    expect(press.getAttribute("aria-expanded")).toBe("false");
    const bar = why.querySelector<HTMLElement>("[data-fold-bar]");
    expect(bar?.textContent).toBe("Why does Hylla ask?");
    expect(bar?.className.split(/\s+/)).toContain("min-h-(--touch-target)");
    const body = why.querySelector<HTMLElement>("[data-fold-body]");
    expect(body?.hidden).toBe(true);
    expect([...why.querySelectorAll("li")].map((li) => li.textContent)).toEqual(
      [
        "A file can carry code that attacks the program that opens it.",
        "Hylla opens it in its own file viewer, where every file opens.",
        "A bug in the viewer could still let a bad file do harm.",
        "Hylla does not put the viewer in a sandbox yet.",
        "So Hylla opens a file only from a folder you trust, as VS Code does.",
      ],
    );
    expect(body?.lastElementChild?.textContent).toBe(
      "Know how to make this safe for any file? Help build it at github.com/evanmschultz/hylla.",
    );
    expect(why.querySelector("a")).toBeNull();
    fireEvent.click(within(why).getByText("Why does Hylla ask?"));
    expect(press.getAttribute("aria-expanded")).toBe("true");
    expect(body?.hidden).toBe(false);
  });

  it("Escape answers nothing: the file stays unopened and is asked about again", async () => {
    const desktop = gatedDesktop();
    const { onOpenFile } = panel();
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    const open = await screen.findByTestId("card-file-open");
    await within(open).findByTestId("file-trust-prompt");
    fireEvent.keyDown(open, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );
    expect(desktop.saves()).toEqual([]);
    expect(onOpenFile).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(chip);
    // Escape put the question away, not the card.
    expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    fireEvent.click(chip);
    expect(
      (await screen.findByTestId("file-trust-prompt")).getAttribute(
        "data-trust-state",
      ),
    ).toBe("unknown");
  });

  it("Trust and open saves the answer once, opens the file, and does not ask again", async () => {
    const desktop = gatedDesktop();
    const { onOpenFile } = panel();
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    const open = await screen.findByTestId("card-file-open");
    const allow = await within(open).findByRole("button", {
      name: "Trust folder and open",
    });
    // A double press lands before the buttons show as waiting.
    fireEvent.click(allow);
    fireEvent.click(allow);
    await waitFor(() =>
      expect(onOpenFile).toHaveBeenCalledWith(
        "/Users/dev/papers/paper.pdf",
        expect.objectContaining({ mediaType: "application/pdf" }),
      ),
    );
    expect(desktop.saves().map((s) => s.args)).toEqual([
      { attachmentId: PAPER.attachment_id, decision: "trusted" },
    ]);
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );

    fireEvent.click(chip);
    await waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(2));
    expect(screen.queryByTestId("file-trust-prompt")).toBeNull();
    expect(desktop.saves()).toHaveLength(1);
  });

  it("Don't open is kept: the file says so calmly, and can be decided again", async () => {
    const desktop = gatedDesktop();
    const { onOpenFile } = panel();
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    fireEvent.click(await screen.findByRole("button", { name: "Don't open" }));
    await waitFor(() =>
      expect(screen.queryByTestId("card-file-open")).toBeNull(),
    );
    expect(desktop.saves().map((s) => s.args)).toEqual([
      { attachmentId: PAPER.attachment_id, decision: "denied" },
    ]);
    expect(document.activeElement).toBe(chip);

    // Opened again, it does not ask and it does not open.
    fireEvent.click(chip);
    const open = await screen.findByTestId("card-file-open");
    const calm = await within(open).findByTestId("file-trust-denied");
    expect(calm.getAttribute("role")).toBe("status");
    expect(calm.textContent).toContain("You chose not to open this file.");
    expect(calm.textContent).toContain(
      "Hylla will not open paper.pdf until you say you trust it.",
    );
    expect(within(open).queryByRole("alert")).toBeNull();
    expect(within(open).queryByTestId("file-trust-prompt")).toBeNull();
    expect(onOpenFile).not.toHaveBeenCalled();

    // The way back.
    fireEvent.click(within(calm).getByRole("button", { name: "Decide again" }));
    const prompt = await within(open).findByTestId("file-trust-prompt");
    expect(prompt.getAttribute("data-trust-state")).toBe("denied");
    fireEvent.click(
      within(open).getByRole("button", { name: "Trust folder and open" }),
    );
    await waitFor(() =>
      expect(onOpenFile).toHaveBeenCalledWith(
        "/Users/dev/papers/paper.pdf",
        expect.objectContaining({ mediaType: "application/pdf" }),
      ),
    );
    expect(desktop.saves()[1].args).toEqual({
      attachmentId: PAPER.attachment_id,
      decision: "trusted",
    });
  });

  it("asks again, saying the file changed, when its content is not what was decided on", async () => {
    gatedDesktop({ [PAPER.attachment_id]: "changed" });
    panel();
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const open = await screen.findByTestId("card-file-open");
    const prompt = await within(open).findByTestId("file-trust-prompt");
    expect(prompt.getAttribute("data-trust-state")).toBe("changed");
    expect(
      document.getElementById(open.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe(
      "This file changed since you last decided. So Hylla asks again. Open it only if you trust where it came from.",
    );
  });

  it("an answer that could not be saved is an alert, and the question stays", async () => {
    const desktop = gatedDesktop();
    desktop.failNextSave("settings.db locked");
    const { onOpenFile } = panel();
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const open = await screen.findByTestId("card-file-open");
    const allow = await within(open).findByRole("button", {
      name: "Trust folder and open",
    });
    fireEvent.click(allow);
    const alert = await within(open).findByTestId("file-trust-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("settings.db locked");
    expect(onOpenFile).not.toHaveBeenCalled();
    // Still a question, and it can be answered.
    await waitFor(() =>
      expect(allow.getAttribute("aria-disabled")).toBe("false"),
    );
    fireEvent.click(allow);
    await waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(1));
  });

  it("leaves a thumbnail empty until its image is trusted, then shows it", async () => {
    gatedDesktop();
    const { onOpenFile } = panel();
    const thumb = screen.getByRole("button", {
      name: "Open linked file shot.png",
    });
    await within(thumb).findByText("Not opened yet");
    expect(thumb.querySelector("img")).toBeNull();
    expect(minted).toHaveLength(0);

    fireEvent.click(thumb);
    const open = await screen.findByTestId("card-file-open");
    fireEvent.click(
      await within(open).findByRole("button", {
        name: "Trust folder and open",
      }),
    );
    await waitFor(() =>
      expect(onOpenFile).toHaveBeenCalledWith(
        "/Users/dev/papers/shot.png",
        expect.objectContaining({ mediaType: "image/png" }),
      ),
    );
    await waitFor(() => expect(thumb.querySelector("img")).toBeTruthy());
    // The other image was not answered for, so it stays empty.
    expect(
      within(
        screen.getByRole("button", { name: "Open linked file detail.png" }),
      ).getByText("Not opened yet"),
    ).toBeTruthy();
  });
});

// jsdom has no layout engine, so no box here has a real position. What it can
// judge is the CSS the rendered classes compile to, read through Tailwind's
// own compiler: if that CSS lets the window scroll, or lets the facts push the
// footer out, the answers can leave the screen in a small window.
describe("the answers to the question stay on screen", () => {
  let compile: (token: string) => string | null;
  beforeAll(async () => {
    const design = await loadAppDesign();
    compile = (token) => design.candidatesToCss([token])[0];
  }, 60_000);

  /** Every declaration in the token's own rule, at any nesting depth. */
  function declared(token: string): [string, string][] {
    const css = compile(token);
    if (css === null) return [];
    const out: [string, string][] = [];
    let depth = 0;
    for (const raw of css.split("\n")) {
      const line = raw.trim();
      if (line.endsWith("{")) depth++;
      else if (line === "}") {
        depth--;
        if (depth === 0) break;
      } else if (depth > 0 && line.endsWith(";")) {
        const colon = line.indexOf(":");
        out.push([line.slice(0, colon).trim(), line.slice(colon + 1, -1)]);
      }
    }
    return out.map(([p, v]) => [p, v.trim()]);
  }

  const hasVariant = (token: string) =>
    token.replace(/\[[^\]]*\]/g, "").includes(":");

  /** One element's value for each property it sets with no variant. */
  function layout(el: Element) {
    const base = new Map<string, string>();
    for (const token of el.classList) {
      if (hasVariant(token)) continue;
      for (const [prop, value] of declared(token)) base.set(prop, value);
    }
    const overflowY = base.get("overflow-y") ?? base.get("overflow");
    return {
      get: (p: string) => base.get(p),
      scrolls: overflowY === "auto" || overflowY === "scroll",
    };
  }

  it("scrolls only the facts, never the window or the answers", async () => {
    gatedDesktop();
    panel();
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const open = await screen.findByTestId("card-file-open");
    const body = await within(open).findByTestId("file-trust-prompt");
    const deny = within(open).getByRole("button", { name: "Don't open" });
    const footer = [...open.children].find((c) => c.contains(deny));
    const window = layout(open);
    // The height is cut down to a whole pixel: a fractional one leaves the
    // footer a fraction of a pixel past the edge of what scrolls it.
    expect([
      window.get("display"),
      window.get("flex-direction"),
      window.scrolls,
      window.get("max-height"),
    ]).toEqual(["flex", "column", false, "round(down, 92vh, 1px)"]);
    expect(body.parentElement).toBe(open);
    expect(layout(body).scrolls).toBe(true);
    expect(footer).toBeDefined();
    expect(footer === body || body.contains(deny)).toBe(false);
    expect(footer && layout(footer).get("flex-shrink")).toBe("0");
  });
});
