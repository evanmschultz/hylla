// @vitest-environment jsdom

import {
  type AttachmentTrust,
  type HyllaClient,
  HyllaClientError,
  type KanbanAttachment,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { MobileShell } from "@/mobile/MobileShell";
import { loadAppDesign } from "@/styles/tailwindDesign";
import {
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
  NOT_SHOWN,
} from "./Attachments";
import { attachmentCount } from "./board";
import { KanbanBoardView } from "./KanbanBoardView";
import { KanbanCardDetail } from "./KanbanCardDetail";
import type { PdfDocument } from "./pdf/pdfEngine";

// pdf.js needs a real canvas and a worker, which jsdom has neither of; the
// real engine is driven in Playwright. Here the viewer's own wiring is tested.
const pdfEngine = vi.hoisted(() => ({ openPdf: vi.fn() }));
vi.mock("./pdf/pdfEngine", async (original) => ({
  ...(await original<typeof import("./pdf/pdfEngine")>()),
  openPdf: pdfEngine.openPdf,
}));

function fakeDocument(pageCount: number): PdfDocument {
  return {
    pageCount,
    page: async () => ({
      width: 600,
      height: 800,
      draw: () => ({ done: Promise.resolve(), cancel: () => {} }),
    }),
    close: () => {},
  };
}

afterEach(cleanup);
afterEach(() => pdfEngine.openPdf.mockReset());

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

const SHOT = file("a1", "shot.png", "image/png");
const NOTES = file("a2", "notes.md", "text/markdown");
const ZIP = file("a3", "bundle.zip", "application/zip");
const ON_COMMENT = file("a4", "detail.png", "image/png");
const PAPER = file("a5", "paper.pdf", "application/pdf");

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

function panel(attachmentRead: HyllaClient["attachmentRead"]) {
  const client = { attachmentRead } as unknown as HyllaClient;
  render(
    <KanbanCardDetail
      card={boardCard()}
      client={client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
    />,
  );
  return client;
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

const bytes = (text: string) =>
  new TextEncoder().encode(text).buffer as ArrayBuffer;

/** A changed-file refusal as the desktop sends it: short words, path in `detail`. */
function desktopRefusal(name: string): HyllaClientError {
  const error = `The file ${name} changed after it was attached. Attach it again to share the new version.`;
  return new HyllaClientError("tauri", error, {
    body: {
      error,
      detail: `the attached file /Users/dev/Desktop/${name} changed since it was attached; attach it again to share the new version`,
    },
  });
}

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
    expect(attachmentView("application/x-apple-diskimage")).toBe("other");
    expect(formatSize(2048)).toBe("2.0 KB");
  });

  it("shows image thumbnails and file chips, and opens an image in the viewer", async () => {
    const read = vi.fn(async (_id: string) => bytes("png"));
    panel(read);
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

    fireEvent.click(thumb);
    const viewer = await screen.findByTestId("attachment-viewer");
    const img = await within(viewer).findByRole("img", { name: "shot.png" });
    expect(img.getAttribute("src")).toMatch(/^blob:/);
    // The thumbnail read once; the viewer reads afresh.
    expect(
      read.mock.calls.filter(([id]) => id === SHOT.attachment_id),
    ).toHaveLength(2);

    fireEvent.click(
      within(viewer).getByRole("button", { name: "Back to card" }),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    // The viewer has no Radix trigger, so without this focus falls to the body.
    expect(document.activeElement).toBe(thumb);
  });

  it("returns focus to the file that opened the viewer when Escape closes it", async () => {
    panel(vi.fn(async () => bytes("# Notes")));
    const chip = screen.getByRole("button", {
      name: "Open linked file notes.md, 2.0 KB",
    });
    fireEvent.click(chip);
    const viewer = await screen.findByTestId("attachment-viewer");
    await within(viewer).findByTestId("attachment-text");
    fireEvent.keyDown(viewer, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    expect(document.activeElement).toBe(chip);
  });

  it("shows text in place and refuses any other type without reading or opening it", async () => {
    const read = vi.fn(async (_id: string) => bytes("# Notes\nplain words"));
    panel(read);
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file notes.md, 2.0 KB" }),
    );
    const text = await screen.findByTestId("attachment-text");
    expect(text.textContent).toBe("# Notes\nplain words");
    fireEvent.click(screen.getByRole("button", { name: "Back to card" }));
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );

    fireEvent.click(
      screen.getByRole("button", {
        name: "Open linked file bundle.zip, 2.0 KB",
      }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const alert = await within(viewer).findByRole("alert");
    expect(alert.textContent).toContain(NOT_SHOWN);
    // The only button is the way back: nothing hands the file to an app.
    expect(
      within(viewer)
        .getAllByRole("button")
        .map((b) => b.textContent?.trim()),
    ).toEqual(expect.not.arrayContaining(["Open with its app"]));
    expect(
      read.mock.calls.filter(([id]) => id === ZIP.attachment_id),
    ).toHaveLength(0);
  });

  // The same viewer on both builds: the bytes of the linked file, read by id
  // through the one attachment read, shown in Hylla, and handed to nothing else.
  it.each([
    ["desktop", "development"],
    ["phone", "mobile"],
  ])("shows a PDF in Hylla's own viewer on the %s, from the bytes it read", async (_where, mode) => {
    vi.stubEnv("MODE", mode);
    try {
      const pdf = bytes("%PDF-1.7 the paper");
      const read = vi.fn(async (_id: string) => pdf);
      pdfEngine.openPdf.mockResolvedValue(fakeDocument(3));
      panel(read);
      // The card's image thumbnails mint theirs first; the PDF adds none.
      await waitFor(() => expect(minted).toHaveLength(2));
      fireEvent.click(
        screen.getByRole("button", {
          name: "Open linked file paper.pdf, 2.0 KB",
        }),
      );
      const viewer = await screen.findByTestId("attachment-viewer");
      await within(viewer).findByTestId("attachment-pdf");
      // The count sits above the region that scrolls, never inside it.
      expect(
        within(
          within(viewer).getByTestId("attachment-viewer-controls"),
        ).getByTestId("pdf-page-count").textContent,
      ).toBe("Page 1 of 3");
      expect(
        read.mock.calls.filter(([id]) => id === PAPER.attachment_id),
      ).toEqual([[PAPER.attachment_id, PAPER.size]]);
      expect(pdfEngine.openPdf.mock.calls).toEqual([[pdf]]);
      // Nothing leaves Hylla: no frame, no blob URL, no way out to another app.
      expect(document.querySelector("iframe, embed, object")).toBeNull();
      expect(minted).toHaveLength(2);
      expect(
        within(viewer)
          .getAllByRole("button")
          .map((b) => b.getAttribute("aria-label") ?? b.textContent?.trim()),
      ).toEqual(["Zoom out", "Zoom in", "Fit width", "Back to card", "Close"]);

      fireEvent.click(
        within(viewer).getByRole("button", { name: "Back to card" }),
      );
      await waitFor(() =>
        expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
      );
      expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("says in plain words when a PDF is over the size limit, and opens no engine", async () => {
    const message =
      'The file paper.pdf is over the 1.0 KB limit for board files. To read it, raise "Largest attachment" in Hylla\'s Settings on your computer.';
    panel(vi.fn(async () => Promise.reject(new Error(message))));
    fireEvent.click(
      screen.getByRole("button", {
        name: "Open linked file paper.pdf, 2.0 KB",
      }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const alert = await within(viewer).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain(message);
    expect(alert.textContent).not.toContain("does not open PDF");
    expect(pdfEngine.openPdf).not.toHaveBeenCalled();
  });

  it("says a file changed on the next view, without reopening the card", async () => {
    let changed = false;
    panel(
      vi.fn(async () =>
        changed ? Promise.reject(desktopRefusal("notes.md")) : bytes("first"),
      ),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file notes.md, 2.0 KB" }),
    );
    expect((await screen.findByTestId("attachment-text")).textContent).toBe(
      "first",
    );
    fireEvent.click(screen.getByRole("button", { name: "Back to card" }));
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );

    changed = true;
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file notes.md, 2.0 KB" }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const alert = await within(viewer).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain(
      "The file notes.md changed after it was attached.",
    );
    expect(within(viewer).queryByTestId("attachment-text")).toBeNull();
  });

  it("names a refused file by its name, and shows its path only behind More", async () => {
    panel(vi.fn(async () => Promise.reject(desktopRefusal("shot.png"))));
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const alert = await within(viewer).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    const more = within(alert).getByTestId(
      "attachment-refusal-more",
    ) as HTMLDetailsElement;
    // Everything outside "More" is the short sentence, with no path in it.
    const outside = alert.cloneNode(true) as HTMLElement;
    outside.querySelector('[data-testid="attachment-refusal-more"]')?.remove();
    const shown = outside.textContent ?? "";
    expect(shown).toContain(
      "The file shot.png changed after it was attached. Attach it again to share the new version.",
    );
    expect(shown).not.toContain("/");
    expect(more.open).toBe(false);
    expect(more.textContent).toContain("/Users/dev/Desktop/shot.png");
    // The summary is inline-flex, which hides the native marker, so a
    // chevron must show that More opens.
    const summary = more.querySelector("summary");
    const chevron = within(more).getByTestId("attachment-refusal-more-chevron");
    expect(summary?.contains(chevron)).toBe(true);
    expect(chevron.getAttribute("aria-hidden")).toBe("true");
    fireEvent.click(within(more).getByText("More"));
    expect(more.open).toBe(true);
  });

  it("keeps Back to card outside the part that scrolls", async () => {
    panel(vi.fn(async () => bytes("png")));
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const body = within(viewer).getByTestId("attachment-viewer-body");
    await within(body).findByRole("img", { name: "shot.png" });
    const back = within(viewer).getByRole("button", { name: "Back to card" });
    expect(body.contains(back)).toBe(false);
    expect(viewer.contains(back)).toBe(true);
  });

  it("says every file is a link, in words and with a link icon", () => {
    panel(vi.fn(async () => bytes("png")));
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

  it("names the viewer's file as a link to the desktop", async () => {
    panel(vi.fn(async () => bytes("png")));
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const description = document.getElementById(
      viewer.getAttribute("aria-describedby") ?? "",
    );
    expect(description?.textContent).toBe(
      "Linked file on the desktop · image/png · 2.0 KB",
    );
  });

  it("badges a board card with how many linked files it holds", () => {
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
    const button = screen.getByRole("button", {
      name: "Open Screenshots, 5 linked files",
    });
    const badge = within(button).getByTestId("kanban-card-files");
    expect(badge.textContent).toBe("5 linked files");
    expect(
      badge.querySelector('[data-testid="attachment-link-icon"]'),
    ).toBeTruthy();
  });

  it("on the phone, a swipe in from the left edge closes the viewer, then the card", async () => {
    const onClose = vi.fn();
    const client = {
      attachmentRead: vi.fn(async () => bytes("png")),
    } as unknown as HyllaClient;
    render(
      <MobileShell>
        <KanbanCardDetail
          card={boardCard()}
          client={client}
          onAnswered={vi.fn()}
          onClose={onClose}
          onDeleted={vi.fn()}
        />
      </MobileShell>,
    );
    const thumb = screen.getByRole("button", {
      name: "Open linked file shot.png",
    });
    fireEvent.click(thumb);
    await screen.findByTestId("attachment-viewer");

    edgeSwipe();
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    // Back lands on exactly the screen before: the card, on the file.
    expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(thumb);

    edgeSwipe();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("releases a viewed image as soon as its viewer closes, not when the card does", async () => {
    panel(vi.fn(async () => bytes("png")));
    const thumb = screen.getByRole("button", {
      name: "Open linked file shot.png",
    });
    await waitFor(() => expect(thumb.querySelector("img")).toBeTruthy());
    const thumbnails = new Set(minted);
    for (let i = 0; i < 3; i++) {
      fireEvent.click(thumb);
      const viewer = await screen.findByTestId("attachment-viewer");
      const img = await within(viewer).findByRole("img", { name: "shot.png" });
      const shown = img.getAttribute("src") ?? "";
      expect(thumbnails.has(shown)).toBe(false);
      fireEvent.click(
        within(viewer).getByRole("button", { name: "Back to card" }),
      );
      await waitFor(() =>
        expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
      );
      expect(revoked).toContain(shown);
    }
    // The card is still open, so its thumbnails stay.
    expect(revoked.filter((u) => thumbnails.has(u))).toEqual([]);
  });

  it("under StrictMode, shows a live image and releases every read the viewer made", async () => {
    const client = {
      attachmentRead: vi.fn(async () => bytes("png")),
    } as unknown as HyllaClient;
    render(
      <StrictMode>
        <KanbanCardDetail
          card={boardCard()}
          client={client}
          onAnswered={vi.fn()}
          onClose={vi.fn()}
          onDeleted={vi.fn()}
        />
      </StrictMode>,
    );
    const thumb = screen.getByRole("button", {
      name: "Open linked file shot.png",
    });
    await waitFor(() => expect(thumb.querySelector("img")).toBeTruthy());
    const thumbnails = new Set(minted);
    fireEvent.click(thumb);
    const viewer = await screen.findByTestId("attachment-viewer");
    const img = await within(viewer).findByRole("img", { name: "shot.png" });
    // Whatever StrictMode's throwaway mount read, the image on show is live.
    await waitFor(() =>
      expect(minted.filter((u) => !thumbnails.has(u)).length).toBeGreaterThan(
        0,
      ),
    );
    expect(revoked).not.toContain(img.getAttribute("src"));
    fireEvent.click(
      within(viewer).getByRole("button", { name: "Back to card" }),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    await waitFor(() =>
      expect(revoked.sort()).toEqual(
        minted.filter((u) => !thumbnails.has(u)).sort(),
      ),
    );
  });

  it("keeps every file in the Tab order, in the order they are shown", () => {
    panel(vi.fn(async () => bytes("png")));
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
    panel(vi.fn(async () => bytes("png")));
    await waitFor(() => expect(minted.length).toBeGreaterThan(0));
    cleanup();
    expect(revoked.sort()).toEqual([...minted].sort());
  });
});

/** What the desktop knows about `a`, as it rides a held-back read. */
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
  };
}

/**
 * A desktop that holds every file back until the person trusts it, as the
 * real one does: an untrusted read rejects with the file's facts and no
 * bytes. `start` is each file's state before the card opens.
 */
function gatedDesktop(start: Record<string, AttachmentTrust["state"]> = {}) {
  const all = [SHOT, NOTES, ZIP, ON_COMMENT, PAPER];
  const states = new Map(Object.entries(start));
  const stateOf = (id: string) => states.get(id) ?? "unknown";
  const attachmentRead = vi.fn(async (id: string, _size: number) => {
    const a = all.find((f) => f.attachment_id === id);
    if (a === undefined) throw new Error(`no such file ${id}`);
    const state = stateOf(id);
    if (state !== "trusted") {
      const error = `The file ${a.file_name} has not been opened before. Hylla asks first.`;
      throw new HyllaClientError("tauri", error, {
        body: { error, trust: facts(a, state) },
      });
    }
    return bytes(`bytes of ${a.file_name}`);
  });
  const attachmentTrustSet = vi.fn(
    async (id: string, decision: "trusted" | "denied") => {
      const a = all.find((f) => f.attachment_id === id);
      if (a === undefined) throw new Error(`no such file ${id}`);
      states.set(id, decision);
      return facts(a, decision);
    },
  );
  return { attachmentRead, attachmentTrustSet };
}

function gatedPanel(desktop: ReturnType<typeof gatedDesktop>) {
  render(
    <KanbanCardDetail
      card={boardCard()}
      client={desktop as unknown as HyllaClient}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
    />,
  );
}

const PAPER_CHIP = "Open linked file paper.pdf, 2.0 KB";

describe("trust this file?", () => {
  // The same question on both builds: the phone asks over its link.
  it.each([
    ["desktop", "development"],
    ["phone", "mobile"],
  ])("asks before a PDF opens on the %s, shows what Hylla knows, and puts nothing of the file on the page", async (_where, mode) => {
    vi.stubEnv("MODE", mode);
    try {
      const desktop = gatedDesktop();
      pdfEngine.openPdf.mockResolvedValue(fakeDocument(3));
      gatedPanel(desktop);
      fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
      const viewer = await screen.findByTestId("attachment-viewer");
      const prompt = await within(viewer).findByTestId("file-trust-prompt");

      expect(viewer.getAttribute("data-mode")).toBe("ask");
      expect(
        within(viewer).getByRole("heading", { name: "Trust this file?" }),
      ).toBeTruthy();
      expect(
        document.getElementById(viewer.getAttribute("aria-describedby") ?? "")
          ?.textContent,
      ).toBe(
        "Hylla has not opened this file before. Open it only if you trust where it came from.",
      );
      // Every fact, as a labelled pair.
      const pairs = [
        ...within(prompt)
          .getByTestId("file-trust-facts")
          .querySelectorAll("dt"),
      ].map((dt) => [dt.textContent, dt.nextElementSibling?.textContent]);
      expect(pairs).toEqual([
        ["File", "paper.pdf"],
        ["Where it is", "/Users/dev/papers/paper.pdf"],
        ["Size and type", "2.0 KB · PDF (application/pdf)"],
        ["Attached by", "research-agent"],
        ["Attached to", "the card “Screenshots”"],
      ]);
      expect(prompt.textContent).toContain(
        "Hylla cannot make a bad file safe.",
      );
      // Where the answer is changed: the phone's Settings has no trust list.
      expect(
        within(prompt).getByTestId("file-trust-remembered").textContent,
      ).toBe(
        `Hylla remembers your answer for this file. If the file changes, it asks again. ${
          mode === "mobile"
            ? "Change your answer in Hylla's Settings on your computer."
            : "Change your answer in Settings > Trusted folders."
        }`,
      );

      // Nothing of the file: no engine, no page, no file region, no frame.
      expect(pdfEngine.openPdf).not.toHaveBeenCalled();
      expect(within(viewer).queryByTestId("attachment-pdf")).toBeNull();
      expect(within(viewer).queryByTestId("attachment-viewer-body")).toBeNull();
      expect(
        document.querySelector("iframe, embed, object, canvas"),
      ).toBeNull();
      // A question, not a failure.
      expect(within(viewer).queryByRole("alert")).toBeNull();

      // Two answers, the safe one holding focus; Close leaves it undecided.
      expect(
        within(viewer)
          .getAllByRole("button")
          .map((b) => b.textContent?.trim()),
      ).toEqual(["Don't open", "Trust and open", "Close"]);
      const deny = within(viewer).getByRole("button", { name: "Don't open" });
      expect(document.activeElement).toBe(deny);
      // It shows that it holds focus, though no key moved focus there.
      expect(deny.hasAttribute("data-focus-ring")).toBe(true);
      // Both are touch-size. The safe answer is the filled one; opening the
      // file, which stacks above it on a phone, is outlined.
      expect(
        within(viewer)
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
      expect(desktop.attachmentTrustSet).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("explains why it asks, closed until opened, and ends by asking for help", async () => {
    gatedPanel(gatedDesktop());
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const why = (await screen.findByTestId(
      "file-trust-why",
    )) as HTMLDetailsElement;
    expect(why.open).toBe(false);
    const summary = why.querySelector("summary");
    expect(summary?.textContent).toBe("Why does Hylla ask?");
    expect(summary?.className.split(/\s+/)).toContain("min-h-11");
    expect([...why.querySelectorAll("li")].map((li) => li.textContent)).toEqual(
      [
        "A file can carry code that attacks the program that opens it.",
        "Hylla opens this file inside the app, with pdf.js, its PDF viewer.",
        "Hylla does not run scripts that are inside a PDF.",
        "A bug in the viewer could still let a bad file do harm.",
        "Hylla does not put the viewer in a sandbox yet.",
        "So Hylla does not open a file until you say you trust it.",
      ],
    );
    // The last thing it says.
    expect(why.lastElementChild?.textContent).toBe(
      "Know how to make this safe for any file? Help build it at github.com/evanmschultz/hylla.",
    );
    // Plain text: the repository is not public, so no link leads nowhere.
    expect(why.querySelector("a")).toBeNull();
    fireEvent.click(within(why).getByText("Why does Hylla ask?"));
    expect(why.open).toBe(true);
  });

  it("says how an image and a text file are opened, with no PDF line", async () => {
    gatedPanel(gatedDesktop());
    const lines = async (name: string) => {
      fireEvent.click(screen.getByRole("button", { name }));
      const why = await screen.findByTestId("file-trust-why");
      const text = [...why.querySelectorAll("li")].map((li) => li.textContent);
      fireEvent.keyDown(screen.getByTestId("attachment-viewer"), {
        key: "Escape",
      });
      await waitFor(() =>
        expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
      );
      return text;
    };
    const image = await lines("Open linked file shot.png");
    expect(image[1]).toBe(
      "Hylla opens this file inside the app, with its image viewer.",
    );
    const text = await lines("Open linked file notes.md, 2.0 KB");
    expect(text[1]).toBe(
      "Hylla shows this file inside the app, as plain text.",
    );
    for (const said of [image, text]) {
      expect(said).toHaveLength(5);
      expect(said.join(" ")).not.toContain("PDF");
    }
  });

  it("Escape answers nothing: the file stays unopened and is asked about again", async () => {
    const desktop = gatedDesktop();
    gatedPanel(desktop);
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    const viewer = await screen.findByTestId("attachment-viewer");
    await within(viewer).findByTestId("file-trust-prompt");
    fireEvent.keyDown(viewer, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    expect(desktop.attachmentTrustSet).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(chip);
    fireEvent.click(chip);
    expect(
      (await screen.findByTestId("file-trust-prompt")).getAttribute(
        "data-trust-state",
      ),
    ).toBe("unknown");
  });

  it("Trust and open saves the answer once, opens the file, and does not ask again", async () => {
    const desktop = gatedDesktop();
    pdfEngine.openPdf.mockResolvedValue(fakeDocument(3));
    gatedPanel(desktop);
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    const viewer = await screen.findByTestId("attachment-viewer");
    const allow = await within(viewer).findByRole("button", {
      name: "Trust and open",
    });
    // A double press lands before the buttons show as waiting.
    fireEvent.click(allow);
    fireEvent.click(allow);
    await within(viewer).findByTestId("attachment-pdf");
    expect(desktop.attachmentTrustSet.mock.calls).toEqual([
      [PAPER.attachment_id, "trusted"],
    ]);
    expect(viewer.getAttribute("data-mode")).toBe("file");
    expect(within(viewer).queryByTestId("file-trust-prompt")).toBeNull();
    expect(pdfEngine.openPdf).toHaveBeenCalledTimes(1);

    fireEvent.click(
      within(viewer).getByRole("button", { name: "Back to card" }),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    fireEvent.click(chip);
    await within(await screen.findByTestId("attachment-viewer")).findByTestId(
      "attachment-pdf",
    );
    expect(screen.queryByTestId("file-trust-prompt")).toBeNull();
    expect(desktop.attachmentTrustSet).toHaveBeenCalledTimes(1);
  });

  it("Don't open is kept: the file says so calmly, and can be decided again", async () => {
    const desktop = gatedDesktop();
    pdfEngine.openPdf.mockResolvedValue(fakeDocument(3));
    gatedPanel(desktop);
    const chip = screen.getByRole("button", { name: PAPER_CHIP });
    fireEvent.click(chip);
    fireEvent.click(await screen.findByRole("button", { name: "Don't open" }));
    await waitFor(() =>
      expect(screen.queryByTestId("attachment-viewer")).toBeNull(),
    );
    expect(desktop.attachmentTrustSet.mock.calls).toEqual([
      [PAPER.attachment_id, "denied"],
    ]);
    expect(document.activeElement).toBe(chip);

    // Opened again, it does not ask and it does not open.
    fireEvent.click(chip);
    const viewer = await screen.findByTestId("attachment-viewer");
    const calm = await within(viewer).findByTestId("file-trust-denied");
    expect(calm.getAttribute("role")).toBe("status");
    expect(calm.textContent).toContain("You chose not to open this file.");
    expect(calm.textContent).toContain(
      "Hylla will not open paper.pdf until you say you trust it.",
    );
    expect(within(viewer).queryByRole("alert")).toBeNull();
    expect(within(viewer).queryByTestId("file-trust-prompt")).toBeNull();
    expect(pdfEngine.openPdf).not.toHaveBeenCalled();
    within(viewer).getByRole("button", { name: "Back to card" });

    // The way back.
    fireEvent.click(within(calm).getByRole("button", { name: "Decide again" }));
    const prompt = await within(viewer).findByTestId("file-trust-prompt");
    expect(prompt.getAttribute("data-trust-state")).toBe("denied");
    expect(
      document.getElementById(viewer.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe(
      "You chose not to open this file. You can change that here. Open it only if you trust where it came from.",
    );
    fireEvent.click(
      within(viewer).getByRole("button", { name: "Trust and open" }),
    );
    await within(viewer).findByTestId("attachment-pdf");
    expect(desktop.attachmentTrustSet.mock.calls[1]).toEqual([
      PAPER.attachment_id,
      "trusted",
    ]);
  });

  it("asks again, saying the file changed, when its content is not what was decided on", async () => {
    gatedPanel(gatedDesktop({ [PAPER.attachment_id]: "changed" }));
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const viewer = await screen.findByTestId("attachment-viewer");
    const prompt = await within(viewer).findByTestId("file-trust-prompt");
    expect(prompt.getAttribute("data-trust-state")).toBe("changed");
    expect(
      document.getElementById(viewer.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe(
      "This file changed since you last decided. So Hylla asks again. Open it only if you trust where it came from.",
    );
  });

  it("an answer that could not be saved is an alert, and the question stays", async () => {
    const desktop = gatedDesktop();
    desktop.attachmentTrustSet.mockRejectedValueOnce(
      new Error("settings.db locked"),
    );
    pdfEngine.openPdf.mockResolvedValue(fakeDocument(3));
    gatedPanel(desktop);
    fireEvent.click(screen.getByRole("button", { name: PAPER_CHIP }));
    const viewer = await screen.findByTestId("attachment-viewer");
    const allow = await within(viewer).findByRole("button", {
      name: "Trust and open",
    });
    fireEvent.click(allow);
    const alert = await within(viewer).findByTestId("file-trust-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("settings.db locked");
    expect(pdfEngine.openPdf).not.toHaveBeenCalled();
    // Still a question, and it can be answered.
    await waitFor(() =>
      expect(allow.getAttribute("aria-disabled")).toBe("false"),
    );
    fireEvent.click(allow);
    await within(viewer).findByTestId("attachment-pdf");
  });

  it("leaves a thumbnail empty until its image is trusted, then shows it", async () => {
    const desktop = gatedDesktop();
    gatedPanel(desktop);
    const thumb = screen.getByRole("button", {
      name: "Open linked file shot.png",
    });
    await within(thumb).findByText("Not opened yet");
    expect(thumb.querySelector("img")).toBeNull();
    expect(minted).toHaveLength(0);

    fireEvent.click(thumb);
    const viewer = await screen.findByTestId("attachment-viewer");
    fireEvent.click(
      await within(viewer).findByRole("button", { name: "Trust and open" }),
    );
    await within(viewer).findByRole("img", { name: "shot.png" });
    await waitFor(() => expect(thumb.querySelector("img")).toBeTruthy());
    // The other image was not answered for, so it stays empty. The open
    // viewer hides the card from the accessibility tree, hence `hidden`.
    expect(
      within(
        screen.getByRole("button", {
          name: "Open linked file detail.png",
          hidden: true,
        }),
      ).getByText("Not opened yet"),
    ).toBeTruthy();
  });
});

// jsdom has no layout engine, so no box here has a real position. What it can
// judge is the CSS the rendered classes compile to, read through Tailwind's
// own compiler: if that CSS lets the dialog scroll, or lets the file push the
// footer out, "Back to card" can leave the screen in a small window.
describe("the way out of the viewer stays on screen", () => {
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

  const SCROLL = ["overflow", "overflow-y"];
  const JUDGED = {
    dialog: [...SCROLL, "display", "flex-direction", "max-height", "height"],
    body: [...SCROLL, "flex", "flex-shrink"],
    footer: [...SCROLL, "flex", "flex-shrink", "min-height", "max-height"],
    "footer part": SCROLL,
  };

  /**
   * One element's value for each property it sets with no variant. A
   * property set twice is refused: the cascade, not class order, would pick.
   * A variant that sets a judged property is refused too, since it could
   * undo the base at some width or state this test never renders.
   */
  function layout(el: Element, problems: string[], label: keyof typeof JUDGED) {
    const base = new Map<string, string>();
    for (const token of el.classList) {
      for (const [prop, value] of declared(token)) {
        if (hasVariant(token)) {
          if (JUDGED[label].includes(prop)) {
            problems.push(`${label}: ${token} sets ${prop}`);
          }
          continue;
        }
        const held = base.get(prop);
        if (
          JUDGED[label].includes(prop) &&
          held !== undefined &&
          held !== value
        ) {
          problems.push(`${label}: ${prop} is both ${held} and ${value}`);
        }
        base.set(prop, value);
      }
    }
    const overflowY = base.get("overflow-y") ?? base.get("overflow");
    const flex = base.get("flex");
    const shrink =
      base.get("flex-shrink") ??
      (flex === undefined || flex === "auto" || flex === "initial"
        ? "1"
        : flex === "none"
          ? "0"
          : (flex.split(/\s+/)[1] ?? "1"));
    return {
      get: (p: string) => base.get(p),
      scrolls: overflowY === "auto" || overflowY === "scroll",
      clips: overflowY === "hidden" || overflowY === "clip",
      shrink,
    };
  }

  /** Why "Back to card" could leave the screen; empty when it cannot. */
  function wayOutProblems(dialog: HTMLElement, body: HTMLElement): string[] {
    const problems: string[] = [];
    const back = within(dialog).getByRole("button", { name: "Back to card" });
    const d = layout(dialog, problems, "dialog");
    if (d.get("display") !== "flex" || d.get("flex-direction") !== "column") {
      problems.push("dialog: not a flex column, so the file cannot shrink");
    }
    if (d.scrolls) problems.push("dialog: scrolls, taking the footer with it");
    const cap = /^(\d+(?:\.\d+)?)[dsl]?vh$/.exec(d.get("max-height") ?? "");
    if (cap === null || Number(cap[1]) > 100) {
      problems.push(`dialog: max-height ${d.get("max-height")} is not in view`);
    }
    if (d.get("height") !== undefined) {
      problems.push(`dialog: a fixed height ${d.get("height")}`);
    }

    if (body.parentElement !== dialog) {
      problems.push("body: not a direct part of the dialog");
    }
    const b = layout(body, problems, "body");
    if (!b.scrolls) problems.push("body: does not scroll, so it pushes");
    if (b.shrink === "0") problems.push("body: cannot shrink");

    const footer = [...dialog.children].find((c) => c.contains(back));
    if (footer === undefined || footer === body || body.contains(back)) {
      problems.push("Back to card: inside the part that scrolls");
      return problems;
    }
    const f = layout(footer, problems, "footer");
    if (f.scrolls) problems.push("footer: scrolls");
    const holdsItsHeight =
      f.shrink === "0" ||
      (f.get("min-height") === undefined && !f.clips && !f.scrolls);
    if (!holdsItsHeight) problems.push("footer: can shrink under its button");
    for (
      let el = back.parentElement;
      el && el !== footer;
      el = el.parentElement
    ) {
      if (layout(el, problems, "footer part").scrolls) {
        problems.push("footer part: scrolls");
      }
    }
    return problems;
  }

  it("can tell a viewer whose footer scrolls away", () => {
    // The layout the viewer had when Back to card fell below a small window.
    render(
      <div
        data-testid="old-viewer"
        className="grid max-h-[92vh] w-full gap-6 overflow-y-auto p-6"
      >
        <div className="flex flex-col gap-1.5">title</div>
        <section data-testid="old-body" className="rounded-md">
          file
        </section>
        <div className="flex flex-col-reverse gap-2">
          <button type="button">Back to card</button>
        </div>
      </div>,
    );
    const problems = wayOutProblems(
      screen.getByTestId("old-viewer"),
      screen.getByTestId("old-body"),
    );
    expect(problems).toEqual(
      expect.arrayContaining([
        "dialog: not a flex column, so the file cannot shrink",
        "dialog: scrolls, taking the footer with it",
        "body: does not scroll, so it pushes",
      ]),
    );
  });

  it("keeps Back to card on screen however large the file is", async () => {
    panel(vi.fn(async () => bytes("png")));
    fireEvent.click(
      screen.getByRole("button", { name: "Open linked file shot.png" }),
    );
    const viewer = await screen.findByTestId("attachment-viewer");
    const body = within(viewer).getByTestId("attachment-viewer-body");
    await within(body).findByRole("img", { name: "shot.png" });
    expect(wayOutProblems(viewer, body)).toEqual([]);
  });
});
