// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { initWorkbench } from "@/modules/workbench/store";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { COMPOSER_MAX_LINES } from "./Composer";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

const BOX = "Your reply to: Which name should the release use?";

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
  const shown = render(
    <KanbanCardDetail
      card={longCard()}
      client={desktop({}).client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  // The box starts folded; the person opens it to write.
  openPinnedBox();
  return shown;
}

/** One line of text, and the box's padding around its lines. */
const LINE_PX = 24;
const PAD_PX = 24;
const ONE_LINE_PX = LINE_PX + PAD_PX;
const CAP_PX = COMPOSER_MAX_LINES * LINE_PX + PAD_PX;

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
  // An unsent reply is kept on the device: each test gets a store of its own.
  stubDraftStorage();
  vi.stubGlobal("innerHeight", 900);
  vi.stubGlobal("innerWidth", 1400);
});

// vitest here does not clean up after itself.
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe.each([
  ["the desktop build", "development"],
  ["the phone build", "mobile"],
])("the pinned box on %s", (_build, mode) => {
  beforeEach(() => {
    vi.stubEnv("MODE", mode);
  });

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

  it(`stops at ${COMPOSER_MAX_LINES} lines and scrolls inside, however much room the panel has`, () => {
    // A tall panel on a tall window: room for far more than the cap.
    scrollerHeight = 2000;
    vi.stubGlobal("innerHeight", 2400);
    renderPanel();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "line\n".repeat(40) } });
    expect(box.style.height).toBe(`${CAP_PX}px`);
    expect(box.style.overflowY).toBe("auto");
    // Six lines is what the developer asked for: "about six".
    expect(COMPOSER_MAX_LINES).toBe(6);
  });

  it.each([
    120, 400, 800, 2000,
  ])("is pinned under the thread, outside what scrolls, with a %ipx thread", (height) => {
    scrollerHeight = height;
    renderPanel();
    const body = screen.getByTestId("kanban-card-body");
    const dock = screen
      .getByTestId("kanban-card-detail")
      .querySelector<HTMLElement>("[data-card-dock]");
    if (dock === null) throw new Error("no pinned box");
    const form = screen.getByTestId("kanban-answer-form");
    // A sibling after the thread, never inside it and never over it. Between
    // them only the box-less switch that turns changes off while the computer
    // cannot be reached (`display: contents`), which lays out nothing.
    const wrapper = dock.parentElement as HTMLElement;
    expect(wrapper.tagName).toBe("FIELDSET");
    expect(wrapper.className.split(/\s+/)).toEqual(["contents"]);
    expect(wrapper.children.length).toBe(1);
    expect(wrapper.parentElement).toBe(body.parentElement);
    expect(body.nextElementSibling).toBe(wrapper);
    expect(body.contains(form)).toBe(false);
    expect(dock.contains(form)).toBe(true);
    expect(`${dock.className} ${form.className}`).not.toMatch(
      /\b(sticky|fixed|absolute)\b/,
    );
    // The thread asks for four lines of the room; in a short window it and
    // the box's area give way together, each scrolling. The layout itself is
    // measured in the browser (`board-long-question.spec.ts`).
    expect(body.className).toMatch(/\bflex-\[1_1_6rem\]/);
    expect(dock.className).toMatch(/\bmin-h-0\b/);
    expect(dock.className).toMatch(/\boverflow-y-auto\b/);
  });

  // Six lines and a file left the thread a sliver on a phone. The thread
  // keeps a floor of its own, in rem, and the box scrolls inside what is left.
  // Only a refusal that cannot otherwise show takes it (`fitPinned`), whole
  // names capped to scroll in their own region (`recipientSqueezed`), or a
  // box whose "To" row is folded into its label line while it is written in
  // or its list is open (DL-641): no class sets it to nothing unless the box
  // says so.
  it("leaves the thread a usable least height however tall the box grows", () => {
    renderPanel();
    const thread = screen.getByTestId("kanban-card-body");
    const classes = thread.className.split(/\s+/);
    expect(thread.className).toMatch(/\bmin-h-\[min\(\d+(\.\d+)?rem,\d+%\)\]/);
    expect(classes.filter((c) => /(^|:)(min-h-0|basis-0)$/.test(c))).toEqual([
      "[[data-card-panel]:has([data-composer-squeezed])_&]:min-h-0",
      "[[data-card-panel]:has([data-composer-squeezed])_&]:basis-0",
      "[[data-card-panel]:has([data-composer-recipient-squeezed])_&]:min-h-0",
      "[[data-card-panel]:has([data-composer-recipient-squeezed])_&]:basis-0",
      "[[data-card-panel]:has([data-composer-line][data-composer-writing])_&]:min-h-0",
      "[[data-card-panel]:has([data-composer-line][data-composer-writing])_&]:basis-0",
      "[[data-card-panel]:has([data-composer-line]_[aria-haspopup=menu][aria-expanded=true])_&]:min-h-0",
      "[[data-card-panel]:has([data-composer-line]_[aria-haspopup=menu][aria-expanded=true])_&]:basis-0",
    ]);
  });

  it("has no drag handle, so no remembered height can open it tall", () => {
    renderPanel();
    expect(screen.queryByRole("separator")).toBe(null);
  });

  it("keeps its text off its edges, and the thread's text off the thread's", () => {
    renderPanel();
    const box = screen.getByLabelText(BOX);
    // Wider than the rounded ends, so no letter runs into the curve.
    expect(box.className).toMatch(/\bpx-4\b/);
    const item = within(screen.getByTestId("kanban-questions")).getByRole(
      "listitem",
      { name: "Which name should the release use?" },
    );
    expect(item.className).toMatch(/\bpx-4\b/);
    expect(item.className).toMatch(/\bpy-3\b/);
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
