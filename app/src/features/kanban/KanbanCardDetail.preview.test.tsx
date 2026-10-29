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
    // A reply starts with the card's own recipients.
    to: [...DEFAULT_TO],
  };
}

type Sent = { text: string; to: string[] };

/**
 * The desktop's comment command, handed what the client sent. With `hold`,
 * held until `land` is called, so a test sees the box while the send is on
 * its way; with `refuse`, refused, as a send that did not land.
 */
function commentDesk({
  hold = false,
  refuse = false,
}: {
  hold?: boolean;
  refuse?: boolean;
} = {}) {
  const sent: Sent[] = [];
  let land: () => void = () => {};
  const d = replyDesktop(vi.fn(), undefined, {
    hylla_card_comment: ({ request }) => {
      const r = request as { text: string; to: string[] };
      sent.push({ text: r.text, to: r.to });
      if (refuse) throw { error: "The comment was refused." };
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

/**
 * WebKit's rule for a focused box that is disabled, which jsdom does not
 * keep: focus goes to the page, and enabling the box again brings none back.
 * Measured on the phone's simulator, where the keyboard and the bar over it
 * went with every send. Kept here, so a box disabled while it holds focus
 * loses it in the test as it does on the phone, and counted, so a test can
 * say it never was.
 */
function webkitDisabledFocus(box: HTMLTextAreaElement): {
  readonly lost: number;
  stop: () => void;
} {
  let lost = 0;
  const watch = new MutationObserver(() => {
    if (box.disabled && document.activeElement === box) {
      lost += 1;
      box.blur();
    }
  });
  watch.observe(box, { attributes: true, attributeFilter: ["disabled"] });
  return {
    get lost() {
      return lost;
    },
    stop: () => watch.disconnect(),
  };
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

  it("a send landing with focus in the preview gives it to the box, not the page", async () => {
    const { form, box, desk } = open(commentDesk({ hold: true }));
    fireEvent.change(box, { target: { value: "Read, then sent." } });
    fireEvent.click(choice(form, "Rendered"));
    // Tabbed into to scroll it, then Send pressed with the pointer, whose
    // press keeps focus where it is.
    const preview = previewOf() as HTMLElement;
    act(() => preview.focus());
    expect(fireEvent.mouseDown(sendButton(form))).toBe(false);
    await act(async () => {
      fireEvent.click(sendButton(form));
    });
    expect(document.activeElement).toBe(preview);
    await act(async () => desk.land());
    // The preview goes with the send: its focus would go to the page with it.
    expect(previewOf()).toBeNull();
    expect(document.activeElement).toBe(box);
  });

  it("a send that did not land keeps the text and the preview the person sent from", async () => {
    const { form, box, desk } = open(commentDesk({ refuse: true }));
    fireEvent.change(box, { target: { value: AT_SIGNS } });
    fireEvent.click(choice(form, "Rendered"));
    await act(async () => {
      fireEvent.click(sendButton(form));
    });
    await within(form).findByText("Comment not saved");
    expect(desk.sent).toEqual([{ text: AT_SIGNS, to: DEFAULT_TO }]);
    expect(previewOf()).not.toBeNull();
    expect(box.hidden).toBe(true);
    expect(choice(form, "Rendered").getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(choice(form, "Raw"));
    expect(box.value).toBe(AT_SIGNS);
  });

  it("is not on a folded box's line: only the label shows there", () => {
    const { form } = open();
    expect(theSwitch(form)).toBeTruthy();
    const fold = within(form).getByTestId("composer-fold");
    fireEvent.click(fold);
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(
      within(form).queryByRole("group", { name: "Show your comment as" }),
    ).toBeNull();
    fireEvent.click(fold);
    expect(theSwitch(form)).toBeTruthy();
  });

  it("Ctrl+Enter sends with focus kept in the box, never disabled under it", async () => {
    const { form, box, desk } = open(commentDesk({ hold: true }));
    const webkit = webkitDisabledFocus(box);
    try {
      act(() => box.focus());
      fireEvent.change(box, { target: { value: "Sent by keys." } });
      await act(async () => {
        fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
      });
      expect(desk.sent).toEqual([{ text: "Sent by keys.", to: DEFAULT_TO }]);
      // Held while it goes: said, and what is typed meanwhile is not taken.
      // Send says it cannot be pressed, and stays pressable, so a press on it
      // lands on it and not on what is under it.
      expect(sendButton(form).disabled).toBe(false);
      expect(sendButton(form).getAttribute("aria-disabled")).toBe("true");
      // A second press while it goes takes no focus and sends nothing.
      expect(fireEvent.mouseDown(sendButton(form))).toBe(false);
      fireEvent.click(sendButton(form));
      expect(desk.sent).toHaveLength(1);
      expect(box.getAttribute("aria-busy")).toBe("true");
      expect(box.getAttribute("aria-readonly")).toBe("true");
      fireEvent.change(box, { target: { value: "Sent by keys. More" } });
      expect(box.value).toBe("Sent by keys.");
      await act(async () => desk.land());
      expect(webkit.lost).toBe(0);
      expect(document.activeElement).toBe(box);
      expect(box.value).toBe("");
      expect(box.hasAttribute("aria-busy")).toBe(false);
      fireEvent.change(box, { target: { value: "Next." } });
      expect(box.value).toBe("Next.");
    } finally {
      webkit.stop();
    }
  });

  it("with nobody picked, an email or code holding an at-sign addresses no one, so Send waits, previewed or not", () => {
    const { form, box } = open();
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    fireEvent.change(box, {
      target: { value: "Mail evan@example.com about `@Override`." },
    });
    expect(sendButton(form).getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(choice(form, "Rendered"));
    expect(sendButton(form).getAttribute("aria-disabled")).toBe("true");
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

  // Under WebKit's rule (`webkitDisabledFocus`): a box disabled for the send
  // gave its focus to the page, so the keyboard and the bar went, and the
  // person had to tap the box again to write the next one.
  it("focus and the keyboard stay in the box through a send, and the bar is back with Write on once it lands", async () => {
    const { form, box, desk } = open(commentDesk({ hold: true }), true);
    const webkit = webkitDisabledFocus(box);
    try {
      act(() => box.focus());
      fireEvent.change(box, { target: { value: "First." } });
      expect(bar()).not.toBeNull();
      await act(async () => {
        tapNoClick(sendButton(form));
      });
      expect(desk.sent).toEqual([{ text: "First.", to: DEFAULT_TO }]);
      // Held while it is sent, with focus in it, so the keyboard stays up;
      // the bar, whose keys have nothing to act on, stands aside meanwhile.
      expect(box.getAttribute("aria-busy")).toBe("true");
      expect(document.activeElement).toBe(box);
      expect(bar()).toBeNull();
      await act(async () => desk.land());
      expect(webkit.lost).toBe(0);
      expect(document.activeElement).toBe(box);
      expect(box.value).toBe("");
      expect(bar()).not.toBeNull();
      expect(key("Write").getAttribute("aria-pressed")).toBe("true");
      expect(key("Bold")).toHaveProperty("disabled", false);
    } finally {
      webkit.stop();
    }
  });

  // iOS raises no keyboard for focus given once a send lands, outside any
  // press: a box focused then drew its ring with no keyboard, took no
  // typing, and held the bar in the tab bar's place.
  it("a send from the preview that lands brings Write back with nothing claiming focus, and the bar gives way", async () => {
    const { form, box, desk } = open(commentDesk({ hold: true }), true);
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "From the preview." } });
    tapNoClick(key("Preview"));
    expect(document.activeElement).toBe(previewOf());
    await act(async () => {
      tapNoClick(sendButton(form));
    });
    await act(async () => desk.land());
    expect(previewOf()).toBeNull();
    expect(box.hidden).toBe(false);
    expect(box.value).toBe("");
    // Nothing in the form claims focus: no ring on the box, and the form is
    // not written in.
    expect(form.contains(document.activeElement)).toBe(false);
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(form.hasAttribute("data-composer-writing")).toBe(false);
    expect(bar()).toBeNull();
    // A tap on the box writes the next one, Write on.
    act(() => box.focus());
    expect(bar()).not.toBeNull();
    expect(key("Write").getAttribute("aria-pressed")).toBe("true");
  });

  // A quick double tap: the first sends, the send lands before the second,
  // and the second found Send `disabled`, so the press went through to the
  // page under it, which took focus, and the keyboard, from the box.
  it("a second tap on Send once the send has landed keeps focus in the box and sends nothing", async () => {
    const { form, box, desk } = open(commentDesk(), true);
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "Once." } });
    await act(async () => {
      tapNoClick(sendButton(form));
    });
    expect(desk.sent).toEqual([{ text: "Once.", to: DEFAULT_TO }]);
    expect(box.value).toBe("");
    const send = sendButton(form);
    // Says it cannot send, and still takes the press.
    expect(send.disabled).toBe(false);
    expect(send.getAttribute("aria-disabled")).toBe("true");
    // The press moves no focus: neither its pointer's press nor its lift.
    expect(fireEvent.mouseDown(send)).toBe(false);
    const touch = { pointerType: "touch", isPrimary: true, pointerId: 9 };
    const at = { clientX: 30, clientY: 30 };
    await act(async () => {
      fireEvent.pointerDown(send, { ...touch, ...at });
      fireEvent.pointerUp(send, { ...touch, ...at });
      expect(
        fireEvent.touchEnd(send, { touches: [], changedTouches: [at] }),
      ).toBe(false);
      fireEvent.click(send);
    });
    expect(desk.sent).toHaveLength(1);
    expect(document.activeElement).toBe(box);
    expect(bar()).not.toBeNull();
  });
});
