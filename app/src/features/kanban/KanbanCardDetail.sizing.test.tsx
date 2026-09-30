// @vitest-environment jsdom

import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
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
  ANSWER_AUTO_MAX_PX,
  ANSWER_HEIGHT_KEY,
  ANSWER_MIN_PX,
  answerBoxHeight,
  answerLimits,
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

let scrollHeight = 0;
let scrollerHeight = 0;

beforeEach(async () => {
  // A fresh session: no size chosen yet, nothing persisted.
  await initWorkbench({ persist: false });
  // jsdom lays nothing out. The box's measured need and the scroller's height
  // are set by each test; the form is its box plus its fixed rows.
  scrollHeight = 0;
  scrollerHeight = 800;
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(
    () => scrollHeight,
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
  vi.stubGlobal("innerHeight", 900);
  vi.stubGlobal("innerWidth", 1400);
});

// vitest here does not clean up after itself.
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("answerBoxHeight", () => {
  it("fits the text between the minimum and the auto limit, then scrolls", () => {
    expect(answerBoxHeight(0, null, 450)).toBe(ANSWER_MIN_PX);
    expect(answerBoxHeight(150, null, 450)).toBe(150);
    expect(answerBoxHeight(2000, null, 450)).toBe(ANSWER_AUTO_MAX_PX);
  });

  it("a chosen height is the height, above or below what the text needs", () => {
    expect(answerBoxHeight(0, 300, 450)).toBe(300);
    expect(answerBoxHeight(2000, 300, 450)).toBe(300);
    expect(answerBoxHeight(200, 120, 450)).toBe(120);
    expect(answerBoxHeight(2000, ANSWER_MIN_PX, 450)).toBe(ANSWER_MIN_PX);
  });

  it("never passes the cap, whatever was chosen", () => {
    expect(answerBoxHeight(0, 700, 450)).toBe(450);
    expect(answerBoxHeight(2000, null, 200)).toBe(200);
  });
});

describe("answerLimits", () => {
  it("pins the box while the question keeps its minimum above it", () => {
    expect(answerLimits(800, 101)).toEqual({
      pinned: true,
      cap: 800 - 101 - QUESTION_MIN_PX,
    });
    const tightest = 101 + ANSWER_MIN_PX + QUESTION_MIN_PX;
    expect(answerLimits(tightest, 101)).toEqual({
      pinned: true,
      cap: ANSWER_MIN_PX,
    });
  });

  it("lets the box scroll with the question where both cannot fit", () => {
    const tightest = 101 + ANSWER_MIN_PX + QUESTION_MIN_PX;
    expect(answerLimits(tightest - 1, 101)).toEqual({
      pinned: false,
      cap: tightest - 1 - 101,
    });
    expect(answerLimits(172, 101)).toEqual({
      pinned: false,
      cap: ANSWER_MIN_PX,
    });
  });
});

describe("KanbanCardDetail sizing", () => {
  it("the answer box grows with what is typed", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.style.height).toBe(`${ANSWER_MIN_PX}px`);

    scrollHeight = 180;
    fireEvent.change(box, { target: { value: "a\nb\nc\nd\ne\nf" } });
    expect(box.style.height).toBe("180px");

    scrollHeight = 5000;
    fireEvent.change(box, { target: { value: "very long" } });
    expect(box.style.height).toBe(`${ANSWER_AUTO_MAX_PX}px`);
  });

  it("the answer box shrinks below its text's height, and then scrolls inside", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    scrollHeight = 900;
    fireEvent.change(box, { target: { value: "line\n".repeat(40) } });
    expect(box.style.height).toBe(`${ANSWER_AUTO_MAX_PX}px`);

    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    fireEvent.keyDown(handle, { key: "ArrowDown" });
    expect(box.style.height).toBe(`${ANSWER_AUTO_MAX_PX - 16}px`);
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
    // 280px, the app's shortest window, leaves about this much to scroll.
    scrollerHeight = 172;
    renderPanel();
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.className).not.toMatch(/\bsticky\b/);
    const handle = screen.getByRole("separator", {
      name: "Resize answer box",
    });
    fireEvent.keyDown(handle, { key: "End" });
    expect(handle.getAttribute("aria-valuemax")).toBe(String(ANSWER_MIN_PX));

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
