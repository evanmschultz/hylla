// @vitest-environment jsdom

import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { GROW_SHARE } from "@/components/ui/textarea";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { initWorkbench, uiSize } from "@/modules/workbench/store";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ANSWER_HEIGHT_KEY,
  ANSWER_GROW_MIN_PX,
  ANSWER_MIN_PX,
  answerLimits,
  chosenBoxHeight,
  KanbanCardDetail,
  QUESTION_MIN_PX,
  SHEET_DEFAULT_PX,
  SHEET_WIDTH_KEY,
} from "./KanbanCardDetail";

const BOX = "Your answer to: Which name should the release use?";

function longCard(): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/long",
    title: "A long question",
    column: "waiting_on_human",
    branch: null,
    body: "",
    version: "v-long",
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
    />,
  );
}

/** The panel's chosen width, as the style it sets. */
function sheetWidth(): string {
  const panel = screen.getByTestId("kanban-card-detail");
  return panel.style.getPropertyValue("--card-sheet-w");
}

/** The form's own rows around the box: grip, label, Send. */
const CHROME_PX = 101;

/** One line of text and its padding, as the box measures it. */
const ONE_LINE_PX = ANSWER_MIN_PX;
/** The window's height here; the box grows to `GROW_SHARE` of it. */
const WINDOW_PX = 900;
const SHARE_PX = Math.floor(WINDOW_PX * GROW_SHARE);

let textPx = 0;
let scrollerHeight = 0;

beforeEach(async () => {
  // A fresh session: no size chosen yet, nothing persisted.
  await initWorkbench({ persist: false });
  // jsdom lays nothing out. What the box's text needs and the scroller's
  // height are set by each test; an empty box needs one line; the form is its
  // box plus its fixed rows.
  textPx = 0;
  scrollerHeight = 800;
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      if (!(this instanceof HTMLTextAreaElement)) return 0;
      return this.value === "" ? ONE_LINE_PX : Math.max(ONE_LINE_PX, textPx);
    },
  );
  const px = (el: HTMLElement | null) =>
    Number.parseFloat(el?.style.height ?? "") || 0;
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      if (this.dataset.testid === "kanban-card-body") return scrollerHeight;
      return this instanceof HTMLTextAreaElement ? px(this) : 0;
    },
  );
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      if (this.dataset.testid === "kanban-answer-form")
        return CHROME_PX + px(this.querySelector("textarea"));
      return this instanceof HTMLTextAreaElement ? px(this) : 0;
    },
  );
  // An unsent answer is kept on the device: each test gets a store of its own.
  stubDraftStorage();
  vi.stubGlobal("innerHeight", WINDOW_PX);
  vi.stubGlobal("innerWidth", 1400);
});

// vitest here does not clean up after itself.
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("chosenBoxHeight", () => {
  it("is nothing until the developer drags the box, which then grows by itself", () => {
    expect(chosenBoxHeight(null, 450)).toBe(null);
  });

  it("a chosen height is the height, within the smallest and the cap", () => {
    expect(chosenBoxHeight(300, 450)).toBe(300);
    expect(chosenBoxHeight(120, 450)).toBe(120);
    expect(chosenBoxHeight(10, 450)).toBe(ANSWER_MIN_PX);
    expect(chosenBoxHeight(700, 450)).toBe(450);
  });
});

describe("answerLimits", () => {
  it("pins the box while the question keeps its minimum above it", () => {
    expect(answerLimits(800, 101)).toEqual({
      pinned: true,
      cap: 800 - 101 - QUESTION_MIN_PX,
    });
    const tightest = 101 + ANSWER_GROW_MIN_PX + QUESTION_MIN_PX;
    expect(answerLimits(tightest, 101)).toEqual({
      pinned: true,
      cap: ANSWER_GROW_MIN_PX,
    });
  });

  it("lets the box scroll with the question where a pinned one could not grow past a line or two", () => {
    const tightest = 101 + ANSWER_GROW_MIN_PX + QUESTION_MIN_PX;
    expect(answerLimits(tightest - 1, 101)).toEqual({
      pinned: false,
      cap: tightest - 1 - 101,
    });
    // However short, a box that scrolls with the question can still grow.
    expect(answerLimits(120, 101)).toEqual({
      pinned: false,
      cap: ANSWER_GROW_MIN_PX,
    });
  });
});

describe("KanbanCardDetail sizing", () => {
  it("the answer box starts as one line, grows with what is typed, and shrinks back", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.rows).toBe(1);
    expect(box.style.height).toBe(`${ONE_LINE_PX}px`);
    // All of a short text shows, so the box draws no scroll bar.
    expect(box.style.overflowY).toBe("hidden");

    textPx = 180;
    fireEvent.change(box, { target: { value: "a\nb\nc\nd\ne\nf" } });
    expect(box.style.height).toBe("180px");

    // Past its share of the screen the text scrolls inside the box.
    textPx = 5000;
    fireEvent.change(box, { target: { value: "very long" } });
    expect(box.style.height).toBe(`${SHARE_PX}px`);
    expect(box.style.overflowY).toBe("auto");

    fireEvent.change(box, { target: { value: "" } });
    expect(box.style.height).toBe(`${ONE_LINE_PX}px`);
  });

  it("the answer box grows no taller than the room the panel leaves the question", () => {
    scrollerHeight = 400;
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    textPx = 5000;
    fireEvent.change(box, { target: { value: "very long" } });
    const room = 400 - CHROME_PX - QUESTION_MIN_PX;
    expect(room).toBeLessThan(SHARE_PX);
    expect(box.style.height).toBe(`${room}px`);
  });

  it("the answer box shrinks below its text's height, and then scrolls inside", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    textPx = 900;
    fireEvent.change(box, { target: { value: "line\n".repeat(40) } });
    expect(box.style.height).toBe(`${SHARE_PX}px`);

    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    expect(handle.getAttribute("aria-valuenow")).toBe(String(SHARE_PX));
    fireEvent.keyDown(handle, { key: "ArrowDown" });
    expect(box.style.height).toBe(`${SHARE_PX - 16}px`);
    // A height of the developer's own scrolls whatever does not fit it.
    expect(box.style.overflowY).toBe("");
    fireEvent.keyDown(handle, { key: "Home" });
    expect(box.style.height).toBe(`${ANSWER_MIN_PX}px`);
    expect(handle.getAttribute("aria-valuenow")).toBe(String(ANSWER_MIN_PX));
    // The text is all still there, reached by scrolling the box.
    expect(box.value).toBe("line\n".repeat(40));
    expect(box.className).toMatch(/\boverflow-y-auto\b/);
  });

  it("the answer box resizes by keyboard, and the size is remembered", () => {
    renderPanel();
    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    handle.focus();
    fireEvent.keyDown(handle, { key: "ArrowUp", shiftKey: true });
    fireEvent.keyDown(handle, { key: "ArrowUp", shiftKey: true });
    fireEvent.keyDown(handle, { key: "ArrowUp", shiftKey: true });
    const chosen = ANSWER_MIN_PX + 3 * 64;
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.style.height).toBe(`${chosen}px`);
    expect(uiSize(ANSWER_HEIGHT_KEY)).toBe(chosen);

    // Reopened, it comes back at the chosen size.
    cleanup();
    renderPanel();
    expect(
      (screen.getByLabelText(BOX) as HTMLTextAreaElement).style.height,
    ).toBe(`${chosen}px`);
  });

  it("the answer box never covers the last of the question on screen", () => {
    renderPanel();
    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    fireEvent.keyDown(handle, { key: "End" });
    const cap = 800 - CHROME_PX - QUESTION_MIN_PX;
    expect(
      (screen.getByLabelText(BOX) as HTMLTextAreaElement).style.height,
    ).toBe(`${cap}px`);
    expect(handle.getAttribute("aria-valuemax")).toBe(String(cap));
  });

  it("a scroller too short for both lets the box scroll with the question", () => {
    // Too short for the form's rows, a one-line box and the question's share.
    scrollerHeight = 120;
    renderPanel();
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.className).not.toMatch(/\bsticky\b/);
    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    fireEvent.keyDown(handle, { key: "End" });
    expect(handle.getAttribute("aria-valuemax")).toBe(
      String(ANSWER_GROW_MIN_PX),
    );

    // Taller again, it pins once more.
    scrollerHeight = 800;
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });
    expect(form.className).toMatch(/\bsticky\b/);
  });

  it("the answer form is pinned to the bottom of the panel's scroller", () => {
    renderPanel();
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.className).toMatch(/\bsticky\b/);
    expect(form.className).toMatch(/\bbottom-0\b/);
    // Opaque, so the question scrolling under it cannot show through.
    expect(form.className).toMatch(/\bbg-popover\b/);
    expect(
      within(form).getByRole("button", { name: "Send answer" }),
    ).toBeTruthy();
  });

  it("the panel widens by keyboard, and the width is remembered", () => {
    renderPanel();
    expect(sheetWidth()).toBe(`${SHEET_DEFAULT_PX}px`);
    const handle = screen.getByRole("separator", { name: "Resize panel" });
    expect(handle.getAttribute("aria-orientation")).toBe("vertical");
    fireEvent.keyDown(handle, { key: "ArrowLeft", shiftKey: true });
    expect(sheetWidth()).toBe(`${SHEET_DEFAULT_PX + 64}px`);
    expect(uiSize(SHEET_WIDTH_KEY)).toBe(SHEET_DEFAULT_PX + 64);

    cleanup();
    renderPanel();
    expect(sheetWidth()).toBe(`${SHEET_DEFAULT_PX + 64}px`);
  });

  it("the panel never widens past the window, less a strip of the board", () => {
    renderPanel();
    const handle = screen.getByRole("separator", { name: "Resize panel" });
    fireEvent.keyDown(handle, { key: "End" });
    expect(sheetWidth()).toBe(`${1400 - 48}px`);
  });

  it("the limits follow the window as it is resized", () => {
    renderPanel();
    const panel = screen.getByRole("separator", { name: "Resize panel" });
    const box = screen.getByRole("separator", { name: "Resize answer box" });
    expect(panel.getAttribute("aria-valuemax")).toBe(String(1400 - 48));

    vi.stubGlobal("innerWidth", 1000);
    scrollerHeight = 400;
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });
    expect(panel.getAttribute("aria-valuemax")).toBe(String(1000 - 48));
    expect(box.getAttribute("aria-valuemax")).toBe(
      String(400 - CHROME_PX - QUESTION_MIN_PX),
    );
  });
});

describe("KanbanCardDetail sizing on the phone build", () => {
  beforeEach(() => {
    vi.stubEnv("MODE", "mobile");
  });
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("the phone's full-screen panel has no width handle; the answer box still resizes", () => {
    renderPanel();
    expect(screen.queryByRole("separator", { name: "Resize panel" })).toBe(
      null,
    );
    expect(sheetWidth()).toBe("");
    expect(
      screen.getByRole("separator", { name: "Resize answer box" }),
    ).toBeTruthy();
    expect(screen.getByTestId("kanban-answer-form").className).toMatch(
      /\bsticky\b/,
    );
  });
});
