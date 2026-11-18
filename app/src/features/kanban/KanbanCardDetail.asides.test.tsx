// @vitest-environment jsdom

import { installedDeviceDrafts } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { pendingQuestion, settleQuestion } from "@/lib/questionLink";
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
  // A link pressed here leaves no open request for the next test.
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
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

/**
 * The card, open; `gone` once someone else archived or deleted it. `others`
 * are the rest of the board as read.
 */
function panel(gone = false, others: KanbanFreeCard[] = []): void {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  render(
    <KanbanCardDetail
      card={card()}
      boardCards={others.length > 0 ? [card(), ...others] : undefined}
      gone={gone}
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

  it("are listed to copy where the card is said to be gone", () => {
    setAside(installedDeviceDrafts(), CARD, "Set aside before", "box-text");
    panel(true);
    const ask = screen.getByTestId("kanban-card-gone-ask");
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(ask.textContent).toContain(FROM_BOX);
    const boxes = within(ask).getAllByRole("textbox") as HTMLTextAreaElement[];
    expect(boxes.map((b) => b.value)).toEqual(["Set aside before"]);
    expect(boxes[0].readOnly && !boxes[0].disabled).toBe(true);
    expect(
      within(ask).getByRole("button", { name: "Copy my text" }),
    ).toBeTruthy();
  });

  /** An aside as the store keeps it, with recipients and links. */
  function keepWhole(id: string, text: string): void {
    installedDeviceDrafts()?.update(
      `aside/${encodeURIComponent(CARD)}/${id}`,
      () => ({
        text,
        from: "box-text",
        to: JSON.stringify({ names: ["planner", "fe"], seen: null }),
        links: JSON.stringify([
          { key: "a", target: { kind: "card", id: OTHER } },
          { key: "b", target: { kind: "file", path: "app/src/main.tsx" } },
          { key: "c", target: { kind: "comment", id: "c-1" } },
          { key: "d", target: { kind: "person", name: "Ana" } },
        ]),
      }),
    );
  }
  const TO_LINE = "To: planner, fe";
  const LINKS_LINE = `Links: ${OTHER}, app/src/main.tsx, c-1, Ana`;

  it("say an aside's recipients and links under its text", () => {
    keepWhole("1", "See [the plan](./ref/a)");
    panel();
    const section = kept();
    const boxes = within(section).getAllByRole(
      "textbox",
    ) as HTMLTextAreaElement[];
    expect(boxes.map((b) => b.value)).toEqual(["See [the plan](./ref/a)"]);
    expect(within(section).getByText(TO_LINE)).toBeTruthy();
    expect(within(section).getByText(LINKS_LINE)).toBeTruthy();
  });

  it("show an aside with links and no text without an empty box, to copy or discard", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    keepWhole("1", "");
    panel();
    const section = kept();
    expect(within(section).queryAllByRole("textbox")).toEqual([]);
    expect(within(section).getByText(TO_LINE)).toBeTruthy();
    expect(within(section).getByText(LINKS_LINE)).toBeTruthy();
    await act(async () =>
      fireEvent.click(
        within(section).getByRole("button", { name: "Copy my text" }),
      ),
    );
    expect(writeText).toHaveBeenCalledWith(`${TO_LINE}\n${LINKS_LINE}`);
    fireEvent.click(
      within(section).getByRole("button", { name: "Discard my text" }),
    );
    expect(screen.queryByRole("heading", { name: KEPT })).toBe(null);
    expect(asidesOf(installedDeviceDrafts(), CARD)).toEqual([]);
  });

  const OTHER_TITLE = "The plan elsewhere";
  const other = (): KanbanFreeCard => ({
    ...card(),
    id: OTHER,
    title: OTHER_TITLE,
  });
  const linksLine = (section: HTMLElement) =>
    [...section.querySelectorAll("p")].find((p) =>
      p.textContent?.startsWith("Links: "),
    ) as HTMLElement;

  it("copy an aside's text, To and Links as plain words, a linked card by its id, whatever the board names it", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    keepWhole("1", "See [the plan](./ref/a)");
    panel(false, [other()]);
    await act(async () =>
      fireEvent.click(
        within(kept()).getByRole("button", { name: "Copy my text" }),
      ),
    );
    expect(writeText).toHaveBeenCalledWith(
      `See [the plan](./ref/a)\n${TO_LINE}\n${LINKS_LINE}`,
    );
  });

  it("show a linked card the board holds by its title, as a link that opens that card", () => {
    keepWhole("1", "See [the plan](./ref/a)");
    panel(false, [other()]);
    const line = linksLine(kept());
    expect(line.textContent).toBe(
      `Links: ${OTHER_TITLE}, app/src/main.tsx, c-1, Ana`,
    );
    const link = within(line).getByRole("link", { name: OTHER_TITLE });
    expect(within(line).getAllByRole("link")).toEqual([link]);
    fireEvent.click(link);
    expect(pendingQuestion()).toMatchObject({ id: OTHER, what: "card" });
  });

  it("show a linked card the board does not hold by its id, as plain words", () => {
    keepWhole("1", "See [the plan](./ref/a)");
    panel();
    const line = linksLine(kept());
    expect(line.textContent).toBe(LINKS_LINE);
    expect(within(line).queryAllByRole("link")).toEqual([]);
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
