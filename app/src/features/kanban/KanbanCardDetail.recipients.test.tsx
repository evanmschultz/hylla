// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { namesInWords } from "./Composer";
import { unfold } from "./cardOpening.test-support";
import { type AnswerDesk, replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { answerToKey, commentToKey, keepRecipients } from "./keptRecipients";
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
 * Who what the reader writes on a card goes to (DL-554): the default
 * recipients unless they pick otherwise, and Respond and Respond all, which
 * address exactly whom they say (DL-555 item 3). Then how far each item has
 * got with each recipient (DL-439 item 7).
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/send";
const ME = "developer";
const DEFAULT_TO = ["lead"];
const AT = "2026-10-07T12:00:00Z";

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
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
      { id: "c-mine", author: ME, body: "Thanks." },
      { id: "c-planner", author: "planner", body: "Planned it." },
    ],
    questions: [],
    outcomes: [],
    writers: ["lead", "builder", ME, "planner"],
    // Made for the defaults, as a card made with no one else picked is.
    to: [...DEFAULT_TO],
    ...over,
  };
}

/**
 * The desktop behind Hylla's own client: its comment and reply commands save
 * and are handed what the client sent, field by field, so a test reads who
 * each send went to as the desktop received it.
 */
function client() {
  const comment = vi.fn(
    (
      _card: string,
      _key: string,
      _text: string,
      _to: string[],
      _attachments: string[],
    ) => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  );
  const answer = vi.fn<AnswerDesk>(() => ({
    answer_id: "hylla.work@main/answer/new",
    run_id: null,
    step_key: null,
    run_status: null,
  }));
  const d = replyDesktop(answer, undefined, {
    hylla_card_comment: ({ request }) => {
      const r = request as {
        card_id: string;
        key: string;
        text: string;
        to: string[];
        attachments?: string[];
      };
      return comment(r.card_id, r.key, r.text, r.to, r.attachments ?? []);
    },
  });
  return { client: d.client, comment, answer };
}

function panel(
  card: KanbanFreeCard,
  c = client(),
  known: {
    participants?: readonly string[];
    aliases?: Record<string, string>;
    defaults?: readonly string[];
  } = {},
) {
  render(
    <KanbanCardDetail
      card={card}
      person={ME}
      recipientsDefault={known.defaults ?? DEFAULT_TO}
      participants={known.participants}
      aliases={known.aliases}
      client={c.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  // The box starts folded; the person opens it to write.
  openPinnedBox();
  return c;
}

const entry = (id: string) =>
  document.querySelector<HTMLElement>(`[data-entry-id="${id}"]`) as HTMLElement;

/** The names on the comment box's chips, in order. */
function chips(): string[] {
  const to = within(screen.getByTestId("kanban-comment-form")).getByRole(
    "group",
    { name: "To" },
  );
  return [...to.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

/**
 * Lays the chips out as a narrow screen would: `onSecondLine` starts a line
 * under the first chip. jsdom lays nothing out.
 */
function chipsWrapAt(onSecondLine: string): () => void {
  const top = vi
    .spyOn(HTMLElement.prototype, "offsetTop", "get")
    .mockImplementation(function (this: HTMLElement) {
      return this.dataset.recipient === onSecondLine ? 60 : 0;
    });
  const height = vi
    .spyOn(HTMLElement.prototype, "offsetHeight", "get")
    .mockReturnValue(44);
  return () => {
    top.mockRestore();
    height.mockRestore();
  };
}

async function sendComment(text: string): Promise<void> {
  const form = screen.getByTestId("kanban-comment-form");
  fireEvent.change(within(form).getByRole("textbox"), {
    target: { value: text },
  });
  await act(async () => {
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
  });
}

describe("the comment box's recipients", () => {
  it("start as the default recipients, and a send goes to exactly them", async () => {
    const c = panel(boardCard());
    expect(chips()).toEqual(DEFAULT_TO);
    await sendComment("Looks right.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Looks right.",
      DEFAULT_TO,
      [],
    );
  });

  it("start without a default taken off this card, and a send goes without it; another card still has it (DL-694)", async () => {
    // The card no longer goes to lead: a recipients change took lead off.
    const off = boardCard({
      to: ["planner"],
      comments: [{ id: "c-builder", author: "builder", body: "Built it." }],
      history: [
        {
          id: "c-off",
          author: ME,
          body: "Took lead off.",
          change: { action: "recipients", removed: ["lead"] },
        },
      ],
    });
    const c = panel(off, client(), { defaults: ["lead", "planner"] });
    expect(chips()).toEqual(["planner"]);
    await sendComment("Without lead.");
    expect(c.comment).toHaveBeenLastCalledWith(
      CARD,
      expect.any(String),
      "Without lead.",
      ["planner"],
      [],
    );
    // After the send, the next comment still starts without lead.
    expect(chips()).toEqual(["planner"]);
    cleanup();
    panel(
      {
        ...boardCard({ to: ["lead", "planner"] }),
        id: "hylla.work@main/card/other",
      },
      client(),
      { defaults: ["lead", "planner"] },
    );
    expect(chips()).toEqual(["lead", "planner"]);
  });

  // The order a send kept on the device is a list of its own: read as it
  // was, a default the card took off after it came back pre-ticked.
  it("start without a default taken off this card after a send kept its order (DL-694)", async () => {
    const defaults = { defaults: ["lead", "orchestrator"] };
    const before = boardCard({ to: [ME, "lead", "orchestrator"] });
    const c = panel(before, client(), defaults);
    expect(chips()).toEqual(["lead", "orchestrator"]);
    fireEvent.click(screen.getByRole("button", { name: "Remove lead" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "lead",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await sendComment("Orchestrator first.");
    expect(c.comment).toHaveBeenLastCalledWith(
      CARD,
      expect.any(String),
      "Orchestrator first.",
      ["orchestrator", "lead"],
      [],
    );
    expect(chips()).toEqual(["orchestrator", "lead"]);
    cleanup();
    // "Change who gets this card" then took orchestrator off.
    const after = boardCard({
      to: [ME, "lead"],
      history: [
        {
          id: "c-off",
          author: ME,
          body: "Removed orchestrator.",
          change: { action: "recipients", removed: ["orchestrator"] },
        },
      ],
    });
    const d = panel(after, client(), defaults);
    expect(chips()).toEqual(["lead"]);
    await sendComment("Lead only.");
    expect(d.comment).toHaveBeenLastCalledWith(
      CARD,
      expect.any(String),
      "Lead only.",
      ["lead"],
      [],
    );
  });

  it("keep a default the person ticks back on the To row after the card took it off (DL-694 item 2)", async () => {
    const off = boardCard({
      to: [ME, "lead"],
      history: [
        {
          id: "c-off",
          author: ME,
          body: "Removed orchestrator.",
          change: { action: "recipients", removed: ["orchestrator"] },
        },
      ],
    });
    const defaults = { defaults: ["lead", "orchestrator"] };
    panel(off, client(), defaults);
    expect(chips()).toEqual(["lead"]);
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "orchestrator",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(chips()).toEqual(["lead", "orchestrator"]);
    cleanup();
    panel(off, client(), defaults);
    expect(chips()).toEqual(["lead", "orchestrator"]);
  });

  it("start with a default added back to the card it was taken off (DL-694 item 2)", () => {
    panel(
      boardCard({
        to: ["planner", "lead"],
        history: [
          {
            id: "c-off",
            author: ME,
            body: "Took lead off.",
            change: { action: "recipients", removed: ["lead"] },
          },
          {
            id: "c-on",
            author: ME,
            body: "Added lead.",
            change: { action: "recipients", added: ["lead"] },
          },
        ],
      }),
      client(),
      { defaults: ["lead", "planner"] },
    );
    // In the order the card names them.
    expect(chips()).toEqual(["planner", "lead"]);
  });

  it("start as the card's own recipients, never the board's defaults, and again after a send (card 98ade94c item 4)", async () => {
    const c = panel(boardCard({ to: ["planner"] }), client(), {
      defaults: ["lead"],
    });
    expect(chips()).toEqual(["planner"]);
    await sendComment("To planner.");
    expect(c.comment).toHaveBeenLastCalledWith(
      CARD,
      expect.any(String),
      "To planner.",
      ["planner"],
      [],
    );
    expect(chips()).toEqual(["planner"]);
  });

  for (const build of ["desktop", "phone"] as const) {
    it(`start with the card's author where the card names no one, which the reader can untick (${build})`, async () => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
      const c = panel(boardCard({ to: [ME] }));
      expect(chips()).toEqual(["lead"]);
      fireEvent.click(screen.getByRole("button", { name: "Remove lead" }));
      expect(chips()).toEqual([]);
      await sendComment("Who gets this?");
      expect(c.comment).not.toHaveBeenCalled();
    });

    it(`start with exactly whom the card names, its author not added (${build})`, () => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
      panel(boardCard({ to: ["planner", "builder"] }));
      expect(chips()).toEqual(["planner", "builder"]);
    });
  }

  it("start with no one on the reader's own card that names no one, and Send waits for a pick", async () => {
    const c = panel(boardCard({ author: ME, to: [] }));
    expect(chips()).toEqual([]);
    await sendComment("Who gets this?");
    expect(c.comment).not.toHaveBeenCalled();
  });

  it("offer the default recipients and the card's writers, never the reader", async () => {
    panel(boardCard());
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitemcheckbox")
        .map((o) => o.textContent),
    ).toEqual(["lead", "builder", "planner"]);
  });

  it("offer every session the board knows too, though it has not written here (DL-619)", async () => {
    const c = panel(boardCard(), client(), {
      participants: ["lead", "valv", "orch", ME],
    });
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitemcheckbox")
        .map((o) => o.textContent),
    ).toEqual(["lead", "valv", "orch", "builder", "planner"]);
    fireEvent.click(
      within(menu).getByRole("menuitemcheckbox", { name: "valv" }),
    );
    await sendComment("Valv, see this.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Valv, see this.",
      ["lead", "valv"],
      [],
    );
  });

  it("never send with no one picked, whatever @name the text types: nothing is read out of it (DL-681 item 2)", async () => {
    const c = panel(boardCard());
    fireEvent.click(screen.getByRole("button", { name: "Remove lead" }));
    expect(chips()).toEqual([]);
    await sendComment("@planner can you look?");
    expect(c.comment).not.toHaveBeenCalled();
  });

  // A kept pick the board no longer offers, as a session gone quiet, is
  // listed only while it is picked. Taken off with the list open, it stays
  // there, unticked, until the list shuts: gone from under the press, the
  // keyboard's focus went with it and a slip could not be put back.
  it("keep a picked name the board does not offer in the open list once taken off, until the list shuts", async () => {
    keepRecipients(commentToKey(CARD), ["lead", "stranger"]);
    panel(boardCard());
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    const listed = () =>
      within(menu)
        .getAllByRole("menuitemcheckbox")
        .map((o) => [o.textContent, o.getAttribute("aria-checked")]);
    expect(listed()).toContainEqual(["stranger", "true"]);
    const stranger = within(menu).getByRole("menuitemcheckbox", {
      name: "stranger",
    });
    act(() => stranger.focus());
    fireEvent.click(stranger);
    await waitFor(() => expect(chips()).toEqual(["lead"]));
    expect(listed()).toContainEqual(["stranger", "false"]);
    // The same item, still where focus was, so the keyboard goes on from it.
    expect(
      within(menu).getByRole("menuitemcheckbox", { name: "stranger" }),
    ).toBe(stranger);
    expect(document.activeElement).toBe(stranger);
    // A slip put back from the same place.
    fireEvent.click(stranger);
    await waitFor(() => expect(chips()).toEqual(["lead", "stranger"]));
    fireEvent.click(stranger);
    await waitFor(() => expect(chips()).toEqual(["lead"]));
    // Shut, it is offered no more: nobody picks it, and the board does not.
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const again = await screen.findByRole("menu");
    expect(
      within(again).queryByRole("menuitemcheckbox", { name: "stranger" }),
    ).toBeNull();
  });

  it("show an older name once, by the name it goes by now", async () => {
    panel(
      boardCard({
        author: "orchestrator",
        comments: [
          { id: "c-orch", author: "orch", body: "Renamed." },
          { id: "c-old", author: "hylla-main", body: "Before." },
        ],
        writers: ["orchestrator", "orch", "hylla-main"],
      }),
      client(),
      {
        participants: ["orch", ME],
        aliases: { orchestrator: "orch", "hylla-main": "orch" },
      },
    );
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitemcheckbox")
        .map((o) => o.textContent),
    ).toEqual(["lead", "orch"]);
    // One session wrote all three: Respond is all there is.
    expect(
      within(entry("c-old")).getByRole("button", {
        name: "Respond to hylla-main",
      }),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Respond all/ })).toBeNull();
  });

  it("keep the order the person put them in once a comment is sent", async () => {
    const c = panel(
      boardCard({ to: ["lead", "builder", "planner"] }),
      client(),
      { defaults: ["lead", "builder", "planner"] },
    );
    expect(chips()).toEqual(["lead", "builder", "planner"]);
    // Taken off and put back: last now.
    fireEvent.click(screen.getByRole("button", { name: "Remove lead" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    fireEvent.click(
      within(menu).getByRole("menuitemcheckbox", { name: "lead" }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(chips()).toEqual(["builder", "planner", "lead"]);
    await sendComment("In my order.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "In my order.",
      ["builder", "planner", "lead"],
      [],
    );
    expect(chips()).toEqual(["builder", "planner", "lead"]);
  });

  // A name kept from before a rename keeps its place after a send, under the
  // name it goes by now: read by the old name, it lost its place and went
  // last. The box's names and the defaults both reach the send as current
  // names, so this holds while either the box or the next-after-send order
  // reads the aliases.
  it("keep an older name's place once a comment is sent, by the name it goes by now", async () => {
    keepRecipients(commentToKey(CARD), ["planner", "orchestrator", "lead"]);
    const c = panel(boardCard({ to: ["orch", "lead", "planner"] }), client(), {
      defaults: ["orch", "lead", "planner"],
      participants: ["orch", ME],
      aliases: { orchestrator: "orch" },
    });
    await sendComment("Renamed, same place.");
    expect(c.comment).toHaveBeenCalledTimes(1);
    expect(chips()).toEqual(["planner", "orch", "lead"]);
  });
});

describe("the list of who gets it, opened while writing (card aeab5a86)", () => {
  /** The box, focused and written in, and its list opened without moving focus, as a press does. */
  async function openFromBox() {
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "Half written" } });
    // A press opens the list before focus could leave the box; a key on the
    // button, sent without moving focus, opens it the same way here.
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    await waitFor(() =>
      expect(menu.contains(document.activeElement)).toBe(true),
    );
    // Radix listens for a press outside from the next tick on.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    return { form, box, menu };
  }

  it("Escape shuts it and gives focus back to the box at once, in the key's own handling", async () => {
    panel(boardCard());
    const { box } = await openFromBox();
    act(() => {
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    });
    // At once: iOS raises the keyboard only for focus given in the key's
    // own handling.
    expect(document.activeElement).toBe(box);
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    // And Radix, shutting it, takes it nowhere else afterwards.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(document.activeElement).toBe(box);
    expect(box.selectionStart).toBe(box.value.length);
  });

  it("a finger's tap outside shuts it, and focus goes back to the box as the finger lifts", async () => {
    panel(boardCard());
    const { box } = await openFromBox();
    const at = { clientX: 5, clientY: 5 };
    fireEvent.pointerDown(document.body, {
      pointerType: "touch",
      pointerId: 3,
      button: 0,
      ...at,
    });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    // Not before the lift: given then, iOS draws the box focused with no
    // keyboard.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(document.activeElement).not.toBe(box);
    fireEvent.touchEnd(document.body, { changedTouches: [at] });
    expect(document.activeElement).toBe(box);
    // The tap's click, where one still comes, ends what the tap holds back.
    fireEvent.click(document.body, at);
  });

  it("a tap outside on a control only shuts it: the control hears nothing, and focus goes back to the box", async () => {
    panel(boardCard());
    // A control under the finger, as the thread's fold was on the simulator:
    // the tap that shut the list folded it.
    const other = document.createElement("button");
    const heard: string[] = [];
    for (const kind of ["pointerdown", "pointerup", "touchend", "click"])
      other.addEventListener(kind, () => heard.push(kind));
    document.body.append(other);
    try {
      const { box } = await openFromBox();
      const at = { clientX: 5, clientY: 5 };
      fireEvent.pointerDown(other, {
        pointerType: "touch",
        pointerId: 4,
        button: 0,
        ...at,
      });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      fireEvent.pointerUp(other, {
        pointerType: "touch",
        pointerId: 4,
        button: 0,
        ...at,
      });
      fireEvent.touchEnd(other, { changedTouches: [at] });
      fireEvent.click(other, at);
      expect(heard).toEqual([]);
      expect(document.activeElement).toBe(box);
      // The next press is the page's again.
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      fireEvent.pointerDown(other, { pointerType: "touch", button: 0 });
      fireEvent.click(other);
      expect(heard).toEqual(["pointerdown", "click"]);
    } finally {
      other.remove();
    }
  });

  it("a mouse's click outside on a control only shuts it", async () => {
    panel(boardCard());
    const other = document.createElement("button");
    const onClick = vi.fn();
    other.addEventListener("click", onClick);
    document.body.append(other);
    try {
      const { box } = await openFromBox();
      fireEvent.pointerDown(other, { pointerType: "mouse", button: 0 });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      fireEvent.pointerUp(other, { pointerType: "mouse", button: 0 });
      fireEvent.click(other);
      expect(onClick).not.toHaveBeenCalled();
      await waitFor(() => expect(document.activeElement).toBe(box));
    } finally {
      other.remove();
    }
  });

  it("a mouse's press outside shuts it, and focus goes back to the box", async () => {
    panel(boardCard());
    const { box } = await openFromBox();
    fireEvent.pointerDown(document.body, { pointerType: "mouse", button: 0 });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(box));
    fireEvent.click(document.body);
  });

  it("opened from its button by a key, Escape gives focus back to the button", async () => {
    panel(boardCard());
    const add = screen.getByRole("button", { name: "Add recipient" });
    act(() => add.focus());
    fireEvent.keyDown(add, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    await waitFor(() =>
      expect(menu.contains(document.activeElement)).toBe(true),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(add));
  });
});

describe("Respond and Respond all (DL-554 item 3, DL-555 item 3)", () => {
  it("keeps unavailable writer actions blocked until the whole thread arrives", () => {
    const state = { thread_stale: true, thread_held: true };
    const c = client();
    const props = {
      person: ME,
      recipientsDefault: ["planner"],
      client: c.client,
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const view = render(
      <KanbanCardDetail
        card={boardCard({ ...state, to: ["planner"], writers: ["lead", ME] })}
        {...props}
      />,
    );
    openPinnedBox();
    const head = within(entry("c-builder"));
    const one = head.getByRole("button", { name: "Respond to builder" });
    const all = head.getByRole("button", { name: "Respond all: lead" });
    expect(one.getAttribute("aria-disabled")).toBe("true");
    expect(all.getAttribute("aria-disabled")).toBe("true");
    if (state.thread_stale)
      expect(
        screen.getByTestId("kanban-thread-stale").getAttribute("role"),
      ).toBe("status");
    const focused = document.activeElement;
    fireEvent.click(one);
    expect(chips()).toEqual(["planner"]);
    expect(document.activeElement).toBe(focused);
    fireEvent.click(all);
    expect(chips()).toEqual(["planner"]);
    expect(document.activeElement).toBe(focused);
    view.rerender(
      <KanbanCardDetail card={boardCard({ thread_held: true })} {...props} />,
    );
    const fresh = head.getByRole("button", {
      name: "Respond all: lead, builder, planner",
    });
    expect(
      head
        .getByRole("button", { name: "Respond to builder" })
        .getAttribute("aria-disabled"),
    ).toBeNull();
    expect(fresh.getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(fresh);
    expect(chips()).toEqual(["lead", "builder", "planner"]);
  });
  it("Respond all on a card another session started reaches everyone on it but the reader (DL-619 item 4)", async () => {
    const c = panel(
      boardCard({
        author: "valv",
        comments: [
          { id: "c-orch", author: "orch", body: "Over to planner." },
          { id: "c-mine", author: ME, body: "Planner, take it." },
          { id: "c-planner", author: "planner", body: "On it." },
        ],
        writers: ["valv", "orch", ME, "planner"],
      }),
      client(),
      { participants: ["orch", "planner", "valv", ME] },
    );
    fireEvent.click(
      within(entry("c-planner")).getByRole("button", {
        name: "Respond all: valv, orch, planner",
      }),
    );
    expect(chips()).toEqual(["valv", "orch", "planner"]);
    await sendComment("Thanks, all.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Thanks, all.",
      ["valv", "orch", "planner"],
      [],
    );
  });

  it("sit in the first line of each comment someone else wrote, and not on the reader's own", () => {
    panel(boardCard());
    const builder = entry("c-builder");
    const head = builder.querySelector("[data-entry-head]") as HTMLElement;
    expect(
      within(head).getByRole("button", { name: "Respond to builder" }),
    ).toBeTruthy();
    expect(
      within(head).getByRole("button", {
        name: "Respond all: lead, builder, planner",
      }),
    ).toBeTruthy();
    expect(
      within(entry("c-mine")).queryByRole("button", { name: /^Respond/ }),
    ).toBeNull();
  });

  it("Respond addresses that comment's author and nobody else, and puts focus in the box", async () => {
    const c = panel(boardCard());
    fireEvent.click(screen.getByRole("button", { name: "Respond to planner" }));
    expect(chips()).toEqual(["planner"]);
    expect(document.activeElement).toBe(
      within(screen.getByTestId("kanban-comment-form")).getByRole("textbox"),
    );
    await sendComment("Agreed.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Agreed.",
      ["planner"],
      [],
    );
    // Sent: the next comment starts from the default again.
    expect(chips()).toEqual(DEFAULT_TO);
  });

  it("Respond all addresses every writer but the reader, with no default added", async () => {
    const c = panel(boardCard({ writers: ["builder", ME, "planner"] }));
    fireEvent.click(
      within(entry("c-builder")).getByRole("button", {
        name: "Respond all: builder, planner",
      }),
    );
    expect(chips()).toEqual(["builder", "planner"]);
    await sendComment("Both of you.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Both of you.",
      ["builder", "planner"],
      [],
    );
  });

  it("Respond all is not offered when nobody else has written", () => {
    panel(
      boardCard({
        author: "builder",
        comments: [{ id: "c-builder", author: "builder", body: "Built it." }],
        writers: ["builder", ME],
      }),
    );
    expect(
      screen.getByRole("button", { name: "Respond to builder" }),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Respond all/ })).toBeNull();
  });

  it("on a reply, moves the box off the question it was replying to", () => {
    panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "lead",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
          {
            id: "q-done",
            author: ME,
            title: "Which build?",
            body: "",
            caused_by: null,
            answers: [
              { id: "a-builder", author: "builder", body: "The last." },
            ],
          },
        ],
      }),
    );
    // A card opens replying to its open question; a question keeps Reply.
    expect(screen.getByTestId("kanban-answer-form")).toBeTruthy();
    expect(
      within(
        document.querySelector('[data-question-id="q-open"]') as HTMLElement,
      ).queryByRole("button", { name: /^Respond/ }),
    ).toBeNull();
    // Answered, the other question opens folded (DL-613).
    unfold(
      `question by ${ME}`,
      document.querySelector('[data-question-id="q-done"]') as HTMLElement,
    );
    fireEvent.click(screen.getByRole("button", { name: "Respond to builder" }));
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(chips()).toEqual(["builder"]);
  });

  it("Respond, then Reply, then Comment instead keeps whom Respond picked, and the send goes to them", async () => {
    const c = panel(
      boardCard({
        questions: [
          {
            id: "q-open",
            author: "lead",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
        ],
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Respond to planner" }));
    expect(chips()).toEqual(["planner"]);
    // Moving the box to a question and back names nobody new: the comment's
    // pick is the person's, and only they change it.
    fireEvent.click(
      within(screen.getByRole("listitem", { name: "Ready?" })).getByRole(
        "button",
        { name: "Reply" },
      ),
    );
    expect(screen.getByTestId("kanban-answer-form")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    expect(chips()).toEqual(["planner"]);
    await sendComment("Over to you.");
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Over to you.",
      ["planner"],
      [],
    );
  });
});

describe("writing in a short window", () => {
  // Card 652ef8a9 item 5: with the box open the thread is short, and the
  // comment answered must still show above it.
  it("Respond brings the comment responded to into view", () => {
    const seen: string[] = [];
    const was = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function (this: Element) {
      seen.push(this.getAttribute("data-entry-id") ?? "");
    };
    try {
      panel(boardCard());
      fireEvent.click(
        screen.getByRole("button", { name: "Respond to planner" }),
      );
      expect(seen).toContain("c-planner");
    } finally {
      Element.prototype.scrollIntoView = was;
    }
  });

  it("Respond folds an opened header where the typed line and Send cannot both show, and a send brings it back to say the comment was saved", async () => {
    const c = panel(boardCard());
    const detail = screen.getByTestId("kanban-card-detail");
    fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
    expect(detail.getAttribute("data-card-head")).toBe("shown");
    // Laid out as a short window would: the pinned area too short for the
    // typed line and Send together. jsdom lays out nothing.
    const dock = detail.querySelector("[data-card-dock]") as HTMLElement;
    Object.defineProperty(dock, "clientHeight", { value: 40 });
    const form = screen.getByTestId("kanban-comment-form");
    vi.spyOn(
      within(form).getByRole("textbox"),
      "getBoundingClientRect",
    ).mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 40, width: 300, height: 60 }),
    );
    vi.spyOn(
      within(form).getByRole("button", { name: "Send comment" }),
      "getBoundingClientRect",
    ).mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 110, width: 80, height: 40 }),
    );

    const respond = screen.getByRole("button", { name: "Respond to planner" });
    fireEvent.pointerDown(respond);
    fireEvent.click(respond);
    expect(detail.getAttribute("data-card-head")).toBe("hidden");

    await sendComment("Agreed.");
    expect(c.comment).toHaveBeenCalled();
    expect(detail.getAttribute("data-card-head")).toBe("shown");
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Comment saved.",
    );
  });
});

describe("a picked name nobody has any more", () => {
  it("is refused with every unknown name said, the text kept, and no stale 'Comment saved.' above it", async () => {
    let tries = 0;
    const comment = vi.fn(() => {
      tries += 1;
      if (tries === 2)
        throw {
          error: "No one here is called media or ghost. Pick from the list.",
          detail: "no session or person on this board is called media, ghost",
        };
      return {
        node_id: "hylla.work@main/comment/new",
        card_id: CARD,
        attached: 0,
      };
    });
    const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
      hylla_card_comment: () => comment(),
    });
    panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
    await sendComment("First.");
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Comment saved.",
    );
    await sendComment("Ask @media and @ghost.");
    const form = screen.getByTestId("kanban-comment-form");
    const alert = await within(form).findByRole("alert");
    expect(alert.textContent).toContain("media or ghost");
    // Over the box it is about, where a pinned area keeps it in sight; under
    // Send it went below the area's foot.
    expect(alert.closest("[data-composer-alerts]")).not.toBeNull();
    expect(
      alert.compareDocumentPosition(within(form).getByRole("textbox")) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      (within(form).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe("Ask @media and @ghost.");
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe("");
  });
});

describe("who it goes to is kept with the text", () => {
  it("Respond all survives the card being drawn afresh, as moving the board can, and goes with the text when sent", async () => {
    panel(boardCard());
    fireEvent.click(
      within(entry("c-builder")).getByRole("button", {
        name: "Respond all: lead, builder, planner",
      }),
    );
    fireEvent.change(
      within(screen.getByTestId("kanban-comment-form")).getByRole("textbox"),
      { target: { value: "All of you." } },
    );
    cleanup();

    const c = panel(boardCard());
    expect(chips()).toEqual(["lead", "builder", "planner"]);
    expect(
      (
        within(screen.getByTestId("kanban-comment-form")).getByRole(
          "textbox",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe("All of you.");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send comment" }));
    });
    expect(c.comment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "All of you.",
      ["lead", "builder", "planner"],
      [],
    );
    // Sent: drawn afresh again, the next comment starts at the default.
    cleanup();
    panel(boardCard());
    expect(chips()).toEqual(DEFAULT_TO);
  });

  it("names taken off stay off when the card is drawn afresh, and Send still waits for someone", () => {
    panel(boardCard());
    fireEvent.click(screen.getByRole("button", { name: "Remove lead" }));
    cleanup();
    panel(boardCard());
    expect(chips()).toEqual([]);
    expect(screen.getByTestId("composer-to-none").textContent).toBe(
      "Pick who gets this, or type @ to pick a name.",
    );
  });

  it("is kept per card: another card starts at the default", () => {
    panel(boardCard());
    fireEvent.click(screen.getByRole("button", { name: "Respond to planner" }));
    cleanup();
    panel(boardCard({ id: "hylla.work@main/card/other" }));
    expect(chips()).toEqual(DEFAULT_TO);
  });

  it("a reply's recipients survive the card being drawn afresh", async () => {
    const asked = boardCard({
      comments: [],
      questions: [
        {
          id: "q-open",
          author: "builder",
          title: "Ready?",
          body: "",
          caused_by: null,
          answers: [],
        },
      ],
    });
    panel(asked);
    const form = () => screen.getByTestId("kanban-answer-form");
    fireEvent.click(
      within(form()).getByRole("button", { name: "Remove lead" }),
    );
    cleanup();
    const c = panel(asked);
    fireEvent.change(within(form()).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(
        within(form()).getByRole("button", { name: "Send reply" }),
      );
    });
    expect(c.answer).toHaveBeenCalledWith(CARD, "q-open", "Yes.", ["builder"]);
  });
});

describe("the pinned box's To row on a narrow screen", () => {
  it("stays at the top of the pinned area with the label line, so the box never scrolls it away", () => {
    panel(boardCard());
    const form = screen.getByTestId("kanban-comment-form");
    const top = form.querySelector("[data-composer-top]") as HTMLElement;
    expect(top.className).toContain("sticky");
    expect(top.className).toContain("top-0");
    expect(
      within(top).getByRole("group", { name: "To" }).dataset.recipients,
    ).toBe(JSON.stringify(DEFAULT_TO));
    expect(top.querySelector("[data-composer-head]")).not.toBeNull();
    // The box is brought into view below them, never under them.
    expect(within(form).getByRole("textbox").className).toContain(
      "scroll-mt-[var(--composer-top,0px)]",
    );
  });

  it("is one button naming every recipient where the chips would take a second line, and the full list is one press away", async () => {
    const restore = chipsWrapAt("planner");
    try {
      const c = panel(boardCard());
      fireEvent.click(
        within(entry("c-builder")).getByRole("button", {
          name: "Respond all: lead, builder, planner",
        }),
      );
      const form = screen.getByTestId("kanban-comment-form");
      const to = within(form).getByRole("group", { name: "To" });
      expect(to.dataset.recipients).toBe(
        JSON.stringify(["lead", "builder", "planner"]),
      );
      const folded = within(to).getByRole("button", {
        name: "To lead, builder and planner. Change who gets this",
      });
      // Worded as the label line's "To", beside the row's own "To", the
      // first name kept to its least.
      expect(to.textContent).toBe("Tolead +2");
      expect(folded.textContent).toBe("lead +2");
      expect(
        folded.querySelector("[data-composer-to-first]")?.textContent,
      ).toBe("lead");
      expect(to.querySelectorAll("[data-recipient]")).toHaveLength(0);
      // Every name is the box's description too.
      const box = within(form).getByRole("textbox");
      const described = (box.getAttribute("aria-describedby") ?? "")
        .split(" ")
        .map((id) => document.getElementById(id)?.textContent);
      expect(described).toContain("To lead, builder and planner");

      fireEvent.keyDown(folded, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      const items = within(menu).getAllByRole("menuitemcheckbox");
      expect(
        items.map((o) => [o.textContent, o.getAttribute("aria-checked")]),
      ).toEqual([
        ["lead", "true"],
        ["builder", "true"],
        ["planner", "true"],
      ]);
      // Taking one off from the list says the new set at once.
      fireEvent.click(items[1]);
      await waitFor(() =>
        expect(
          within(to).getByRole("button", {
            name: "To lead and planner. Change who gets this",
          }).textContent,
        ).toBe("lead +1"),
      );
      await sendComment("Both.");
      expect(c.comment).toHaveBeenCalledWith(
        CARD,
        expect.any(String),
        "Both.",
        ["lead", "planner"],
        [],
      );
    } finally {
      restore();
    }
  });

  /** Tells every observer the pinned area was resized, as opening the box does. */
  let opened = () => {};
  /** Every observer `pinnedAreaOf` built: what it watches, and whether it let go. */
  let built: { watched: Element[]; gone: boolean }[] = [];

  /**
   * A pinned area `room` px tall, under lines 44 px tall, measured as a
   * browser would: jsdom measures nothing and has no ResizeObserver. Each
   * observer is told of a resize as the box opens, as a browser's is.
   * `sendAway`: Send's row not drawn, as at rest with nothing written in a
   * card too short for it (`SEND_ROW_AWAY_AT_REST`).
   */
  function pinnedAreaOf(
    room: number | (() => number),
    { sendAway = false }: { sendAway?: boolean } = {},
  ): () => void {
    const roomNow = typeof room === "number" ? () => room : room;
    const told: (() => void)[] = [];
    built = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        seen = { watched: [] as Element[], gone: false };
        constructor(cb: ResizeObserverCallback) {
          told.push(() => cb([], this as unknown as ResizeObserver));
          built.push(this.seen);
        }
        observe(target: Element) {
          this.seen.watched.push(target);
        }
        unobserve(target: Element) {
          this.seen.watched = this.seen.watched.filter((t) => t !== target);
        }
        disconnect() {
          this.seen.gone = true;
        }
      },
    );
    opened = () =>
      act(() => {
        for (const tell of told) tell();
      });
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        // A phone's tab bar on the page covers none of the area: it is
        // drawn here only to say the page is a phone's.
        if (this.dataset.phoneTabBar !== undefined) return 0;
        return sendAway && this.dataset.composerSendRow !== undefined ? 0 : 44;
      });
    const client = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.cardDock === undefined ? 0 : roomNow();
      });
    return () => {
      height.mockRestore();
      client.mockRestore();
    };
  }

  it("holds the To row alone where the area is too short for it and the label's line both", () => {
    const restore = pinnedAreaOf(120);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      // The label's line scrolls away; the row is held, a child of the form
      // itself, so it stays for as long as the form scrolls.
      expect(top.className).not.toContain("sticky");
      const to = within(form).getByRole("group", { name: "To" });
      const holder = to.parentElement as HTMLElement;
      expect(holder.parentElement).toBe(form);
      expect(holder.className).toContain("sticky");
      expect(holder.className).toContain("top-0");
      expect(chips()).toEqual(DEFAULT_TO);
    } finally {
      restore();
    }
  });

  // A sideways phone's Preview with the keyboard down, 874x402: the row alone
  // held, the label line over it scrolled up only as far as Send needed, and
  // was left cut in half at the area's top, its switch and fold arrow too.
  // With Send drawn, the row folds into the label line, held whole (DL-641).
  /** The phone's tab bar on the page, as the phone draws it. */
  function phoneTabBar(): () => void {
    const bar = document.createElement("nav");
    bar.setAttribute("data-phone-tab-bar", "");
    document.body.append(bar);
    return () => bar.remove();
  }

  it("on a phone, folds the To row into the held label line where holding the row alone would leave the label line cut by Send's scroll", () => {
    const restore = pinnedAreaOf(120);
    const unbar = phoneTabBar();
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      expect(top.className).toContain("sticky");
      expect(top.hasAttribute("data-composer-held")).toBe(true);
      // Nothing of the label line scrolls: its fold arrow and who it goes to
      // are in the held line.
      const head = top.querySelector("[data-composer-head]") as HTMLElement;
      expect(
        within(head).getByTestId("composer-to-line").dataset.recipients,
      ).toBe(JSON.stringify(DEFAULT_TO));
      expect(
        head.querySelector('[data-testid="composer-fold"]'),
      ).not.toBeNull();
      expect(within(form).queryByRole("group", { name: "To" })).toBeNull();
      // The switch beside Send, which shows.
      const send = within(form).getByRole("button", { name: "Send comment" });
      expect(
        form.querySelector("fieldset[data-markdown-view]")?.parentElement,
      ).toBe(send.parentElement);
    } finally {
      unbar();
      restore();
    }
  });

  it("on a phone with Send away at rest, still holds the To row alone under the whole label line", () => {
    const restore = pinnedAreaOf(120, { sendAway: true });
    const unbar = phoneTabBar();
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      expect(form.hasAttribute("data-composer-line")).toBe(false);
      const to = within(form).getByRole("group", { name: "To" });
      expect((to.parentElement as HTMLElement).className).toContain("sticky");
    } finally {
      unbar();
      restore();
    }
  });

  // DL-641: where even the row would leave the box no room, the row folds
  // into the label line, which is held, and the line keeps the whole list.
  it("folds the To row into the held label line where even the row would leave the box no room", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      expect(top.className).toContain("sticky");
      expect(top.hasAttribute("data-composer-held")).toBe(true);
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      // No row: who it goes to is the label line's one button.
      expect(within(form).queryByRole("group", { name: "To" })).toBeNull();
      const line = within(form).getByTestId("composer-to-line");
      expect(top.querySelector("[data-composer-head]")?.contains(line)).toBe(
        true,
      );
      expect(line.dataset.recipients).toBe(JSON.stringify(DEFAULT_TO));
      expect(line.getAttribute("aria-label")).toBe(
        "To lead. Change who gets this",
      );
      expect(line.textContent).toBe("To lead");
      // The Rendered / Raw switch, off the label line, sits beside Send in
      // the part of its row that never wraps; Send's words are short there,
      // its name whole.
      const send = within(form).getByRole("button", { name: "Send comment" });
      expect(send.textContent).toBe("Send");
      const shownAs = form.querySelector("fieldset[data-markdown-view]");
      expect(shownAs?.parentElement).toBe(send.parentElement);
      expect(top.querySelector("fieldset[data-markdown-view]")).toBeNull();
      const arrow = top.querySelector("[data-fold-arrow]");
      expect(arrow?.parentElement?.className).toContain("w-5");
      const note = form.querySelector("[data-composer-note]");
      expect(note?.className).toContain("[data-add-files-error]");
      expect(note?.className).toContain(":sr-only");
      const add = within(form).getByTestId("add-files-button");
      const placeId = add.getAttribute("aria-describedby")?.split(" ")[0];
      expect(placeId).toBeTruthy();
      expect(document.getElementById(placeId ?? "")?.textContent).toBeTruthy();
      // The box keeps its name, from a label no longer drawn on the line.
      expect(within(form).getByRole("textbox", { name: "Comment" })).toBe(
        form.querySelector("textarea"),
      );
      // The same list as the row's, from the keyboard, with a tick by each
      // one picked: a name added, then the first taken off.
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      expect(
        within(menu)
          .getAllByRole("menuitemcheckbox")
          .map((o) => [o.textContent, o.getAttribute("aria-checked")]),
      ).toEqual([
        ["lead", "true"],
        ["builder", "false"],
        ["planner", "false"],
      ]);
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "builder" }),
      );
      await waitFor(() =>
        expect(line.getAttribute("aria-label")).toBe(
          "To lead and builder. Change who gets this",
        ),
      );
      expect(line.textContent).toBe("To lead and builder");
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "lead" }),
      );
      await waitFor(() =>
        expect(line.dataset.recipients).toBe(JSON.stringify(["builder"])),
      );
    } finally {
      restore();
    }
  });

  // Folded while the box is typed in, the row stays on the label line for as
  // long as the writing lasts. Ended in a window grown meanwhile, with nothing
  // resized as it ends, the row must come back: it stuck on the line.
  it("unfolds the To row from the label line once writing ends in a window grown meanwhile", async () => {
    const area = { room: 80 };
    const restore = pinnedAreaOf(() => area.room);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const box = within(form).getByRole("textbox", { name: "Comment" });
      act(() => box.focus());
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      // Grown while it is typed in: kept on the line, as unfolding would take
      // the room the thread gave the writing.
      area.room = 600;
      opened();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      // Left, with no resize after: the row is back.
      act(() => box.blur());
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-line")).toBe(false),
      );
      expect(within(form).getByRole("group", { name: "To" })).toBeTruthy();
      expect(chips()).toEqual(DEFAULT_TO);
    } finally {
      restore();
    }
  });

  // The same as the list of who gets it shuts with focus left outside the
  // box, as a press outside the list leaves it.
  it("unfolds the To row from the label line once its list shuts in a window grown meanwhile", async () => {
    const area = { room: 80 };
    const restore = pinnedAreaOf(() => area.room);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      // Typed in first, then the list opened from the line by its key: focus
      // goes into the list, drawn outside the form, so the form is no longer
      // written in, and the list's own shutting is all that changes after.
      // Opened from the line, not from writing, so a press outside gives
      // focus to nothing in the box.
      const box = within(form).getByRole("textbox", { name: "Comment" });
      act(() => box.focus());
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      const line = within(form).getByTestId("composer-to-line");
      act(() => line.focus());
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      await waitFor(() =>
        expect(menu.contains(document.activeElement)).toBe(true),
      );
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-writing")).toBe(false),
      );
      area.room = 600;
      opened();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      // Shut by a press outside it, focus going nowhere in the box. The
      // press's click ends it, as a browser's does, so the next test's first
      // click is heard.
      fireEvent.pointerDown(document.body);
      fireEvent.click(document.body);
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(false);
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-line")).toBe(false),
      );
    } finally {
      restore();
    }
  });

  // Shut, the list is still drawn, and focus still in it or on the page,
  // until its close puts focus back. The phone's rows that gave way while
  // it was open (`phoneInputs.css`) stay away until then: back for that
  // moment, they pushed the question and the box about under the eye.
  it("marks the label line's list as shown from its opening until its close puts focus back", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const line = within(form).getByTestId("composer-to-line");
      expect(line.hasAttribute("data-list-active")).toBe(false);
      act(() => line.focus());
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      await waitFor(() =>
        expect(menu.contains(document.activeElement)).toBe(true),
      );
      expect(line.getAttribute("aria-expanded")).toBe("true");
      expect(line.hasAttribute("data-list-active")).toBe(true);
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
      // Shut, with focus not yet back in the box's form.
      expect(line.getAttribute("aria-expanded")).toBe("false");
      expect(form.contains(document.activeElement)).toBe(false);
      expect(line.hasAttribute("data-list-active")).toBe(true);
      // The close done, focus is back on the line's button.
      await waitFor(() => expect(document.activeElement).toBe(line));
      expect(screen.queryByRole("menu")).toBeNull();
      expect(line.hasAttribute("data-list-active")).toBe(false);
    } finally {
      restore();
    }
  });

  /** The label line's list opened while writing, by its key, focus still in the box. */
  async function openLineFromBox() {
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "Half written" } });
    const line = within(form).getByTestId("composer-to-line");
    fireEvent.keyDown(line, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    await waitFor(() =>
      expect(menu.contains(document.activeElement)).toBe(true),
    );
    // Focus in the list, drawn outside the form: the form is not written in.
    await waitFor(() =>
      expect(form.hasAttribute("data-composer-writing")).toBe(false),
    );
    // Radix listens for a press outside from the next tick on.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    return { form, box, line };
  }

  const FINGER_AT = { clientX: 5, clientY: 5 };
  const fingerDown = () =>
    fireEvent.pointerDown(document.body, {
      pointerType: "touch",
      pointerId: 7,
      button: 0,
      ...FINGER_AT,
    });

  // A finger's tap outside gives focus back to the box only as it lifts. Until
  // then the mark stays, so the rows that gave way do not come back for that
  // moment and the box's layout does not unfold.
  it("keeps the mark on the list's button after a finger's tap outside shuts it, until the finger lifts", async () => {
    const area = { room: 80 };
    const restore = pinnedAreaOf(() => area.room);
    try {
      panel(boardCard());
      opened();
      const { form, box, line } = await openLineFromBox();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      // The close is done; the finger is still down, focus not back.
      expect(form.contains(document.activeElement)).toBe(false);
      expect(line.hasAttribute("data-list-active")).toBe(true);
      // What the box's layout reads as its list being open.
      expect(
        form.querySelector('[aria-haspopup="menu"][data-list-active]'),
      ).toBe(line);
      area.room = 600;
      opened();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      expect(document.activeElement).toBe(box);
      expect(line.hasAttribute("data-list-active")).toBe(false);
      // The tap's click ends what the tap holds back.
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });

  // The thread gives the box its room while the form is written in. Until the
  // finger's lift gives focus back, the form still counts as written in, or
  // the thread takes its room back for that moment and scrolls away.
  it("keeps the form written in after a finger's tap outside shuts the list, through the lift", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, box } = await openLineFromBox();
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      // The close is done; the finger is still down, focus not back.
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      expect(document.activeElement).toBe(box);
      await act(async () => {
        await new Promise((r) => requestAnimationFrame(() => r(null)));
      });
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });

  // A press that ends with no lift, as a scroll cancels it, gives no focus
  // back: the mark goes then, so it never stays for good.
  it("drops the held mark as the finger's press is cancelled", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, line } = await openLineFromBox();
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      expect(line.hasAttribute("data-list-active")).toBe(true);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.pointerCancel(document.body, {
        pointerType: "touch",
        pointerId: 7,
      });
      expect(line.hasAttribute("data-list-active")).toBe(false);
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(false);
    } finally {
      restore();
    }
  });

  it("drops the held mark once no lift can still come", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, line } = await openLineFromBox();
      vi.useFakeTimers();
      fingerDown();
      // The list's close, done in a later tick.
      act(() => {
        vi.advanceTimersByTime(20);
      });
      expect(screen.queryByRole("menu")).toBeNull();
      expect(line.hasAttribute("data-list-active")).toBe(true);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      act(() => {
        vi.advanceTimersByTime(1000);
      });
      expect(line.hasAttribute("data-list-active")).toBe(false);
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(false);
    } finally {
      vi.useRealTimers();
      restore();
    }
  });

  // Opened from its button, not from writing, a finger's tap gives nothing
  // back as it lifts: the mark goes as the close is done, as for a mouse.
  it("drops the mark at the close after a finger's tap on a list not opened from writing", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const line = within(form).getByTestId("composer-to-line");
      act(() => line.focus());
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      await waitFor(() =>
        expect(menu.contains(document.activeElement)).toBe(true),
      );
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await waitFor(() =>
        expect(line.hasAttribute("data-list-active")).toBe(false),
      );
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-writing")).toBe(false),
      );
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });

  // Measured in that moment, focus on the page and the list shut, the box
  // was neither written in nor its list open: the row unfolded, and folded
  // again once focus came back, so the same keys ended in either layout.
  it("keeps the To row folded into the label line while its list's close puts focus back", async () => {
    const area = { room: 80 };
    const restore = pinnedAreaOf(() => area.room);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const box = within(form).getByRole("textbox", { name: "Comment" });
      act(() => box.focus());
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      const line = within(form).getByTestId("composer-to-line");
      act(() => line.focus());
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      await waitFor(() =>
        expect(menu.contains(document.activeElement)).toBe(true),
      );
      area.room = 600;
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      // A resize in that moment holds it too.
      opened();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      await waitFor(() => expect(document.activeElement).toBe(line));
      expect(form.hasAttribute("data-composer-line")).toBe(true);
    } finally {
      restore();
    }
  });

  // A new observer is told of every box it watches in the browser's next
  // resize step. One built inside that step, as a pick in the open list can
  // make happen through the list's placer, leaves the shallower boxes' notices,
  // the phone's tab bar's among them, undelivered: the browser's
  // "ResizeObserver loop" error (card edge-e2e-other-projects-two-rare-edges-2026-11-13).
  // So the box is measured again as writing and its list start and end by the
  // one observer it was built with.
  it("measures again as writing and its list start and end, with the one observer built for the box", async () => {
    const area = { room: 600 };
    const restore = pinnedAreaOf(() => area.room);
    const unbar = phoneTabBar();
    const query = vi.spyOn(Element.prototype, "querySelector");
    // Each measure asks once whether the label line says who it goes to.
    const measures = () =>
      query.mock.calls.filter(([s]) => s === "[data-composer-to-summary]")
        .length;
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      const layout = () => built.filter((o) => o.watched.includes(top));
      expect(layout()).toHaveLength(1);
      expect(layout()[0].watched).toContain(
        document.querySelector("[data-phone-tab-bar]"),
      );
      expect(form.hasAttribute("data-composer-line")).toBe(false);

      // Shrunk with nothing resized as it is told: writing starting measures
      // again, and the row folds into the label line.
      area.room = 80;
      let was = measures();
      const box = within(form).getByRole("textbox", { name: "Comment" });
      act(() => box.focus());
      expect(measures()).toBeGreaterThan(was);
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      expect(layout()).toHaveLength(1);

      // The list opened from the line by its key measures again; focus going
      // into the list, outside the form, ends the writing, which does too.
      const line = within(form).getByTestId("composer-to-line");
      act(() => line.focus());
      was = measures();
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      expect(measures()).toBeGreaterThan(was);
      was = measures();
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-writing")).toBe(false),
      );
      expect(measures()).toBeGreaterThan(was);
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "builder" }),
      );
      await waitFor(() =>
        expect(line.dataset.recipients).toBe(
          JSON.stringify(["lead", "builder"]),
        ),
      );
      expect(layout()).toHaveLength(1);

      // Grown back with nothing resized as it is told: the list shutting
      // measures again, and the row unfolds.
      area.room = 600;
      fireEvent.pointerDown(document.body);
      fireEvent.click(document.body);
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-line")).toBe(false),
      );
      expect(layout()).toHaveLength(1);
      expect(layout()[0].gone).toBe(false);
    } finally {
      query.mockRestore();
      unbar();
      restore();
    }
  });

  // DL-641 item 2: who it goes to stays in sight on the line, the first name
  // never cut to nothing, however many there are; every name is heard.
  it.each([
    [["orchestrator-of-the-whole-board"], "To orchestrator-of-the-whole-board"],
    [
      ["orchestrator-of-the-whole-board", "builder-with-a-long-name"],
      "To orchestrator-of-the-whole-board and builder-with-a-long-name",
    ],
    [
      [
        "orchestrator-of-the-whole-board",
        "builder-with-a-long-name",
        "planner",
        "lead",
      ],
      "To orchestrator-of-the-whole-board, builder-with-a-long-name, planner and lead",
    ],
  ])("the label line's To keeps the first name of %j in sight", async (names, shown) => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard(), client(), {
        participants: [
          "orchestrator-of-the-whole-board",
          "builder-with-a-long-name",
        ],
      });
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const line = within(form).getByTestId("composer-to-line");
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      // Picked in order, the default taken off first.
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "lead" }),
      );
      for (const name of names)
        fireEvent.click(within(menu).getByRole("menuitemcheckbox", { name }));
      await waitFor(() =>
        expect(line.dataset.recipients).toBe(JSON.stringify(names)),
      );
      expect(line.textContent).toBe(shown);
      const words = line.querySelector<HTMLElement>("[data-composer-to-words]");
      expect(words?.textContent?.trim()).toBe(shown);
      expect(words?.className).not.toContain("truncate");
      expect(line.getAttribute("aria-label")).toBe(
        `To ${namesInWords(names)}. Change who gets this`,
      );
      expect(line.getAttribute("title")).toBe(namesInWords(names));
    } finally {
      restore();
    }
  });

  it("the label line's To keeps a short first name whole", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const line = within(
        screen.getByTestId("kanban-comment-form"),
      ).getByTestId("composer-to-line");
      const words = line.querySelector<HTMLElement>("[data-composer-to-words]");
      expect(words?.textContent?.trim()).toBe("To lead");
      expect(words?.className).not.toContain("truncate");
    } finally {
      restore();
    }
  });

  /**
   * The pinned area of the smallest desktop window, 800x600 with the 220 px
   * sidebar, as the lane's real app measured it with a ten-name refusal
   * showing: a 349 px area, a 44 px "To" row and label line, the box at its
   * six lines, 134 px, Send 44 px, and the refusal's words 360 px tall.
   * `area` may change under a test, as a window resized or the phone's
   * keyboard hiding the "To" row (`phoneInputs.css`) changes it.
   */
  function smallestWindow(
    area: {
      room: number;
      rowShown?: boolean;
      head?: number;
      box?: number;
      /** Send's row, where files go beside Send can take two lines. */
      sendRow?: number;
    } = {
      room: 349,
    },
  ): () => void {
    const told: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: ResizeObserverCallback) {
          told.push(() => cb([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    opened = () =>
      act(() => {
        for (const tell of told) tell();
      });
    const SAID = 360;
    const said = (el: HTMLElement) => el.dataset.composerAlerts !== undefined;
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        if (this instanceof HTMLTextAreaElement) return area.box ?? 134;
        if (said(this)) {
          if (this.childElementCount === 0) return 0;
          // Capped by the edge round it (`CAPPED_EDGE`).
          const cap = Number.parseFloat(
            (this.parentElement as HTMLElement).style.maxHeight,
          );
          return Number.isNaN(cap) ? SAID : Math.min(cap, SAID);
        }
        if (this.dataset.composerTo !== undefined)
          return area.rowShown === false ? 0 : 44;
        // Shown in the row's place, on the label line, as `phoneInputs.css`
        // shows it.
        if (this.dataset.composerToSummary !== undefined)
          return area.rowShown === false ? 20 : 0;
        if (this.dataset.composerHead !== undefined) return area.head ?? 44;
        if (this.dataset.composerSendRow !== undefined)
          return area.sendRow ?? 44;
        return 44;
      });
    const scroll = vi
      .spyOn(HTMLElement.prototype, "scrollHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        // The kept text, taller than the box at its six lines.
        if (this instanceof HTMLTextAreaElement) return 400;
        return said(this) && this.childElementCount > 0 ? SAID : 0;
      });
    const client = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.cardDock === undefined ? 0 : area.room;
      });
    return () => {
      height.mockRestore();
      scroll.mockRestore();
      client.mockRestore();
    };
  }

  it("keeps the To row and the kept text in sight at 800x600 while a long refusal scrolls inside its own box", async () => {
    const restore = smallestWindow();
    try {
      const NAMES =
        "@alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier";
      const comment = vi.fn(() => {
        throw {
          error: `No one here is called ${NAMES}. Fix the name or pick from the list. Nothing was sent.`,
        };
      });
      const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
        hylla_card_comment: () => comment(),
      });
      panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
      opened();
      const TEXT = `Ping ${NAMES.split(",").join("")} please.`;
      await sendComment(TEXT);
      const form = screen.getByTestId("kanban-comment-form");
      const alert = await within(form).findByRole("alert");
      opened();

      // Still the alert, naming every bad recipient.
      expect(alert.textContent).toContain(NAMES);
      // The "To" row is held at the top of the pinned area, a child of the
      // form, so it stays for as long as the form scrolls.
      const to = within(form).getByRole("group", { name: "To" });
      const holder = to.parentElement as HTMLElement;
      expect(holder.parentElement).toBe(form);
      expect(holder.className).toContain("sticky");
      expect(holder.className).toContain("top-0");
      expect(to.dataset.recipients).toBe(JSON.stringify(DEFAULT_TO));
      // The refusal scrolls inside its own box, a named stop a keyboard can
      // scroll, capped so the row, it and the box fit in the 349 px area.
      const box = within(form).getByRole("region", { name: "What went wrong" });
      expect(box.contains(alert)).toBe(true);
      expect(box.tabIndex).toBe(0);
      expect(box.className).toContain("overflow-y-auto");
      // Send, 44 px under the box, is inside the area too.
      const cap = Number.parseFloat(capOf(form));
      expect(cap).toBeGreaterThanOrEqual(44);
      expect(cap).toBeLessThan(360);
      expect(44 + cap + 134 + 44).toBeLessThanOrEqual(349);
      // The kept text is still in the box, under the refusal.
      const text = within(form).getByRole("textbox") as HTMLTextAreaElement;
      expect(text.value).toBe(TEXT);
      expect(
        box.compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();

      // Dismissed, nothing is capped and the box is no stop any more.
      fireEvent.click(
        within(alert).getByRole("button", { name: "Dismiss this error" }),
      );
      opened();
      const alerts = form.querySelector(
        "[data-composer-alerts]",
      ) as HTMLElement;
      expect(capOf(form)).toBe("");
      expect(alerts.hasAttribute("tabindex")).toBe(false);
      expect(alerts.getAttribute("role")).toBeNull();
    } finally {
      restore();
    }
  });

  /** Sends a comment naming ten people nobody is called, and waits for its refusal. */
  async function refuseLong(): Promise<HTMLElement> {
    const comment = vi.fn(() => {
      throw {
        error:
          "No one here is called @alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier. Nothing was sent.",
      };
    });
    const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
      hylla_card_comment: () => comment(),
    });
    panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
    opened();
    await sendComment("Ping @alpha-reviewer and nine more.");
    const form = screen.getByTestId("kanban-comment-form");
    await within(form).findByRole("alert");
    opened();
    return form;
  }

  const capOf = (form: HTMLElement) =>
    (form.querySelector("[data-composer-said-edge]") as HTMLElement).style
      .maxHeight;

  it("measures again as the window is resized: grown, nothing is capped, and back at 800x600 the cap is what it was", async () => {
    const area = { room: 349 };
    const restore = smallestWindow(area);
    try {
      const form = await refuseLong();
      const first = capOf(form);
      expect(first).not.toBe("");
      // 1400x900: the refusal shows whole, with the label line held too.
      area.room = 649;
      opened();
      expect(capOf(form)).toBe("");
      expect(
        (form.querySelector("[data-composer-top]") as HTMLElement).className,
      ).toContain("sticky");
      area.room = 349;
      opened();
      expect(capOf(form)).toBe(first);
    } finally {
      restore();
    }
  });

  it("gives the To row's room back while the phone's keyboard hides it, so nothing is held for a row not drawn", () => {
    // Too short for the label line, the row and the box: the row alone is
    // held, 44 px of it.
    const area = { room: 200, head: 30, rowShown: true };
    const restore = smallestWindow(area);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      expect(form.style.getPropertyValue("--composer-top")).toBe("44px");
      // The keyboard comes up and `phoneInputs.css` hides the row: the label
      // line, which now says who it goes to, fits with the box, and only its
      // 30 px is held.
      area.rowShown = false;
      opened();
      expect(form.style.getPropertyValue("--composer-top")).toBe("30px");
      expect(
        (form.querySelector("[data-composer-top]") as HTMLElement).className,
      ).toContain("sticky");
      // Back, the row is held again.
      area.rowShown = true;
      opened();
      expect(form.style.getPropertyValue("--composer-top")).toBe("44px");
    } finally {
      restore();
    }
  });

  it("at 420x280 asks the thread to give way, holds the To row over the words' first lines, and gives the room back when dismissed", async () => {
    const area = { room: 100 };
    const restore = smallestWindow(area);
    try {
      const form = await refuseLong();
      // Too short for the least of the row, the words, the box and Send.
      expect(form.hasAttribute("data-composer-squeezed")).toBe(true);
      const hint = form.querySelector<HTMLElement>("[data-composer-hint]");
      expect(hint).not.toBeNull();
      expect(hint?.className).toContain("sr-only");
      const send = form.querySelector<HTMLButtonElement>(
        'button[type="submit"]',
      );
      expect(send?.getAttribute("aria-describedby")?.split(" ")).toContain(
        hint?.id,
      );
      expect(hint?.textContent).toContain("sends.");
      // The card's thread gives its floor up to it: the stylesheet's own
      // rule, keyed on the form saying so.
      const body = screen.getByTestId("kanban-card-body");
      expect(body.className).toContain(
        "[[data-card-panel]:has([data-composer-squeezed])_&]:min-h-0",
      );
      expect(body.className).toContain(
        "[[data-card-panel]:has([data-composer-squeezed])_&]:basis-0",
      );
      // The row held, the words under it to the area's foot.
      const to = within(form).getByRole("group", { name: "To" });
      expect((to.parentElement as HTMLElement).className).toContain("sticky");
      expect(capOf(form)).toBe(`${100 - 44}px`);

      fireEvent.click(
        within(form).getByRole("button", { name: "Dismiss this error" }),
      );
      opened();
      expect(form.hasAttribute("data-composer-squeezed")).toBe(false);
    } finally {
      restore();
    }
  });

  it("tries the thread in place again once a resized window settles", async () => {
    // As measured going from 1400x900 to 800x600: the window's resize comes
    // first, then a narrow step on the way that asks for the room.
    const area = { room: 649 };
    const restore = smallestWindow(area);
    try {
      const form = await refuseLong();
      expect(form.hasAttribute("data-composer-squeezed")).toBe(false);
      vi.useFakeTimers();
      fireEvent(window, new Event("resize"));
      area.room = 100;
      opened();
      expect(form.hasAttribute("data-composer-squeezed")).toBe(true);
      // Settled at 800x600, the thread is back and everything fits it.
      area.room = 349;
      act(() => {
        vi.advanceTimersByTime(200);
      });
      expect(form.hasAttribute("data-composer-squeezed")).toBe(false);
      opened();
      expect(form.hasAttribute("data-composer-squeezed")).toBe(false);
    } finally {
      vi.useRealTimers();
      restore();
    }
  });

  it("keeps the thread given way where a settled window still has no room for its least, and gives it back where it has", async () => {
    // The card's own rules, as the stylesheet draws them: the thread scrolls
    // and keeps 96 px, the fieldset round the pinned area is drawn as
    // nothing. jsdom loads no stylesheet of the app's.
    const sheet = document.createElement("style");
    sheet.textContent =
      '[data-testid="kanban-card-body"] { overflow-y: auto; min-height: 96px; } fieldset { display: contents; }';
    document.head.append(sheet);
    const area = { room: 100 };
    const restore = smallestWindow(area);
    try {
      const form = await refuseLong();
      expect(form.hasAttribute("data-composer-squeezed")).toBe(true);
      vi.useFakeTimers();
      // Settled no taller: the thread back would leave the area 4 px, so it
      // stays given way, and the "To" row stays held over the words.
      fireEvent(window, new Event("resize"));
      act(() => {
        vi.advanceTimersByTime(200);
      });
      expect(form.hasAttribute("data-composer-squeezed")).toBe(true);
      const to = within(form).getByRole("group", { name: "To" });
      expect((to.parentElement as HTMLElement).className).toContain("sticky");
      // Settled at 1400x900, the thread's least back leaves room for all.
      area.room = 649;
      fireEvent(window, new Event("resize"));
      act(() => {
        vi.advanceTimersByTime(200);
      });
      expect(form.hasAttribute("data-composer-squeezed")).toBe(false);
    } finally {
      vi.useRealTimers();
      restore();
      sheet.remove();
    }
  });

  it("leaves a refusal whole where it, the To row and the box all fit", async () => {
    const restore = pinnedAreaOf(400);
    try {
      const comment = vi.fn(() => {
        throw { error: "No one here is called @ghost. Nothing was sent." };
      });
      const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
        hylla_card_comment: () => comment(),
      });
      panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
      opened();
      await sendComment("Ask @ghost.");
      const form = screen.getByTestId("kanban-comment-form");
      await within(form).findByRole("alert");
      opened();
      const alerts = form.querySelector(
        "[data-composer-alerts]",
      ) as HTMLElement;
      expect(capOf(form)).toBe("");
      expect(alerts.getAttribute("role")).toBeNull();
      expect(
        (form.querySelector("[data-composer-top]") as HTMLElement).className,
      ).toContain("sticky");
    } finally {
      restore();
    }
  });

  it("holds the label line, which says who it goes to while the phone's keyboard hides the To row, when a send error shows", async () => {
    // 800x600's pinned area, the keyboard up: the row hidden, its summary on
    // the 30 px label line. The refusal leaves no room for every part whole.
    const area = { room: 349, head: 30, rowShown: false };
    const restore = smallestWindow(area);
    try {
      const form = await refuseLong();
      expect(capOf(form)).not.toBe("");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      // The label line is held, and with it who it goes to.
      expect(top.className).toContain("sticky");
      expect(top.className).toContain("top-0");
      const summary = top.querySelector(
        "[data-composer-to-summary]",
      ) as HTMLElement;
      // The line's one button, which opens the row's list (DL-641).
      expect(summary.textContent).toBe("To lead");
      expect(
        within(summary)
          .getByRole("button", { name: "To lead. Change who gets this" })
          .getAttribute("aria-haspopup"),
      ).toBe("menu");
      expect(form.style.getPropertyValue("--composer-top")).toBe("30px");
      // The keyboard goes: the row is back, and it alone is held.
      area.rowShown = true;
      opened();
      expect(top.className).not.toContain("sticky");
      const to = within(form).getByRole("group", { name: "To" });
      expect((to.parentElement as HTMLElement).className).toContain("sticky");
    } finally {
      restore();
    }
  });

  it("counts the pinned area's top padding as room it does not have", () => {
    // 134 px: the label line, the row and the box at one line, 44 px each,
    // fit in it whole, but not in the 130 px its 4 px top padding leaves.
    const restore = pinnedAreaOf(134);
    try {
      panel(boardCard());
      const form = screen.getByTestId("kanban-comment-form");
      const dock = form.parentElement as HTMLElement;
      expect(dock.dataset.cardDock).toBe("");
      const top = form.querySelector("[data-composer-top]") as HTMLElement;
      // jsdom computes no padding from the stylesheet; set as measured.
      dock.style.paddingTop = "0px";
      opened();
      expect(top.className).toContain("sticky");
      dock.style.paddingTop = "4px";
      opened();
      expect(top.className).not.toContain("sticky");
      const to = within(form).getByRole("group", { name: "To" });
      expect((to.parentElement as HTMLElement).className).toContain("sticky");
    } finally {
      restore();
    }
  });

  it("brings Send into view with a refusal, below the box it sends", async () => {
    // Room for everything whole: nothing capped, only scrolled.
    const restore = smallestWindow({ room: 649 });
    try {
      const form = await refuseLong();
      const dock = form.parentElement as HTMLElement;
      const text = within(form).getByRole("textbox");
      // Out of the box, so only the refusal brings things into view.
      text.blur();
      // Send's row, which is what must show: where files go beside Send can
      // run to a second line.
      const send = within(form)
        .getByRole("button", { name: "Send comment" })
        .closest("[data-composer-send-row]") as HTMLElement;
      const alerts = form.querySelector(
        "[data-composer-alerts]",
      ) as HTMLElement;
      // In flow under the 44 px held lines: the words at 100, the box's foot
      // at 600, and Send's row's at 700, past the area's 649 px foot. Each
      // moves up as the area scrolls.
      const at = (el: HTMLElement, top: number, bottom: number) =>
        vi.spyOn(el, "getBoundingClientRect").mockImplementation(
          () =>
            ({
              top: top - dock.scrollTop,
              bottom: bottom - dock.scrollTop,
            }) as DOMRect,
        );
      at(alerts, 100, 460);
      at(text, 466, 600);
      at(send, 656, 700);
      dock.scrollTop = 0;
      opened();
      // Scrolled until Send's foot meets the area's, and no further.
      expect(dock.scrollTop).toBe(51);
    } finally {
      restore();
    }
  });

  it("shows the end of a capped box's text, where it was being written", async () => {
    const area = { room: 349, box: 134 };
    const restore = smallestWindow(area);
    try {
      const comment = vi.fn(() => {
        throw {
          error:
            "No one here is called @alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier. Nothing was sent.",
        };
      });
      const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
        hylla_card_comment: () => comment(),
      });
      panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
      // Measured at one line, 44 px, before the text grew it to six.
      area.box = 44;
      opened();
      area.box = 134;
      const form = screen.getByTestId("kanban-comment-form");
      const text = within(form).getByRole("textbox") as HTMLTextAreaElement;
      fireEvent.change(text, {
        target: { value: "Ping @alpha-reviewer and nine more." },
      });
      // Its 400 px of text shown to its end at six lines, 134 px, and not
      // being typed in: only the cap moves what shows.
      text.scrollTop = 400 - 134;
      text.blur();
      await act(async () => {
        fireEvent.click(
          within(form).getByRole("button", { name: "Send comment" }),
        );
      });
      await within(form).findByRole("alert");
      opened();
      expect(capOf(form)).not.toBe("");
      expect(document.activeElement).not.toBe(text);
      // Capped shorter, it still shows its end, never the slice above it.
      expect(text.scrollTop).toBe(400);
    } finally {
      restore();
    }
  });

  it("leaves a capped box where it was while the caret is in the middle of its text", async () => {
    const area = { room: 349, box: 134 };
    const restore = smallestWindow(area);
    try {
      const comment = vi.fn(() => {
        throw {
          error:
            "No one here is called @alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier. Nothing was sent.",
        };
      });
      const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
        hylla_card_comment: () => comment(),
      });
      panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
      area.box = 44;
      opened();
      area.box = 134;
      const form = screen.getByTestId("kanban-comment-form");
      const text = within(form).getByRole("textbox") as HTMLTextAreaElement;
      fireEvent.change(text, {
        target: { value: "Ping @alpha-reviewer and nine more." },
      });
      // Being edited in its middle, the caret on its fifth character, with
      // the browser showing the lines around it, as the send is refused and
      // the cap comes.
      act(() => {
        text.focus();
        text.setSelectionRange(5, 5);
      });
      text.scrollTop = 120;
      await act(async () => {
        fireEvent.click(
          within(form).getByRole("button", { name: "Send comment" }),
        );
      });
      await within(form).findByRole("alert");
      opened();
      expect(capOf(form)).not.toBe("");
      expect(document.activeElement).toBe(text);
      expect(text.selectionEnd).toBe(5);
      // The cap moves nothing out from under the caret.
      expect(text.scrollTop).toBe(120);
    } finally {
      restore();
    }
  });

  it("budgets the label line, not the hidden To row, when it says who the send is for in a tight area", async () => {
    // 800x600's pinned area with the phone's keyboard up: the row hidden,
    // the 30 px label line saying who. The words and the box share what the
    // label line, the gap under the box and Send leave, and no more: the
    // label line's 30 px is the row's, not room the caps may take.
    const area = { room: 349, head: 30, rowShown: false, box: 134 };
    const restore = smallestWindow(area);
    try {
      const comment = vi.fn(() => {
        throw {
          error:
            "No one here is called @alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier. Nothing was sent.",
        };
      });
      const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
        hylla_card_comment: () => comment(),
      });
      panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
      // Measured at one line before the text grew it to six.
      area.box = 44;
      opened();
      area.box = 134;
      const form = screen.getByTestId("kanban-comment-form");
      const text = within(form).getByRole("textbox") as HTMLTextAreaElement;
      fireEvent.change(text, {
        target: { value: "Ping @alpha-reviewer and nine more." },
      });
      text.blur();
      await act(async () => {
        fireEvent.click(
          within(form).getByRole("button", { name: "Send comment" }),
        );
      });
      await within(form).findByRole("alert");
      opened();
      const said = Number.parseFloat(capOf(form));
      // Send's foot, measured from the box's: the parts between, 44 px each.
      const body = form.querySelector("[data-composer-body]") as HTMLElement;
      const send = within(form).getByRole("button", { name: "Send comment" });
      let sendFoot = 0;
      let past = false;
      for (const part of body.children) {
        if (!(part instanceof HTMLElement)) continue;
        if (part.matches("[data-composer-box]")) {
          past = true;
          continue;
        }
        if (!past || part.offsetHeight === 0) continue;
        sendFoot += 44;
        if (part.contains(send)) break;
      }
      expect(sendFoot).toBe(44);
      // The box keeps its six lines, 134 px, and the words take the rest:
      // the held 30 px label line, the words, the box and Send fill the area
      // exactly. Counted as the hidden row's 0 px, the words would take 30
      // px more and push Send under the area's foot.
      expect(said).toBe(349 - 30 - 134 - 44);
    } finally {
      restore();
    }
  });

  /**
   * A ten-name refusal of text that grew the box to its six lines, 134 px,
   * sent from outside the box, so only the fit moves what shows.
   */
  async function refuseSixLines(area: { box?: number }): Promise<HTMLElement> {
    const comment = vi.fn(() => {
      throw {
        error:
          "No one here is called @alpha-reviewer, @bravo-builder, @charlie-planner, @delta-tester, @echo-auditor, @foxtrot-checker, @golf-designer, @hotel-writer, @india-researcher or @juliet-verifier. Nothing was sent.",
      };
    });
    const d = replyDesktop(vi.fn<AnswerDesk>(), undefined, {
      hylla_card_comment: () => comment(),
    });
    panel(boardCard(), { client: d.client, comment, answer: vi.fn() });
    // Measured at one line before the text grew it to six.
    area.box = 44;
    opened();
    area.box = 134;
    const form = screen.getByTestId("kanban-comment-form");
    const text = within(form).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(text, {
      target: { value: "Ping @alpha-reviewer and nine more." },
    });
    text.blur();
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await within(form).findByRole("alert");
    opened();
    return form;
  }

  /**
   * The phone's tab bar, its top `over` px above the 349 px pinned area's
   * foot, as a card that runs on under it puts it. jsdom lays the area out
   * from the screen's top.
   */
  function tabBarOver(over: number): () => void {
    const bar = document.createElement("nav");
    bar.setAttribute("data-phone-tab-bar", "");
    bar.getBoundingClientRect = () => new DOMRect(0, 349 - over, 402, 83);
    document.body.append(bar);
    return () => bar.remove();
  }

  it("keeps Send out from under the phone's tab bar with the keyboard down, the bar measured", async () => {
    // Keyboard down: the To row shown, 44 px, and held. The words and the
    // box share what the row, the gap and Send leave of the area. Of 349 px,
    // with no bar over it: words 131, box 130.
    const control = { room: 349 } as { room: number; box?: number };
    let restore = smallestWindow(control);
    try {
      const form = await refuseSixLines(control);
      expect(capOf(form)).toBe("131px");
    } finally {
      restore();
      cleanup();
    }
    // A device of its own: the words kept above are no draft of this one's.
    stubDraftStorage();
    // The bar drawn over the area's last 40 px: that is no room, and the
    // words give it up, 111 px, so Send's foot meets the bar's top.
    const area = { room: 349 } as { room: number; box?: number };
    restore = smallestWindow(area);
    const unbar = tabBarOver(40);
    try {
      const form = await refuseSixLines(area);
      const said = Number.parseFloat(capOf(form));
      expect(said).toBe(111);
      // The row, the words, the box at what the fit leaves it, and Send, in
      // the 309 px the bar leaves.
      expect(44 + said + 110 + 44).toBeLessThanOrEqual(349 - 40);
    } finally {
      unbar();
      restore();
    }
  });

  it("counts Send's whole row, where files go wrapping to a second line beside it", async () => {
    // The keyboard up, as in the budget above, but where files go takes two
    // lines beside Send: its row is 64 px, not Send's 44. Counted as Send's
    // 44, that second line went under the area's foot.
    const area = {
      room: 349,
      head: 30,
      rowShown: false,
      box: 134,
      sendRow: 64,
    };
    const restore = smallestWindow(area);
    try {
      const form = await refuseSixLines(area);
      expect(Number.parseFloat(capOf(form))).toBe(349 - 30 - 134 - 64);
    } finally {
      restore();
    }
  });

  it("counts the edge round the words, its border and the room inside it, in the words' height", async () => {
    // 600 px of area: the row, 360 px of words, the box and Send take 582,
    // and nothing is capped.
    const area = { room: 600 } as { room: number; box?: number };
    const restore = smallestWindow(area);
    try {
      const form = await refuseSixLines(area);
      expect(capOf(form)).toBe("");
      // The edge drawn round the words, 1 px of border and 12 px of room
      // inside it, above and below, as `CAPPED_EDGE` draws it. jsdom
      // computes no Tailwind, so it is set on the element itself.
      const edge = form.querySelector(
        "[data-composer-said-edge]",
      ) as HTMLElement;
      for (const side of ["Top", "Bottom"] as const) {
        edge.style[`border${side}Style`] = "solid";
        edge.style[`border${side}Width`] = "1px";
        edge.style[`padding${side}`] = "12px";
      }
      opened();
      // The words now take 386 px, 8 more than the 378 the row, the box and
      // Send leave: they are capped there. Counted without their edge, they
      // showed uncapped and Send went 26 px under the area's foot.
      expect(capOf(form)).toBe("378px");
      expect(44 + 378 + 134 + 44).toBe(600);
    } finally {
      restore();
    }
  });

  it("clips a capped refusal's scrolled words inside its edge, clear of the border, its foot too", async () => {
    const design = await loadAppDesign();
    const css = (token: string) => design.candidatesToCss([token])[0] ?? "";
    // What a box's own classes draw, at rest: no variant, no child rule.
    const atRest = (el: Element) =>
      [...el.classList]
        .filter((t) => !t.replace(/\[[^\]]*\]/g, "").includes(":"))
        .map(css)
        .join("\n");
    const restore = smallestWindow({ room: 349 });
    try {
      const form = await refuseLong();
      const region = within(form).getByRole("region", {
        name: "What went wrong",
      });
      // Tailwind's own compiler is the judge: jsdom draws and clips nothing.
      // The words scroll in a box that draws no edge of its own...
      const scroll = atRest(region);
      expect(scroll).toMatch(/overflow-y:\s*auto/);
      expect(scroll).not.toMatch(/border-width/);
      expect(scroll).not.toMatch(/padding/);
      // ...inside one that does not scroll: it draws the border on every
      // side, clips what is in it, and keeps room between the border and
      // where the scrolled words are cut off, above and below. Scrolled by
      // the box drawing the border, the words ran on to it and past it.
      const edge = region.parentElement as HTMLElement;
      expect(edge.dataset.composerSaidEdge).toBe("");
      expect(edge.style.maxHeight).not.toBe("");
      const drawn = atRest(edge);
      expect(drawn).toMatch(/border-width:\s*1px/);
      expect(drawn).toMatch(/overflow:\s*hidden/);
      expect(drawn).not.toMatch(/overflow-y:\s*auto/);
      expect(drawn).toMatch(
        /padding-block:\s*calc\(var\(--spacing\)\s*\*\s*3\)/,
      );
      // The alert in it gives up its own edge and the room inside it, which
      // the edge draws instead.
      const alert = within(region).getByRole("alert");
      expect(alert.parentElement).toBe(region);
      for (const [token, rule] of [
        ["*:data-[slot=alert]:border-0", /border-width:\s*0/],
        [
          "*:data-[slot=alert]:py-0",
          /padding-block:\s*calc\(var\(--spacing\)\s*\*\s*0\)|padding-block:\s*0/,
        ],
      ] as const) {
        expect([...region.classList]).toContain(token);
        expect(css(token)).toMatch(/\[data-slot="?alert"?\]/);
        expect(css(token)).toMatch(rule);
      }
    } finally {
      restore();
    }
  }, 60_000);

  it("folds one name too where it and Add would take two lines, as in a narrow pane", () => {
    const top = vi
      .spyOn(HTMLElement.prototype, "offsetTop", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "composer-to-add" ? 60 : 0;
      });
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockReturnValue(44);
    try {
      panel(boardCard());
      fireEvent.click(
        screen.getByRole("button", { name: "Respond to builder" }),
      );
      const to = within(screen.getByTestId("kanban-comment-form")).getByRole(
        "group",
        { name: "To" },
      );
      expect(
        within(to).getByRole("button", {
          name: "To builder. Change who gets this",
        }).textContent,
      ).toBe("builder");
    } finally {
      top.mockRestore();
      height.mockRestore();
    }
  });

  it("keeps a long first name to its least on the folded row, as the label line does", async () => {
    const LONG = "orchestrator-of-the-whole-board";
    const restore = chipsWrapAt("lead");
    try {
      panel(boardCard(), client(), { participants: [LONG] });
      const form = screen.getByTestId("kanban-comment-form");
      fireEvent.keyDown(
        within(form).getByRole("button", { name: "Add recipient" }),
        { key: "Enter" },
      );
      const menu = await screen.findByRole("menu");
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "lead" }),
      );
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: LONG }),
      );
      fireEvent.click(
        within(menu).getByRole("menuitemcheckbox", { name: "lead" }),
      );
      const folded = await within(form).findByTestId("composer-to-folded");
      expect(folded.textContent).toBe(`${LONG} +1`);
      expect(folded.getAttribute("aria-label")).toBe(
        `To ${LONG} and lead. Change who gets this`,
      );
      const first = folded.querySelector<HTMLElement>(
        "[data-composer-to-first]",
      );
      expect(first?.textContent).toBe(LONG);
      expect(first?.className).toContain("truncate");
      expect(first?.style.minWidth).toBe("6.5ch");
    } finally {
      restore();
    }
  });

  it("keeps every chip where they fit on one line", () => {
    const restore = chipsWrapAt("nobody");
    try {
      panel(boardCard());
      fireEvent.click(
        within(entry("c-builder")).getByRole("button", {
          name: "Respond all: lead, builder, planner",
        }),
      );
      expect(chips()).toEqual(["lead", "builder", "planner"]);
      expect(screen.queryByTestId("composer-to-folded")).toBeNull();
    } finally {
      restore();
    }
  });
});

describe("a reply's recipients", () => {
  it("start as whoever asked and the default recipients, and the send says so", async () => {
    const c = panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "builder",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
        ],
      }),
    );
    const form = screen.getByTestId("kanban-answer-form");
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((x) => x.getAttribute("data-recipient")),
    ).toEqual(["builder", ...DEFAULT_TO]);
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    expect(c.answer).toHaveBeenCalledWith(CARD, "q-open", "Yes.", [
      "builder",
      ...DEFAULT_TO,
    ]);
  });

  // A reply's To row kept on the device before the card took a default off.
  it("start without a default the card took off after the person's pick was kept (DL-694)", async () => {
    const question = {
      id: "q-open",
      author: "builder",
      title: "Ready?",
      body: "",
      caused_by: null,
      answers: [],
    };
    keepRecipients(answerToKey(CARD, "q-open"), [
      "orchestrator",
      "builder",
      "lead",
    ]);
    const c = panel(
      boardCard({
        to: [ME, "lead"],
        history: [
          {
            id: "c-off",
            author: ME,
            body: "Removed orchestrator.",
            change: { action: "recipients", removed: ["orchestrator"] },
          },
        ],
        questions: [question],
      }),
      client(),
      { defaults: ["lead", "orchestrator"] },
    );
    const form = screen.getByTestId("kanban-answer-form");
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((x) => x.getAttribute("data-recipient")),
    ).toEqual(["builder", "lead"]);
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    expect(c.answer).toHaveBeenCalledWith(CARD, "q-open", "Yes.", [
      "builder",
      "lead",
    ]);
  });
});

describe("how far each item has got (DL-439 item 7)", () => {
  const sent = boardCard({
    comments: [
      {
        id: "c-mine",
        author: ME,
        body: "Please look.",
        to: ["lead", "builder", "planner"],
        sent_at: AT,
        receipts: [
          { to: "lead", stage: "delivered", at: AT },
          { to: "lead", stage: "received", at: "2026-10-07T12:00:05Z" },
          { to: "builder", stage: "delivered", at: AT },
        ],
      },
      { id: "c-old", author: ME, body: "From before.", to: [] },
    ],
    to: ["lead"],
    sent_at: null,
    receipts: [],
  });

  it("says each state in words, one line each, under the item", () => {
    panel(sent);
    const lines = [
      ...entry("c-mine").querySelectorAll("[data-delivery-state]"),
    ].map((l) => [l.getAttribute("data-delivery-state"), l.textContent]);
    expect(lines).toEqual([
      ["received", "Received by lead"],
      ["delivered", "Delivered to builder"],
      ["pending", "Not delivered to planner"],
    ]);
    // Each with its own icon beside the words, never colour alone.
    for (const l of entry("c-mine").querySelectorAll("[data-delivery-state]"))
      expect(l.querySelector("svg[aria-hidden='true']")).not.toBeNull();
    // Sent to no one: never sent, so nothing is said.
    expect(entry("c-old").querySelector("[data-testid='delivery']")).toBeNull();
  });

  it("shows the times only when the line is opened, with the one fold arrow", () => {
    panel(sent);
    // Not the last comment, so it opens folded (DL-613).
    unfold(`comment by ${ME}`, entry("c-mine"));
    const delivery = entry("c-mine").querySelector(
      "[data-testid='delivery']",
    ) as HTMLElement;
    const body = delivery.querySelector("[data-fold-body]") as HTMLElement;
    expect(body.hidden).toBe(true);
    const arrow = within(delivery).getByRole("button", {
      name: /^Show delivery times/,
    });
    fireEvent.click(arrow);
    expect(body.hidden).toBe(false);
    const times = [...body.querySelectorAll("time")].map((t) =>
      t.getAttribute("datetime"),
    );
    expect(times).toEqual([AT, AT, "2026-10-07T12:00:05Z", AT]);
    expect(body.textContent).toContain("planner: not delivered yet");
    // Delivered and not yet received, said in so many words per name.
    const builder = [...body.querySelectorAll("li")].find((li) =>
      li.textContent?.startsWith("builder:"),
    );
    expect(builder?.textContent).toMatch(
      /^builder: delivered .+ · not yet received$/,
    );
  });

  it("keeps a line to the state's words, the first name and how many more, so it never runs a word a line in a narrow pane", () => {
    panel(
      boardCard({
        comments: [
          {
            id: "c-many",
            author: ME,
            body: "To all.",
            to: ["lead", "builder", "planner"],
            sent_at: AT,
            receipts: [],
          },
        ],
      }),
    );
    const line = entry("c-many").querySelector(
      "[data-delivery-state]",
    ) as HTMLElement;
    expect(line.textContent).toBe("Not delivered to lead and 2 more");
    expect(line.dataset.deliveryNames).toBe(
      JSON.stringify(["lead", "builder", "planner"]),
    );
    // The words stay whole on their line; the name is cut short beside its
    // count, never broken anywhere.
    const words = [...line.querySelectorAll("span")].find(
      (s) => s.textContent === "Not delivered to",
    );
    expect(words?.className).toContain("whitespace-nowrap");
    const name = [...line.querySelectorAll("span")].find(
      (s) => s.textContent === "lead",
    );
    expect(name?.className).toContain("truncate");
    expect(line.className).not.toContain("wrap-anywhere");
  });

  it("says so where the time a card was sent was not kept", () => {
    panel(sent);
    const card = screen
      .getAllByTestId("delivery")
      .find((d) => d.closest("[data-entry-id]") === null) as HTMLElement;
    expect(card.textContent).toContain("Not delivered to lead");
    expect(card.textContent).toContain("time not kept");
  });
});

describe("the reader's own reply, before the board holds it", () => {
  it("is named as the board names the reader, never a word of the screen's own", async () => {
    panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "builder",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
        ],
      }),
    );
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    const replies = await waitFor(() =>
      screen.getByRole("list", { name: "Replies" }),
    );
    expect(
      (replies.querySelector("[data-entry-by]") as HTMLElement).textContent,
    ).toBe(ME);
  });
});
