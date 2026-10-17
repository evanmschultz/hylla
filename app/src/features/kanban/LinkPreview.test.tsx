// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  AttachmentTrust,
  KanbanAttachment,
  KanbanBoard,
  KanbanFreeCard,
  KanbanLinkRead,
} from "@/lib/hylla";
import { forgetHovered } from "@/modules/markdown/linkSpace";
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
import { type Answer, desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock. Installed before any module loads.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  // jsdom lays nothing out: a scroll is a call, not a move.
  Element.prototype.scrollIntoView = () => {};
  // CodeMirror measures text with these; jsdom draws nothing.
  Range.prototype.getClientRects ??= () =>
    ({ length: 0, item: () => null }) as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect ??= () => new DOMRect();
});
afterEach(() => {
  cleanup();
  clearMocks();
  forgetHovered();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

/**
 * Space on a linked file previews its pinned lines (DL-644 item 6); a click or
 * Return opens the same pinned bytes full size, read-only, never today's file
 * from disk. A file the person has not trusted asks first, and no code is
 * drawn until they say yes (DL-420).
 */

const HERE = "hylla.work@main/card/here";
const FILE_ID = "hylla.work@main/attachment/src";
const COMMIT = "a1b2c3d4e5f6a7b8c9d0a1b2c3d4e5f6a7b8c9d0";
const TEXT = Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join("\n");
const BYTES = new TextEncoder().encode(TEXT);

const ATTACHMENT: KanbanAttachment = {
  attachment_id: FILE_ID,
  file_name: "attachment.rs",
  size: BYTES.byteLength,
  sha256: "0".repeat(64),
  media_type: "text/x-rust",
  author: "lead",
  pin: { kind: "commit", commit: COMMIT, branch: "main" },
};

const TRUST: AttachmentTrust = {
  attachment_id: FILE_ID,
  state: "unknown",
  file_name: "attachment.rs",
  path: "/Users/dev/project/src/attachment.rs",
  size: BYTES.byteLength,
  media_type: "text/x-rust",
  sha256: "0".repeat(64),
  attached_by: "builder-agent",
  attached_to: "comment",
  card_title: "Here",
  commit: COMMIT,
};

const PINNED: KanbanLinkRead = {
  outcome: "pinned",
  attachment: ATTACHMENT,
  changed: { state: "unchanged" },
  lines: 30,
  commit: COMMIT,
  branch: "main",
};

function board(): KanbanBoard {
  const card: KanbanFreeCard = {
    id: HERE,
    title: "Here",
    column: "backlog",
    branch: null,
    body: "The card.",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    attachments: [ATTACHMENT],
    comments: [
      {
        id: "hylla.work@main/comment/here-1",
        kind: "comment",
        author: "lead",
        body: "See [attachment.rs L3–5](./ref/r1) now.",
        links: [
          {
            key: "r1",
            target: {
              kind: "file",
              attachment_id: FILE_ID,
              lines: { start: 3, end: 5 },
            },
          },
        ],
      },
    ],
    questions: [],
    outcomes: [],
    writers: ["lead", "developer"],
  };
  return {
    columns: [{ name: "backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [card],
    person: "developer",
    recipients_default: ["lead"],
  };
}

/** A desktop that reads the linked file as `read` says, and counts reads. */
function linkedDesk(
  read: () => KanbanLinkRead = () => PINNED,
  more: Record<string, Answer> = {},
) {
  return desktop({
    hylla_kanban_board: () => board(),
    hylla_link_status: () => ({
      files: [
        {
          attachment_id: FILE_ID,
          trust_required: false,
          changed: { state: "unchanged" },
        },
      ],
    }),
    hylla_link_read: () => read(),
    hylla_attachment_read: ({ offset }) =>
      (offset as number) >= BYTES.byteLength
        ? new ArrayBuffer(0)
        : BYTES.slice().buffer,
    ...more,
  });
}

async function openHere(desk = linkedDesk()) {
  render(<KanbanPage client={desk.client} />);
  fireEvent.click(await screen.findByRole("button", { name: /^Open Here/ }));
  const panel = await screen.findByRole("region", { name: "Here" });
  const link = await within(panel).findByRole("link", {
    name: "attachment.rs L3–5",
  });
  return { panel, link, desk };
}

/** Space as the keyboard sends it; whether its default was taken. */
function space(on: Element, init: KeyboardEventInit = {}): boolean {
  return !fireEvent.keyDown(on, { key: " ", code: "Space", ...init });
}

const preview = () => screen.queryByTestId("link-preview");
const full = () => screen.queryByTestId("link-full-view");

async function previewRegion(): Promise<HTMLElement> {
  return screen.findByRole("region", {
    name: "Lines 3 to 5 of attachment.rs, highlighted",
  });
}

describe("Space on a focused linked file", () => {
  it("T6 and P1: opens one preview at the pinned lines, focus on the code, nothing else", async () => {
    const { link } = await openHere();
    link.focus();
    const scrolled = window.scrollY;
    expect(space(link)).toBe(true);
    const region = await previewRegion();
    expect(screen.getAllByTestId("link-preview")).toHaveLength(1);
    await waitFor(() => expect(document.activeElement).toBe(region));
    const marked = [...region.querySelectorAll("[data-linked-line]")].map((l) =>
      l.getAttribute("data-line"),
    );
    expect(marked).toEqual(["3", "4", "5"]);
    expect(region.textContent).toContain("line 4");
    expect(window.scrollY).toBe(scrolled);
    expect(full()).toBeNull();
    expect(screen.queryByTestId("card-file-open")).toBeNull();
  });

  it("P6 and T6: Space on the code closes it, and focus goes back to the link", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    const region = await previewRegion();
    expect(space(region)).toBe(true);
    await waitFor(() => expect(preview()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(link));
  });

  it("P2: the opening Space's keyup presses nothing", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    const region = await previewRegion();
    const taken = !fireEvent.keyUp(document.activeElement ?? region, {
      key: " ",
      code: "Space",
    });
    expect(taken).toBe(true);
    expect(preview()).not.toBeNull();
    expect(full()).toBeNull();
  });

  it("P3: a held Space keeps it open; the next fresh press closes it", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    const region = await previewRegion();
    for (let i = 0; i < 8; i++) {
      expect(space(region, { repeat: true })).toBe(true);
      expect(preview()).not.toBeNull();
    }
    space(region);
    await waitFor(() => expect(preview()).toBeNull());
  });

  it("P4: Space on Open full size is the button's own, and pressing it opens the full view", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    await previewRegion();
    const open = screen.getByRole("button", { name: "Open full size" });
    open.focus();
    expect(space(open)).toBe(false);
    expect(preview()).not.toBeNull();
    fireEvent.click(open);
    expect(await screen.findByTestId("link-full-view")).toBeTruthy();
    expect(preview()).toBeNull();
  });

  it("P5: Space on Close is the button's own; pressing it closes, focus back on the link", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    await previewRegion();
    const close = within(screen.getByTestId("link-preview")).getByRole(
      "button",
      { name: "Close" },
    );
    close.focus();
    expect(space(close)).toBe(false);
    fireEvent.click(close);
    await waitFor(() => expect(preview()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(link));
  });

  it("P7: Return on the code opens the full view; Esc there closes, focus back on the link", async () => {
    const { link } = await openHere();
    link.focus();
    space(link);
    const region = await previewRegion();
    fireEvent.keyDown(region, { key: "Enter", code: "Enter" });
    const view = await screen.findByTestId("link-full-view");
    expect(preview()).toBeNull();
    fireEvent.keyDown(view, { key: "Escape", code: "Escape" });
    await waitFor(() => expect(full()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(link));
  });
});

describe("Space on the file in the item's link row", () => {
  it("previews it as the link in the words does", async () => {
    const { panel } = await openHere();
    const row = within(panel).getByRole("list", {
      name: "Links in this comment",
    });
    const link = within(row).getByRole("link");
    link.focus();
    expect(space(link)).toBe(true);
    await previewRegion();
    space(await previewRegion());
    await waitFor(() => expect(preview()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(link));
  });
});

describe("Space with the pointer over a linked file and nothing focused", () => {
  it("T12: opens one preview", async () => {
    const { link } = await openHere();
    fireEvent.pointerOver(link);
    (document.activeElement as HTMLElement | null)?.blur();
    expect(space(document.body)).toBe(true);
    await previewRegion();
    expect(screen.getAllByTestId("link-preview")).toHaveLength(1);
  });

  it("P9: Space closes a hover-opened preview and does not open it again", async () => {
    const { link } = await openHere();
    fireEvent.pointerOver(link);
    (document.activeElement as HTMLElement | null)?.blur();
    space(document.body);
    const region = await previewRegion();
    expect(space(region)).toBe(true);
    await waitFor(() => expect(preview()).toBeNull());
    // Focus stays where it was before: on nothing.
    expect(document.activeElement).toBe(document.body);
    await new Promise((r) => setTimeout(r, 20));
    expect(preview()).toBeNull();
  });

  it("P10: a held Space after closing does not open it again", async () => {
    const { link } = await openHere();
    fireEvent.pointerOver(link);
    (document.activeElement as HTMLElement | null)?.blur();
    space(document.body);
    const region = await previewRegion();
    space(region);
    await waitFor(() => expect(preview()).toBeNull());
    expect(space(document.body, { repeat: true })).toBe(false);
    // The pointer did not move: the closed preview forgot it was there.
    expect(space(document.body)).toBe(false);
    expect(preview()).toBeNull();
  });
});

describe("a file not yet trusted", () => {
  const ask = (): KanbanLinkRead => ({
    outcome: "trust_required",
    trust: TRUST,
  });

  it("T7: Space on the focused link asks first, draws no code and reads no bytes", async () => {
    const desk = linkedDesk(ask);
    const { link } = await openHere(desk);
    link.focus();
    space(link);
    expect(await screen.findByText("Trust this file?")).toBeTruthy();
    const box = screen.getByTestId("link-preview");
    expect(box.querySelector("[data-linked-code]")).toBeNull();
    expect(box.textContent).not.toContain("line 4");
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByTestId("file-trust-deny"),
      ),
    );
    expect(desk.calls("hylla_attachment_read")).toEqual([]);
  });

  it("T7: hover and Space cannot skip it either", async () => {
    const desk = linkedDesk(ask);
    const { link } = await openHere(desk);
    fireEvent.pointerOver(link);
    (document.activeElement as HTMLElement | null)?.blur();
    space(document.body);
    expect(await screen.findByText("Trust this file?")).toBeTruthy();
    expect(
      screen.getByTestId("link-preview").querySelector("[data-linked-code]"),
    ).toBeNull();
    expect(desk.calls("hylla_attachment_read")).toEqual([]);
    // The opening Space's keyup cannot press "Don't open" for them.
    const deny = await screen.findByTestId("file-trust-deny");
    await waitFor(() => expect(document.activeElement).toBe(deny));
    expect(!fireEvent.keyUp(deny, { key: " ", code: "Space" })).toBe(true);
  });

  it("shows the commit the file is pinned to, and once trusted, the pinned lines", async () => {
    let trusted = false;
    const desk = linkedDesk(() => (trusted ? PINNED : ask()), {
      hylla_attachment_trust_set: ({ decision }) => {
        trusted = decision === "trusted";
        return { ...TRUST, state: decision };
      },
    });
    const { link } = await openHere(desk);
    link.focus();
    space(link);
    await screen.findByText("Trust this file?");
    expect(screen.getByTestId("file-trust-commit").textContent).toBe(COMMIT);
    fireEvent.click(screen.getByTestId("file-trust-allow"));
    const region = await previewRegion();
    expect(region.textContent).toContain("line 4");
    expect(desk.calls("hylla_attachment_trust_set")).toEqual([
      { attachmentId: FILE_ID, decision: "trusted" },
    ]);
  });

  it("T7: pressed, the full view asks first too, with no code", async () => {
    const desk = linkedDesk(ask);
    const { link } = await openHere(desk);
    fireEvent.click(link);
    const view = await screen.findByTestId("link-full-view");
    expect(await within(view).findByText("Trust this file?")).toBeTruthy();
    expect(view.querySelector(".cm-content")).toBeNull();
    expect(desk.calls("hylla_attachment_read")).toEqual([]);
  });
});

describe("pressing a linked file", () => {
  it("opens the pinned bytes full size and read-only, the lines marked, never the disk file", async () => {
    const opened = vi.fn();
    const desk = linkedDesk();
    render(<KanbanPage client={desk.client} onOpenFile={opened} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Open Here/ }));
    const panel = await screen.findByRole("region", { name: "Here" });
    fireEvent.click(
      await within(panel).findByRole("link", { name: "attachment.rs L3–5" }),
    );
    const view = await screen.findByTestId("link-full-view");
    await waitFor(() =>
      expect(view.querySelector(".cm-content")?.textContent).toContain(
        "line 30",
      ),
    );
    expect(view.querySelectorAll(".cm-linked-line")).toHaveLength(3);
    expect(view.textContent).toContain("As of commit a1b2c3d on main.");
    expect(preview()).toBeNull();
    expect(opened).not.toHaveBeenCalled();
  });

  it("says a change since the link, names the branch, and offers Open current", async () => {
    const opened = vi.fn();
    const desk = linkedDesk(
      () => ({ ...PINNED, changed: { state: "edited" } }),
      { hylla_attachment_trust: () => ({ ...TRUST, state: "trusted" }) },
    );
    render(<KanbanPage client={desk.client} onOpenFile={opened} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Open Here/ }));
    const panel = await screen.findByRole("region", { name: "Here" });
    fireEvent.click(
      await within(panel).findByRole("link", { name: "attachment.rs L3–5" }),
    );
    const view = await screen.findByTestId("link-full-view");
    expect(
      await within(view).findByText(
        "Changed since this link. Today's version on main differs.",
      ),
    ).toBeTruthy();
    fireEvent.click(within(view).getByRole("button", { name: "Open current" }));
    await waitFor(() => expect(opened).toHaveBeenCalledTimes(1));
    expect(opened.mock.calls[0]?.[0]).toBe(TRUST.path);
  });

  it("whose commit is gone says it cannot show the linked version, and draws no code", async () => {
    const desk = linkedDesk(() => ({
      outcome: "revision_unavailable",
      attachment: ATTACHMENT,
      commit: COMMIT,
      reason: "not_in_repo",
      detail: "object a1b2c3d not found",
    }));
    const { link } = await openHere(desk);
    fireEvent.click(link);
    const view = await screen.findByTestId("link-full-view");
    const alert = await within(view).findByRole("alert");
    expect(alert.textContent).toContain("Can't show the linked version");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(view.querySelector(".cm-content")).toBeNull();
    expect(desk.calls("hylla_attachment_read")).toEqual([]);
  });

  it("whose bytes changed refuses to show other lines", async () => {
    const desk = linkedDesk(() => ({
      outcome: "content_changed",
      attachment: { ...ATTACHMENT, pin: { kind: "content" } },
    }));
    const { link } = await openHere(desk);
    link.focus();
    space(link);
    const alert = await within(
      await screen.findByTestId("link-preview"),
    ).findByRole("alert");
    expect(alert.textContent).toContain(
      "The file changed since this link. Hylla will not show other lines in its place.",
    );
  });
});

describe("on the phone", () => {
  it("a tap opens the full screen view with lines wrapped, and Back returns to the link", async () => {
    vi.stubEnv("MODE", "mobile");
    const { link } = await openHere();
    fireEvent.click(link);
    const view = await screen.findByTestId("link-full-view");
    expect(view.getAttribute("data-full-screen")).toBe("");
    await waitFor(() =>
      expect(view.querySelector(".cm-lineWrapping")).not.toBeNull(),
    );
    // Each drawn line hangs at its own indent plus two.
    const hung = [...view.querySelectorAll<HTMLElement>(".cm-line")].map(
      (l) => l.dataset.hang,
    );
    expect(hung.length).toBeGreaterThan(0);
    expect(new Set(hung)).toEqual(new Set(["2"]));
    const unwrap = within(view).getByRole("button", { name: "Don't wrap" });
    fireEvent.click(unwrap);
    await waitFor(() =>
      expect(view.querySelector(".cm-lineWrapping")).toBeNull(),
    );
    expect(
      within(view).getByRole("button", { name: "Wrap lines" }),
    ).toBeTruthy();
    fireEvent.click(within(view).getByRole("button", { name: "Back" }));
    await waitFor(() => expect(full()).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(link));
  });

  it("Space previews nothing: the phone opens by a tap", async () => {
    vi.stubEnv("MODE", "mobile");
    const { link } = await openHere();
    link.focus();
    expect(space(link)).toBe(false);
    expect(preview()).toBeNull();
  });
});
