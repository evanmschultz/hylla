// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { CardAnswerOutcome, KanbanFreeCard } from "@/lib/hylla";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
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
import { type AnswerDesk, replyDesktop } from "./desktop.test-support";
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

/**
 * ONE PRESS OF SEND SENDS, ONCE. The developer pressed Send on a card and had
 * to press it again; a long reply looked sent and was not.
 *
 * On the phone the press arrives as iOS WebKit delivered it on the keys
 * sheet: the finger's press and lift, and no click after them. Send acted
 * only on the click, so the tap did nothing. With a mouse the press is
 * mousedown, focus leaving the box, mouseup, then the click.
 */

const CARD = "hylla.work@main/card/send";
const Q = "hylla.work@main/question/send";
const ASKED = "Ship it today?";
const BOX = `Your reply to: ${ASKED}`;

const sentOk: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/sent",
  run_id: null,
  step_key: null,
  run_status: null,
};

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Send once",
    column: "waiting_on_human",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: Q,
        author: "orchestrator",
        title: ASKED,
        body: "",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  };
}

function open(answer: AnswerDesk, withBar = false) {
  const { client } = replyDesktop(answer);
  render(
    <>
      {withBar && <KeyboardBar />}
      <KanbanCardDetail
        card={boardCard()}
        client={client}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />
    </>,
  );
  // The box starts folded; the person opens it to write.
  openPinnedBox();
  const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
  return { box };
}

function type(box: HTMLTextAreaElement, text: string): void {
  act(() => box.focus());
  fireEvent.change(box, { target: { value: text } });
}

const sendButton = () => screen.getByRole("button", { name: "Send reply" });

/**
 * A finger's tap as iOS WebKit delivers it where it holds the click back:
 * the press and the lift, and no click. Returns whether the lift's
 * `touchend` went uncancelled, which lets WebKit's own mouse events follow.
 */
function tapNoClick(el: HTMLElement): boolean {
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 7 };
  const at = { clientX: 30, clientY: 30 };
  fireEvent.pointerDown(el, { ...touch, ...at });
  fireEvent.touchStart(el, { touches: [at], changedTouches: [at] });
  fireEvent.pointerUp(el, { ...touch, ...at });
  return fireEvent.touchEnd(el, { touches: [], changedTouches: [at] });
}

/** The same tap, where WebKit does send the click after the lift. */
function tapThenClick(el: HTMLElement): void {
  tapNoClick(el);
  fireEvent.mouseDown(el);
  fireEvent.mouseUp(el);
  fireEvent.click(el);
}

/**
 * A mouse press in the order a browser gives it: down, focus leaving the box
 * for what the press landed on, up, click.
 */
function mousePress(el: HTMLElement): void {
  fireEvent.pointerDown(el, { pointerType: "mouse", pointerId: 1 });
  if (fireEvent.mouseDown(el)) {
    // WebKit focuses the nearest focusable ancestor, the question.
    const item = el.closest<HTMLElement>("[data-question-id]");
    act(() => item?.focus());
  }
  fireEvent.pointerUp(el, { pointerType: "mouse", pointerId: 1 });
  fireEvent.mouseUp(el);
  fireEvent.click(el);
}

let restore: () => void;
beforeEach(() => {
  stubDraftStorage();
  vi.stubEnv("MODE", "mobile");
  restore = () => vi.unstubAllEnvs();
});
afterEach(() => {
  cleanup();
  clearMocks();
  restore();
  vi.unstubAllGlobals();
  delete document.documentElement.dataset.keyboardBar;
});

describe("one press of Send sends the reply, once", () => {
  it("a finger's tap on Send reply sends, though no click follows", async () => {
    const answer = vi.fn().mockResolvedValue(sentOk);
    const { box } = open(answer);
    type(box, "Yes, ship it.");
    await act(async () => {
      tapNoClick(sendButton());
    });
    expect(answer).toHaveBeenCalledTimes(1);
    // To whoever asked: no default recipients are declared here.
    expect(answer).toHaveBeenCalledWith(CARD, Q, "Yes, ship it.", [
      "orchestrator",
    ]);
  });

  it("a finger's tap whose click does follow sends once, not twice", async () => {
    const answer = vi.fn().mockResolvedValue(sentOk);
    const { box } = open(answer);
    type(box, "Once.");
    await act(async () => {
      tapThenClick(sendButton());
    });
    expect(answer).toHaveBeenCalledTimes(1);
  });

  it("the tap's own lift is cancelled, so focus and the keyboard stay put until it is sent", async () => {
    const answer = vi.fn(() => new Promise<CardAnswerOutcome>(() => {}));
    const { box } = open(answer);
    type(box, "Hold on.");
    let uncancelled = true;
    await act(async () => {
      uncancelled = tapNoClick(sendButton());
    });
    expect(uncancelled).toBe(false);
    expect(answer).toHaveBeenCalledTimes(1);
  });

  it("a mouse press sends once, with focus leaving the box between down and up", async () => {
    vi.unstubAllEnvs();
    const answer = vi.fn().mockResolvedValue(sentOk);
    const { box } = open(answer);
    type(box, "With a mouse.");
    await act(async () => {
      mousePress(sendButton());
    });
    expect(answer).toHaveBeenCalledTimes(1);
  });

  it("Send pressed again while the first is on its way sends nothing more", async () => {
    let land: (o: CardAnswerOutcome) => void = () => {};
    const answer = vi.fn(
      () =>
        new Promise<CardAnswerOutcome>((r) => {
          land = r;
        }),
    );
    const { box } = open(answer);
    type(box, "Patience.");
    const send = sendButton();
    await act(async () => {
      tapNoClick(send);
      tapNoClick(send);
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
    });
    expect(answer).toHaveBeenCalledTimes(1);
    await act(async () => land(sentOk));
  });
});

/**
 * DL-497: the card's "Send reply" is its one Send. The bar above the
 * keyboard helps write Markdown instead: keys that act on the selection, and
 * a Write / Preview switch whose Preview is the posted card's own rendering.
 */
describe("the bar above the keyboard on a reply box", () => {
  const bar = () => screen.getByRole("toolbar", { name: "Keyboard keys" });
  const key = (name: string) => within(bar()).getByRole("button", { name });
  const keyNames = () =>
    within(bar())
      .getAllByRole("button")
      .map((b) => b.getAttribute("aria-label") ?? b.textContent);

  it("carries the Markdown keys and the Write / Preview switch, and no Send", () => {
    const { box } = open(vi.fn(), true);
    type(box, "Hello");
    expect(keyNames()).toEqual([
      "Write",
      "Preview",
      "Bold",
      "Italic",
      "Heading",
      "List",
      "Checkbox",
      "Code",
      "Link",
      "Quote",
      "Hide keyboard",
    ]);
    // One Send for the box: its form's own.
    expect(
      within(screen.getByTestId("kanban-answer-form")).getAllByRole("button", {
        name: /send/i,
      }),
    ).toEqual([sendButton()]);
    expect(within(bar()).queryByRole("button", { name: /send/i })).toBeNull();
    expect(key("Write").getAttribute("aria-pressed")).toBe("true");
    expect(key("Preview").getAttribute("aria-pressed")).toBe("false");
  });

  it("a key wraps the selection, and with nothing selected puts its marks in with the caret between", () => {
    const { box } = open(vi.fn(), true);
    type(box, "make this bold");
    box.setSelectionRange(5, 9);
    tapNoClick(key("Bold"));
    expect(box.value).toBe("make **this** bold");
    expect([box.selectionStart, box.selectionEnd]).toEqual([7, 11]);
    expect(document.activeElement).toBe(box);

    box.setSelectionRange(box.value.length, box.value.length);
    tapNoClick(key("Italic"));
    expect(box.value).toBe("make **this** bold**");
    expect(box.selectionStart).toBe(box.value.length - 1);
    expect(box.selectionEnd).toBe(box.value.length - 1);

    // A line key starts a new line at the caret rather than reach back.
    tapNoClick(key("Quote"));
    expect(box.value).toBe("make **this** bold*\n> *");
  });

  it("Preview shows what the posted card would, Write goes back to the text", async () => {
    const answer = vi.fn().mockResolvedValue(sentOk);
    const { box } = open(answer, true);
    const typed = "**Yes**, and `ship` it.\n\n- today";
    type(box, typed);
    tapNoClick(key("Preview"));

    const preview = screen.getByRole("region", {
      name: "Preview of your reply",
    });
    expect(document.activeElement).toBe(preview);
    expect(box.hidden).toBe(true);
    // The bar stays, to switch back; the Markdown keys wait for the text.
    expect(key("Preview").getAttribute("aria-pressed")).toBe("true");
    expect((key("Bold") as HTMLButtonElement).disabled).toBe(true);
    // Rendered, not the marks as typed.
    expect(within(preview).getByText("Yes")).toBeTruthy();
    expect(preview.textContent).not.toContain("**");
    const shown = preview.querySelector("[data-card-text]")?.outerHTML;

    tapNoClick(key("Write"));
    expect(box.hidden).toBe(false);
    expect(document.activeElement).toBe(box);
    expect(box.value).toBe(typed);

    await act(async () => {
      tapNoClick(sendButton());
    });
    const posted = screen
      .getByRole("listitem", { name: ASKED })
      .querySelector("[data-entry-id] [data-card-text]");
    expect(posted?.outerHTML).toBe(shown);
  });

  it("Hide keyboard in Preview lets it go and brings the text back", async () => {
    const { box } = open(vi.fn(), true);
    type(box, "Draft");
    tapNoClick(key("Preview"));
    tapNoClick(key("Hide keyboard"));
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(screen.queryByRole("toolbar", { name: "Keyboard keys" })).toBeNull();
    expect(box.hidden).toBe(false);
    expect(box.value).toBe("Draft");
  });
});

describe("what the reader sees after Send", () => {
  it("says, under the question, that the reply is on the board", async () => {
    const answer = vi.fn().mockResolvedValue(sentOk);
    const { box } = open(answer);
    type(box, "Yes, ship it.");
    await act(async () => {
      tapNoClick(sendButton());
    });
    const item = screen.getByRole("listitem", { name: ASKED });
    expect(within(item).queryByRole("textbox")).toBeNull();
    expect(within(item).getByTestId("kanban-answer-sent").textContent).toBe(
      "Sent. Your reply is on the board.",
    );
    expect(within(item).getByText("Yes, ship it.")).toBeTruthy();
  });

  it("a refused send keeps every word in the box and says so", async () => {
    const answer = vi
      .fn()
      .mockRejectedValue({ error: "the question is closed" });
    const { box } = open(answer);
    const long = Array.from({ length: 30 }, (_, i) => `Line ${i}.`).join("\n");
    type(box, long);
    await act(async () => {
      tapNoClick(sendButton());
    });
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("the question is closed");
    expect(alert.textContent).toContain("Your text is kept.");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      long,
    );
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
  });
});
