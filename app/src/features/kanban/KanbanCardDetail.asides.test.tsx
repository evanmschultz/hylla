// @vitest-environment jsdom

import { installedDeviceDrafts } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { asidesOf, setAside } from "@/lib/setAside";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * Words set aside from a card's boxes are listed on that card with the text
 * kept from it, each with where it came from, to copy or discard.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/asides";
const OTHER = "hylla.work@main/card/elsewhere";
const ME = "developer";
const KEPT = "Text kept from this card";
const FROM_BOARD =
  "The version that was saved on the board, set aside when you kept the text in the box.";
const FROM_BOX =
  "The text that was in the box, set aside when you took the other version.";
const FROM_BEFORE =
  "Text kept from before, set aside when you typed here while your drafts were still opening.";

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Keep every word",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: ME,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: [ME],
    to: [],
  };
}

function panel(): void {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  render(
    <KanbanCardDetail
      card={card()}
      person={ME}
      recipientsDefault={[]}
      participants={["planner", ME]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
}

const kept = () =>
  screen.getByRole("heading", { name: KEPT }).closest("section") as HTMLElement;

describe("a card's asides", () => {
  it("are listed under the text kept from the card, each with where it came from, Copy and Discard", () => {
    setAside(
      installedDeviceDrafts(),
      CARD,
      "The long main body",
      "board-version",
    );
    setAside(installedDeviceDrafts(), CARD, "A later addition", "box-text");
    setAside(
      installedDeviceDrafts(),
      CARD,
      "From before",
      "kept-before-typing",
    );
    panel();

    const section = kept();
    const boxes = within(section).getAllByRole(
      "textbox",
    ) as HTMLTextAreaElement[];
    expect(boxes.map((b) => b.value)).toEqual([
      "The long main body",
      "A later addition",
      "From before",
    ]);
    expect(boxes.every((b) => b.readOnly && !b.disabled)).toBe(true);
    expect(section.textContent).toContain(FROM_BOARD);
    expect(section.textContent).toContain(FROM_BOX);
    expect(section.textContent).toContain(FROM_BEFORE);
    expect(
      within(section).getAllByRole("button", { name: "Copy my text" }),
    ).toHaveLength(3);

    const discards = within(section).getAllByRole("button", {
      name: "Discard my text",
    });
    expect(discards).toHaveLength(3);
    fireEvent.click(discards[1]);
    expect(
      (within(kept()).getAllByRole("textbox") as HTMLTextAreaElement[]).map(
        (b) => b.value,
      ),
    ).toEqual(["The long main body", "From before"]);
    expect(asidesOf(installedDeviceDrafts(), CARD)?.map((a) => a.text)).toEqual(
      ["The long main body", "From before"],
    );
  });

  it("show the section once one is set aside while the card is open, and end it once the last is discarded", () => {
    panel();
    expect(screen.queryByRole("heading", { name: KEPT })).toBe(null);
    act(() => {
      setAside(installedDeviceDrafts(), CARD, "Set aside now", "box-text");
    });
    expect(kept().textContent).toContain(FROM_BOX);
    fireEvent.click(
      within(kept()).getByRole("button", { name: "Discard my text" }),
    );
    expect(screen.queryByRole("heading", { name: KEPT })).toBe(null);
    expect(asidesOf(installedDeviceDrafts(), CARD)).toEqual([]);
  });

  it("show no section on a card with none", () => {
    panel();
    expect(screen.queryByRole("heading", { name: KEPT })).toBe(null);
  });

  it("of another card are not shown", () => {
    setAside(
      installedDeviceDrafts(),
      OTHER,
      "Another card's words",
      "box-text",
    );
    panel();
    expect(screen.queryByRole("heading", { name: KEPT })).toBe(null);
    expect(document.body.textContent).not.toContain("Another card's words");
  });
});
