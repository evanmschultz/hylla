// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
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
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock. Installed before any module loads.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * Typing "@" picks a recipient (DL-681): the pick is sent as data beside the
 * text, a recipient and a person link with the name, and nothing is ever
 * read out of the text. The list gets out of the way: it closes on the first
 * key that matches no one, never takes a key, and never opens inside a word,
 * so an email address types and sends untouched.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/send";
const ME = "developer";

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the board",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 3,
    comments: [
      { id: "c-builder", author: "builder", body: "Built it." },
      { id: "c-planner", author: "planner", body: "Planned it." },
    ],
    questions: [],
    outcomes: [],
    writers: ["lead", "builder", ME, "planner"],
  };
}

interface Sent {
  text: string;
  to: string[];
  links?: { key: string; target: Record<string, unknown> }[];
}

function panel() {
  const d = desktop({
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  });
  const onClose = vi.fn();
  render(
    <KanbanCardDetail
      card={boardCard()}
      person={ME}
      recipientsDefault={["lead"]}
      participants={["lead", "planner", "planning-bot", "valv"]}
      aliases={{ orchestrator: "valv" }}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={onClose}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  openPinnedBox();
  const form = screen.getByTestId("kanban-comment-form");
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  const sent = (): Sent[] =>
    d.calls("hylla_card_comment").map((a) => a.request as Sent);
  return { form, box, sent, onClose };
}

/** Types `chars` one key at a time at the end of `box`, as a keyboard does. */
function typeKeys(box: HTMLTextAreaElement, chars: string): void {
  for (const ch of chars) {
    box.focus();
    fireEvent.change(box, { target: { value: box.value + ch } });
  }
}

function backspace(box: HTMLTextAreaElement): void {
  fireEvent.change(box, { target: { value: box.value.slice(0, -1) } });
}

const list = () => screen.queryByRole("listbox", { name: "Who to mention" });

/** The names on the comment box's chips, in order. */
function chips(form: HTMLElement): string[] {
  const to = within(form).getByRole("group", { name: "To" });
  return [...to.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

async function send(form: HTMLElement): Promise<void> {
  await act(async () => {
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
  });
}

describe("typing @ in the box", () => {
  it("opens a list of who may be picked, while focus and the caret stay in the box", () => {
    const { box } = panel();
    typeKeys(box, "Ask @");
    const shown = list();
    expect(shown).not.toBeNull();
    expect(
      within(shown as HTMLElement)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["lead", "planner", "planning-bot", "valv", "builder"]);
    expect(document.activeElement).toBe(box);
    expect(box.getAttribute("aria-controls")).toBe(shown?.id);
    const active = box.getAttribute("aria-activedescendant");
    expect(active).not.toBeNull();
    expect(document.getElementById(active ?? "")?.textContent).toBe("lead");
  });

  it("narrows as the name is typed, by its current name or an older one", () => {
    const { box } = panel();
    typeKeys(box, "@plan");
    expect(
      within(list() as HTMLElement)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["planner", "planning-bot"]);
    for (let i = 0; i < 4; i++) backspace(box);
    typeKeys(box, "orch");
    expect(
      within(list() as HTMLElement)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["valv"]);
  });

  it("picks with Return: the name is a mention in the text, a recipient, and a person link sent beside the text", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "Ask @pla");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(
      document.getElementById(box.getAttribute("aria-activedescendant") ?? "")
        ?.textContent,
    ).toBe("planning-bot");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(list()).toBeNull();
    expect(box.value).toBe("Ask @planner ");
    expect(chips(form)).toEqual(["lead", "planner"]);
    typeKeys(box, "please look.");
    await send(form);
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toMatchObject({
      text: "Ask [@planner](./ref/r1) please look.",
      to: ["lead", "planner"],
      links: [{ key: "r1", target: { kind: "person", name: "planner" } }],
    });
  });

  it("picks with a press on a name, keeping focus in the box", () => {
    const { box, form } = panel();
    typeKeys(box, "@");
    const option = within(list() as HTMLElement).getByRole("option", {
      name: "valv",
    });
    const down = fireEvent.mouseDown(option);
    expect(down).toBe(false);
    fireEvent.click(option);
    expect(box.value).toBe("@valv ");
    expect(chips(form)).toEqual(["lead", "valv"]);
    expect(document.activeElement).toBe(box);
  });

  it("closes on the first key that matches no one, takes no key, and stays closed for the rest of the word", () => {
    const { box } = panel();
    typeKeys(box, "@pl");
    expect(list()).not.toBeNull();
    typeKeys(box, "x");
    expect(list()).toBeNull();
    expect(box.value).toBe("@plx");
    typeKeys(box, "yz");
    expect(list()).toBeNull();
    expect(box.value).toBe("@plxyz");
    // Return there is a new line, never a pick.
    const enter = fireEvent.keyDown(box, { key: "Enter" });
    expect(enter).toBe(true);
  });

  it("never opens inside a word, so an email address types and sends untouched", async () => {
    const { box, form, sent } = panel();
    const opened: boolean[] = [];
    for (const ch of "Mail evan@example.com or a@b.c today") {
      typeKeys(box, ch);
      opened.push(list() !== null);
    }
    expect(opened.every((o) => !o)).toBe(true);
    await send(form);
    expect(sent()[0]).toMatchObject({
      text: "Mail evan@example.com or a@b.c today",
      to: ["lead"],
    });
    expect(sent()[0].links ?? []).toEqual([]);
  });

  it("closes when the @ is taken back, and opens again on a new @", () => {
    const { box } = panel();
    typeKeys(box, "Hi @");
    expect(list()).not.toBeNull();
    backspace(box);
    expect(list()).toBeNull();
    expect(box.value).toBe("Hi ");
    typeKeys(box, "@bu");
    expect(
      within(list() as HTMLElement)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["builder"]);
  });

  it("Escape shuts the list only: the text stays, and the card stays open", () => {
    const { box, onClose } = panel();
    typeKeys(box, "@pl");
    fireEvent.keyDown(box, { key: "Escape" });
    expect(list()).toBeNull();
    expect(box.value).toBe("@pl");
    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(box);
  });

  it("does not open on pasted text, which adds no one", async () => {
    const { box, form, sent } = panel();
    box.focus();
    fireEvent.change(box, { target: { value: "@planner can you look?" } });
    expect(list()).toBeNull();
    expect(chips(form)).toEqual(["lead"]);
    await send(form);
    expect(sent()[0]).toMatchObject({
      text: "@planner can you look?",
      to: ["lead"],
    });
    expect(sent()[0].links ?? []).toEqual([]);
  });

  it("a pick is one insert over the @ and its letters, so one Undo takes it out", () => {
    const { box } = panel();
    typeKeys(box, "Ask @plan");
    const inserts: { text: string; from: number; to: number }[] = [];
    document.execCommand = ((cmd: string, _ui: boolean, value?: string) => {
      if (cmd !== "insertText" || value === undefined) return false;
      inserts.push({
        text: value,
        from: box.selectionStart,
        to: box.selectionEnd,
      });
      box.setRangeText(value, box.selectionStart, box.selectionEnd, "end");
      box.dispatchEvent(new Event("input", { bubbles: true }));
      return true;
    }) as unknown as typeof document.execCommand;
    try {
      fireEvent.keyDown(box, { key: "Enter" });
      expect(inserts).toEqual([{ text: "@planner ", from: 4, to: 9 }]);
    } finally {
      // biome-ignore lint/suspicious/noExplicitAny: jsdom has no execCommand of its own.
      delete (document as any).execCommand;
    }
  });

  it("a mention taken back out of the text is not sent: only links the text still holds go", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "Ask @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("Ask @planner ");
    fireEvent.change(box, { target: { value: "Ask planner." } });
    await send(form);
    expect(sent()[0]).toMatchObject({ text: "Ask planner." });
    expect(sent()[0].links ?? []).toEqual([]);
  });

  it("a mention alone never sends: taken off the To row, its name is plain text and nothing goes to it", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "Ask @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove planner" }),
    );
    expect(chips(form)).toEqual(["lead"]);
    expect(box.value).toBe("Ask @planner ");
    await send(form);
    expect(sent()[0]).toMatchObject({ text: "Ask @planner ", to: ["lead"] });
    expect(sent()[0].links ?? []).toEqual([]);
  });

  it("with no one picked, Send waits: a typed @name addresses no one", async () => {
    const { box, form, sent } = panel();
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    box.focus();
    fireEvent.change(box, { target: { value: "@planner can you look?" } });
    const sendButton = within(form).getByRole("button", {
      name: "Send comment",
    });
    expect(sendButton.getAttribute("aria-disabled")).toBe("true");
    await send(form);
    expect(sent()).toHaveLength(0);
  });

  it("shows a pick as the name, highlighted, never as link syntax; the link still sends", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "Ask @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    typeKeys(box, "and @va");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("Ask @planner and @valv ");
    expect(box.value).not.toMatch(/\]\(|\.\/ref\/|\[/);
    const marks = [...form.querySelectorAll("[data-mention-shown]")];
    expect(marks.map((m) => m.textContent)).toEqual(["@planner", "@valv"]);
    expect(marks.every((m) => m.closest("[aria-hidden='true']"))).toBe(true);
    typeKeys(box, "now.");
    await send(form);
    expect(sent()[0]).toMatchObject({
      text: "Ask [@planner](./ref/r1) and [@valv](./ref/r2) now.",
      links: [
        { key: "r1", target: { kind: "person", name: "planner" } },
        { key: "r2", target: { kind: "person", name: "valv" } },
      ],
    });
  });

  it("an edit before a mention keeps it; one inside its name makes it plain words", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "@plan");
    fireEvent.keyDown(box, { key: "Enter" });
    typeKeys(box, "look");
    fireEvent.change(box, { target: { value: `Hi ${box.value}` } });
    expect(box.value).toBe("Hi @planner look");
    expect(
      [...form.querySelectorAll("[data-mention-shown]")].map(
        (m) => m.textContent,
      ),
    ).toEqual(["@planner"]);
    fireEvent.change(box, { target: { value: "Hi @plaXnner look" } });
    expect(form.querySelectorAll("[data-mention-shown]")).toHaveLength(0);
    await send(form);
    expect(sent()[0]).toMatchObject({ text: "Hi @plaXnner look" });
    expect(sent()[0].links ?? []).toEqual([]);
  });

  it("a mention edited into plain words takes off the To row the name its pick added", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "Ask @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(chips(form)).toEqual(["lead", "planner"]);
    typeKeys(box, "now");
    fireEvent.change(box, { target: { value: "Ask @plannr now" } });
    expect(form.querySelectorAll("[data-mention-shown]")).toHaveLength(0);
    expect(chips(form)).toEqual(["lead"]);
    await send(form);
    expect(sent()[0]).toMatchObject({ text: "Ask @plannr now", to: ["lead"] });
  });

  it("a mention edited into plain words leaves a name the To row had by default or by hand", async () => {
    const { box, form, sent } = panel();
    // valv by hand, before any pick; lead by default.
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      {
        key: "Enter",
      },
    );
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "valv",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    expect(chips(form)).toEqual(["lead", "valv"]);
    box.focus();
    typeKeys(box, "@lea");
    fireEvent.keyDown(box, { key: "Enter" });
    typeKeys(box, "and @va");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("@lead and @valv ");
    fireEvent.change(box, { target: { value: "@lad and @vlv " } });
    expect(form.querySelectorAll("[data-mention-shown]")).toHaveLength(0);
    expect(chips(form)).toEqual(["lead", "valv"]);
    await send(form);
    expect(sent()[0]).toMatchObject({ to: ["lead", "valv"] });
  });

  it("a name two picks mention stays while either mention does", () => {
    const { box, form } = panel();
    typeKeys(box, "@plan");
    fireEvent.keyDown(box, { key: "Enter" });
    typeKeys(box, "and @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("@planner and @planner ");
    expect(chips(form)).toEqual(["lead", "planner"]);
    // The first, whose pick added planner, edited: the second still names it.
    fireEvent.change(box, { target: { value: "@plnner and @planner " } });
    expect(chips(form)).toEqual(["lead", "planner"]);
    // The second edited too: no pick names planner now.
    fireEvent.change(box, { target: { value: "@plnner and @plnner " } });
    expect(chips(form)).toEqual(["lead"]);
  });

  it("a name the person puts back by hand once its pick is undone stays on the To row", async () => {
    const { box, form } = panel();
    const addByHand = async (name: string) => {
      fireEvent.keyDown(
        within(form).getByRole("button", { name: "Add recipient" }),
        { key: "Enter" },
      );
      fireEvent.click(
        within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
          name,
        }),
      );
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    };
    typeKeys(box, "@plan");
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.change(box, { target: { value: "@plnner " } });
    expect(chips(form)).toEqual(["lead"]);
    await addByHand("planner");
    expect(chips(form)).toEqual(["lead", "planner"]);
    box.focus();
    typeKeys(box, "ok");
    expect(chips(form)).toEqual(["lead", "planner"]);
  });

  it("a name taken off by hand and put back is the person's: a later pick of it, edited, leaves it", async () => {
    const { box, form } = panel();
    typeKeys(box, "@plan");
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove planner" }),
    );
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "planner",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    expect(chips(form)).toEqual(["lead", "planner"]);
    box.focus();
    typeKeys(box, " and @plan");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("@planner  and @planner ");
    fireEvent.change(box, { target: { value: "@planner  and @plnner " } });
    expect(chips(form)).toEqual(["lead", "planner"]);
  });

  it("a pick sent is forgotten: the next comment's name added by hand stays as the text changes", async () => {
    const { box, form, sent } = panel();
    typeKeys(box, "@plan");
    fireEvent.keyDown(box, { key: "Enter" });
    typeKeys(box, "go");
    await send(form);
    expect(sent()).toHaveLength(1);
    expect(box.value).toBe("");
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "planner",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    box.focus();
    typeKeys(box, "next");
    expect(chips(form)).toContain("planner");
  });

  it("types fast past an @ that matches no one, losing no key", () => {
    const { box } = panel();
    const typed = "x @zzz@yyy @ @@ plain";
    typeKeys(box, typed);
    expect(box.value).toBe(typed);
    expect(list()).toBeNull();
  });
});
