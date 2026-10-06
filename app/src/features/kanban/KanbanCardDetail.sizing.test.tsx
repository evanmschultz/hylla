// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { initWorkbench } from "@/modules/workbench/store";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ANSWER_MAX_LINES, KanbanCardDetail } from "./KanbanCardDetail";

const BOX = "Your answer to: Which name should the release use?";

function longCard(): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/long",
    title: "A long question",
    column: "waiting_on_human",
    branch: null,
    body: "",
    version: "v-long",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: "hylla.work@main/question/long",
        author: "orchestrator",
        title: null,
        body: `Which name should the release use?\n${"WHAT HAPPENED\nA line of context.\n".repeat(40)}`,
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  };
}

function renderPanel() {
  return render(
    <KanbanCardDetail
      card={longCard()}
      client={{} as HyllaClient}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
}

/** One line of text, and the box's padding around its lines. */
const LINE_PX = 24;
const PAD_PX = 24;
const ONE_LINE_PX = LINE_PX + PAD_PX;
const CAP_PX = ANSWER_MAX_LINES * LINE_PX + PAD_PX;

let scrollerHeight = 0;

beforeEach(async () => {
  // A fresh session: no size chosen yet, nothing persisted.
  await initWorkbench({ persist: false });
  // jsdom lays nothing out: a box's text takes a line per line of it, plus
  // the padding around them, and the scroller is as tall as each test says.
  scrollerHeight = 800;
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      if (!(this instanceof HTMLTextAreaElement)) return 0;
      return this.value.split("\n").length * LINE_PX + PAD_PX;
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      if (this.dataset.testid === "kanban-card-body") return scrollerHeight;
      return 0;
    },
  );
  // An unsent answer is kept on the device: each test gets a store of its own.
  stubDraftStorage();
  vi.stubGlobal("innerHeight", 900);
  vi.stubGlobal("innerWidth", 1400);
});

// vitest here does not clean up after itself.
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("KanbanCardDetail answer box", () => {
  it("starts as one line, grows with what is typed, and shrinks back", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.rows).toBe(1);
    expect(box.style.height).toBe(`${ONE_LINE_PX}px`);
    // All of a short text shows, so the box draws no scroll bar.
    expect(box.style.overflowY).toBe("hidden");

    fireEvent.change(box, { target: { value: "a\nb\nc" } });
    expect(box.style.height).toBe(`${3 * LINE_PX + PAD_PX}px`);

    fireEvent.change(box, { target: { value: "" } });
    expect(box.style.height).toBe(`${ONE_LINE_PX}px`);
  });

  it(`stops at ${ANSWER_MAX_LINES} lines and scrolls inside, however much room the panel has`, () => {
    // A tall panel on a tall window: room for far more than the cap.
    scrollerHeight = 2000;
    vi.stubGlobal("innerHeight", 2400);
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "line\n".repeat(40) } });
    expect(box.style.height).toBe(`${CAP_PX}px`);
    expect(box.style.overflowY).toBe("auto");
    // Six lines is what the developer asked for: "about six".
    expect(ANSWER_MAX_LINES).toBe(6);
  });

  it("sits in the flow under its question, never pinned over it", () => {
    for (const height of [120, 400, 800, 2000]) {
      scrollerHeight = height;
      renderPanel();
      const form = screen.getByTestId("kanban-answer-form");
      expect(form.className).not.toMatch(/\bsticky\b/);
      expect(form.className).not.toMatch(/\bfixed\b/);
      cleanup();
    }
  });

  it("has no drag handle, so no remembered height can open it tall", () => {
    renderPanel();
    expect(screen.queryByRole("separator", { name: "Resize answer box" })).toBe(
      null,
    );
  });
});

describe("KanbanCardDetail size", () => {
  // The card takes the board's own area (DL-460): the board's box sizes it,
  // so there is no width of its own to choose or remember.
  it("fills the box it is placed in, with no width or handle of its own", () => {
    renderPanel();
    const card = screen.getByTestId("kanban-card-detail");
    expect(card.className).toMatch(/\bflex-1\b/);
    expect(card.getAttribute("style")).toBeNull();
    expect(screen.queryByRole("separator")).toBe(null);
  });
});

describe("KanbanCardDetail answer box on the phone build", () => {
  beforeEach(() => {
    vi.stubEnv("MODE", "mobile");
  });
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("the phone's card has no width handle; the box is the same", () => {
    renderPanel();
    expect(screen.queryByRole("separator", { name: "Resize panel" })).toBe(
      null,
    );
    expect(screen.queryByRole("separator", { name: "Resize answer box" })).toBe(
      null,
    );
    expect(screen.getByTestId("kanban-answer-form").className).not.toMatch(
      /\bsticky\b/,
    );
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.style.height).toBe(`${ONE_LINE_PX}px`);
    fireEvent.change(box, { target: { value: "line\n".repeat(40) } });
    expect(box.style.height).toBe(`${CAP_PX}px`);
  });
});
