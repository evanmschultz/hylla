// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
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
  vi.restoreAllMocks();
  useWorkingFolder.getState().set(null);
});

function client(): HyllaClient {
  return desktop({
    hylla_attachment_place: () => ({
      project: "/work/hylla",
      in_repo: true,
      folder: "/work/hylla/.hylla/attachments",
      chosen: false,
      choose_in: "/work/hylla/.hylla/attachments",
    }),
  }).client;
}

const props = {
  person: "developer",
  recipientsDefault: ["lead"],
  onAnswered: vi.fn(),
  onClose: vi.fn(),
  onDeleted: vi.fn(),
  onArchived: vi.fn(),
  onMoved: vi.fn(),
};

const FILE_ID = "hylla.work@main/attachment/first-notes";

const COMMENTS: KanbanEntry[] = [
  {
    id: "c-1",
    author: "builder",
    body: "First words.",
    to: ["lead"],
    attachments: [
      {
        attachment_id: FILE_ID,
        file_name: "first-notes.txt",
        size: 7,
        sha256: "0".repeat(64),
        media_type: "text/plain",
        author: "builder",
      },
    ],
  },
  { id: "c-2", author: "reviewer", body: "Second words." },
  { id: "c-3", author: "builder", body: "Last words." },
];

function boardCard(): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/folded-body",
    title: "Draw only what shows",
    column: "todo",
    branch: null,
    body: "The card's own words.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: COMMENTS,
    questions: [],
    outcomes: [],
  };
}

function entry(id: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-entry-id="${id}"]`);
  if (el === null) throw new Error(`no entry ${id}`);
  return el;
}

/** The fold arrow on `id`'s first line, and the body it names. */
function foldOf(id: string): { arrow: HTMLElement; body: () => Element } {
  const arrow = within(entry(id)).getByRole("button", {
    name: /^(Show|Hide) comment by /,
  });
  const body = () => {
    const el = document.getElementById(
      arrow.getAttribute("aria-controls") ?? "",
    );
    if (el === null) throw new Error(`the arrow on ${id} names nothing`);
    return el;
  };
  return { arrow, body };
}

describe("a folded comment draws only its first line and its files", () => {
  it("opens with only the last comment's text in the page", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    expect(screen.queryByText("First words.")).toBeNull();
    expect(screen.queryByText("Second words.")).toBeNull();
    expect(screen.getByText("Last words.").closest("[hidden]")).toBeNull();
    // Folded, it still says whose it is.
    expect(within(entry("c-1")).getByText("builder")).toBeTruthy();
  });

  it("keeps a folded comment's files in the page, for the phone's file list", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const file = entry("c-1").querySelector(`[data-file-id="${FILE_ID}"]`);
    expect(file).not.toBeNull();
    expect(file?.closest("[hidden]")).not.toBeNull();
  });

  it("draws the text on unfold, under the body its arrow names", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const { arrow, body } = foldOf("c-1");
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(body().hasAttribute("hidden")).toBe(true);
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    const words = within(body() as HTMLElement).getByText("First words.");
    expect(words.closest("[hidden]")).toBeNull();
  });

  it("keeps the text drawn once unfolded, so what was opened in it stays open", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const { arrow, body } = foldOf("c-1");
    fireEvent.click(arrow);
    const times = within(entry("c-1")).getByRole("button", {
      name: /^Show delivery times/,
    });
    fireEvent.click(times);
    expect(times.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(arrow);
    expect(body().hasAttribute("hidden")).toBe(true);
    expect(screen.getByText("First words.").closest("[hidden]")).not.toBeNull();
    fireEvent.click(arrow);
    expect(times.isConnected).toBe(true);
    expect(times.getAttribute("aria-expanded")).toBe("true");
  });

  it("draws the text of the comment a push opened, though it is not the last", () => {
    render(
      <KanbanCardDetail
        card={boardCard()}
        client={client()}
        {...props}
        focusQuestionId="c-2"
      />,
    );
    expect(screen.getByText("Second words.").closest("[hidden]")).toBeNull();
    expect(screen.queryByText("First words.")).toBeNull();
  });
});
