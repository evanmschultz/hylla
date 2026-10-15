// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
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
import { replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * Checking how a comment will look before sending it (card aeab5a86): a
 * Rendered / Raw switch on the desktop, Write / Preview on the bar above the
 * phone's keyboard. Switching never loses the text or who it goes to, and
 * the preview never sends, nor decides who it goes to (DL-636: an at-sign in
 * text is just text).
 */

const CARD = "hylla.work@main/card/preview";
const ME = "developer";
const DEFAULT_TO = ["lead"];

/** Emails and code holding at-signs, none of them anyone to address. */
const AT_SIGNS = [
  "Mail **evan@example.com** or ops@example.org.",
  "",
  "Use `@Override` here:",
  "",
  "```",
  "@decorator",
  "def run(): pass",
  "```",
].join("\n");

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Preview a comment",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: ["lead", ME],
  };
}

type Sent = { text: string; to: string[] };

/**
 * The desktop's comment command, handed what the client sent. Held until
 * `land` is called, so a test sees the box while the send is on its way.
 */
function commentDesk(hold = false) {
  const sent: Sent[] = [];
  let land: () => void = () => {};
  const d = replyDesktop(vi.fn(), undefined, {
    hylla_card_comment: ({ request }) => {
      const r = request as { text: string; to: string[] };
      sent.push({ text: r.text, to: r.to });
      const made = {
        node_id: "hylla.work@main/comment/new",
        card_id: CARD,
        attached: 0,
      };
      return hold
        ? new Promise((resolve) => {
            land = () => resolve(made);
          })
        : made;
    },
  });
  return { client: d.client, sent, land: () => land() };
}

function open(desk = commentDesk(), withBar = false) {
  render(
    <>
      {withBar && <KeyboardBar />}
      <KanbanCardDetail
        card={boardCard()}
        person={ME}
        recipientsDefault={DEFAULT_TO}
        client={desk.client}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />
    </>,
  );
  openPinnedBox();
  const form = screen.getByTestId("kanban-comment-form");
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  return { desk, form, box };
}

const sendButton = (form: HTMLElement) =>
  within(form).getByRole<HTMLButtonElement>("button", {
    name: /send comment|sending/i,
  });

const previewOf = () =>
  screen.queryByRole("region", { name: "Preview of your comment" });

/** The names on the comment box's chips, in order. */
function chips(form: HTMLElement): string[] {
  return [...form.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

/** A finger's tap as iOS WebKit delivers it: press and lift, no click. */
function tapNoClick(el: HTMLElement): void {
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 7 };
  const at = { clientX: 30, clientY: 30 };
  fireEvent.pointerDown(el, { ...touch, ...at });
  fireEvent.touchStart(el, { touches: [at], changedTouches: [at] });
  fireEvent.pointerUp(el, { ...touch, ...at });
  fireEvent.touchEnd(el, { touches: [], changedTouches: [at] });
}

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  delete document.documentElement.dataset.keyboardBar;
});

describe("on the desktop, a Rendered / Raw switch on the comment box", () => {
  const theSwitch = (form: HTMLElement) =>
    within(form).getByRole("group", { name: "Show your comment as" });
  const choice = (form: HTMLElement, name: "Rendered" | "Raw") =>
    within(theSwitch(form)).getByRole("button", { name });

  it("is on the box's label line, named, starting at Raw, the text as written", () => {
    const { form, box } = open();
    const head = form.querySelector("[data-composer-head]") as HTMLElement;
    expect(head.contains(theSwitch(form))).toBe(true);
    expect(choice(form, "Raw").getAttribute("aria-pressed")).toBe("true");
    expect(choice(form, "Rendered").getAttribute("aria-pressed")).toBe("false");
    // Its own buttons: a press never submits the form.
    expect(choice(form, "Rendered").getAttribute("type")).toBe("button");
    // Icons, named by their words and showing them on hover: the words would
    // not share the line with the label at the smallest window, and a second
    // line takes the room the "To" row and Send are fitted to. The height
    // itself is measured on the real app (`tests/real-app/compose.test.ts`).
    for (const name of ["Rendered", "Raw"] as const) {
      const b = choice(form, name);
      expect(b.textContent).toBe("");
      expect(b.title).toBe(name);
      expect(b.querySelector("svg")).not.toBeNull();
    }
    expect(box.hidden).toBe(false);
    expect(previewOf()).toBeNull();
  });

  it("Rendered shows the posted rendering in place, keeps focus on the switch, and Raw brings back every word and every recipient", () => {
    const { form, box } = open();
    act(() => box.focus());
    fireEvent.change(box, { target: { value: AT_SIGNS } });
    const rendered = choice(form, "Rendered");
    act(() => rendered.focus());
    fireEvent.click(rendered);

    const preview = previewOf() as HTMLElement;
    expect(preview).not.toBeNull();
    expect(box.hidden).toBe(true);
    expect(document.activeElement).toBe(rendered);
    expect(rendered.getAttribute("aria-pressed")).toBe("true");
    // A tab stop, so a keyboard can scroll a long one.
    expect(preview.tabIndex).toBe(0);
    // Rendered, at-signs and all: the bold email, the inline code and the
    // fenced block, never the marks as typed.
    expect(preview.textContent).not.toContain("**");
    expect(within(preview).getByText("evan@example.com")).toBeTruthy();
    const code = [...preview.querySelectorAll("code")].map(
      (c) => c.textContent,
    );
    expect(code).toContain("@Override");
    expect(preview.textContent).toContain("@decorator");
    expect(preview.textContent).not.toContain("```");
    expect(chips(form)).toEqual(DEFAULT_TO);

    fireEvent.click(choice(form, "Raw"));
    expect(box.hidden).toBe(false);
    expect(box.value).toBe(AT_SIGNS);
    expect(previewOf()).toBeNull();
    expect(chips(form)).toEqual(DEFAULT_TO);
  });

  it("stays shown while focus moves on, so Send is where the pointer pressed it", () => {
    const { form, box } = open();
    fireEvent.change(box, { target: { value: "*Draft*" } });
    fireEvent.click(choice(form, "Rendered"));
    const preview = previewOf() as HTMLElement;
    act(() => preview.focus());
    act(() => sendButton(form).focus());
    expect(previewOf()).not.toBeNull();
    expect(box.hidden).toBe(true);
  });

  it("never sends from the preview: Ctrl+Enter there does nothing", async () => {
    const { form, box, desk } = open();
    fireEvent.change(box, { target: { value: "Not yet." } });
    fireEvent.click(choice(form, "Rendered"));
    const preview = previewOf() as HTMLElement;
    await act(async () => {
      fireEvent.keyDown(preview, { key: "Enter", ctrlKey: true });
      fireEvent.keyDown(preview, { key: "Enter", metaKey: true });
    });
    expect(desk.sent).toEqual([]);
  });

  it("Send while previewing sends the text as written to exactly who is picked, and the box comes back empty to write in", async () => {
    const { form, box, desk } = open();
    fireEvent.change(box, { target: { value: AT_SIGNS } });
    fireEvent.click(choice(form, "Rendered"));
    await act(async () => {
      fireEvent.click(sendButton(form));
    });
    // Nobody named by an at-sign in the text is added (DL-636).
    expect(desk.sent).toEqual([{ text: AT_SIGNS, to: DEFAULT_TO }]);
    expect(previewOf()).toBeNull();
    expect(box.hidden).toBe(false);
    expect(box.value).toBe("");
    expect(choice(form, "Raw").getAttribute("aria-pressed")).toBe("true");
  });

  it("with nobody picked, an email or code holding an at-sign addresses no one, so Send waits, previewed or not", () => {
    const { form, box } = open();
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    fireEvent.change(box, {
      target: { value: "Mail evan@example.com about `@Override`." },
    });
    expect(sendButton(form).disabled).toBe(true);
    fireEvent.click(choice(form, "Rendered"));
    expect(sendButton(form).disabled).toBe(true);
    expect(chips(form)).toEqual([]);
  });
});

describe("on the phone", () => {
  beforeEach(() => vi.stubEnv("MODE", "mobile"));
  const bar = () => screen.queryByRole("toolbar", { name: "Keyboard keys" });
  const key = (name: string) =>
    within(bar() as HTMLElement).getByRole("button", { name });

  it("has no second switch on the label line: Write / Preview are on the bar", () => {
    const { form } = open(commentDesk(), true);
    expect(
      within(form).queryByRole("group", { name: "Show your comment as" }),
    ).toBeNull();
  });

  it("Preview and Write keep every word and every recipient, and Send goes to exactly them", async () => {
    const { form, box, desk } = open(commentDesk(), true);
    act(() => box.focus());
    fireEvent.change(box, { target: { value: AT_SIGNS } });
    tapNoClick(key("Preview"));
    const preview = previewOf() as HTMLElement;
    expect(within(preview).getByText("evan@example.com")).toBeTruthy();
    expect(chips(form)).toEqual(DEFAULT_TO);
    tapNoClick(key("Write"));
    expect(box.value).toBe(AT_SIGNS);
    expect(chips(form)).toEqual(DEFAULT_TO);
    await act(async () => {
      tapNoClick(sendButton(form));
    });
    expect(desk.sent).toEqual([{ text: AT_SIGNS, to: DEFAULT_TO }]);
  });

  it("the bar comes back once the comment is sent, with focus still in the box, without a second tap", async () => {
    const { form, box, desk } = open(commentDesk(true), true);
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "First." } });
    expect(bar()).not.toBeNull();
    await act(async () => {
      tapNoClick(sendButton(form));
    });
    // Locked while it is sent: no keyboard is up for it.
    expect(box.disabled).toBe(true);
    expect(bar()).toBeNull();
    await act(async () => desk.land());
    expect(box.disabled).toBe(false);
    expect(document.activeElement).toBe(box);
    expect(bar()).not.toBeNull();
    expect(key("Write").getAttribute("aria-pressed")).toBe("true");
  });
});
