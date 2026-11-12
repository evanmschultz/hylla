// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  HyllaClient,
  KanbanColumn,
  KanbanFreeCard,
  LinkCandidates,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { NewCardPanel } from "./NewCard";
import { openPinnedBox } from "./pinnedBox.test-support";

// Each form that writes on the board, run for real with its picker and
// Hylla's own client: what it picks must reach the desktop with what it
// sends. Only the desktop answers, through Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  // cmdk keeps the chosen row in sight; jsdom draws nothing to scroll.
  Element.prototype.scrollIntoView = () => {};
  // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/host";
const Q = "hylla.work@main/question/which";
const TARGET = "hylla.work@main/card/target";
const OTHER = "hylla.work@main/card/other";

function hostCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Host",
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
        title: null,
        body: "Which one?",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
    // A reply starts with the card's own recipients.
    to: ["lead"],
  };
}

/** The cards the picker offers, those whose title holds the query. */
function candidates({ request }: Record<string, unknown>): LinkCandidates {
  const asked = request as { query: string; mode?: string; in_card?: string };
  if (asked.mode === "comment" && asked.in_card === CARD) {
    const items = [
      {
        kind: "comment" as const,
        id: "hylla.work@main/comment/own",
        card_id: CARD,
        entry: "comment" as const,
        author: "planner",
        first_line: "On the host card.",
      },
    ];
    return { mode: "comment", items, start: 0, total: items.length };
  }
  const query = asked.query.toLowerCase();
  const items = [
    { kind: "card" as const, id: TARGET, title: "Target card", column: "todo" },
    { kind: "card" as const, id: OTHER, title: "Other card", column: "todo" },
  ].filter((c) => c.title.toLowerCase().includes(query));
  return { mode: "card", items, start: 0, total: items.length };
}

function desk() {
  return desktop({
    hylla_link_candidates: candidates,
    hylla_kanban_card: () => ({ card: null, free_card: { archived: false } }),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/c",
      card_id: CARD,
      attached: 0,
    }),
    hylla_card_answer: () => ({
      answer_id: "hylla.work@main/answer/a",
      run_id: null,
      step_key: null,
      run_status: null,
    }),
    hylla_card_create: () => ({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
    }),
  });
}

function panel(c: HyllaClient): void {
  render(
    <KanbanCardDetail
      card={hostCard()}
      person="developer"
      recipientsDefault={["lead"]}
      client={c}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  openPinnedBox();
}

/** The comment form, switched to from the reply where it is not shown. */
function commentForm(): HTMLElement {
  const instead = screen.queryByRole("button", { name: "Comment instead" });
  if (instead !== null) fireEvent.click(instead);
  return screen.getByTestId("kanban-comment-form");
}

/** Types `chars` at the box's end, one key at a time, as a person does. */
function typeInBox(box: HTMLTextAreaElement, chars: string): void {
  for (const ch of chars) {
    const next = box.value + ch;
    fireEvent.change(box, {
      target: { value: next, selectionStart: next.length },
    });
  }
}

/** Types `[[`, asks for `title`, and picks it with Return. */
async function link(form: HTMLElement, title: string): Promise<void> {
  const box = boxOf(form);
  box.focus();
  typeInBox(box, "[[");
  const input = (await within(form).findByRole("combobox", {
    name: "Link to",
  })) as HTMLInputElement;
  fireEvent.change(input, { target: { value: title } });
  // Return waits on a list the typed words did not ask for, and the empty
  // query's list already shows this row: the list must answer these words.
  await waitFor(() => {
    const list = document.getElementById(
      input.getAttribute("aria-controls") ?? "",
    );
    expect(list).not.toBeNull();
    expect(list?.getAttribute("aria-busy")).toBeNull();
    expect(
      document.getElementById(input.getAttribute("aria-activedescendant") ?? "")
        ?.textContent,
    ).toContain(title);
  });
  fireEvent.keyDown(input, { key: "Enter" });
  // The box shows the link as its words; the text sent keeps the link.
  await waitFor(() => expect(shownLinks(form)).toContain(title));
}

/** The words of each picked link the box shows marked, in order. */
function shownLinks(form: HTMLElement): string[] {
  return [...form.querySelectorAll("[data-link-shown]")].map(
    (m) => m.textContent ?? "",
  );
}

function boxOf(form: HTMLElement): HTMLTextAreaElement {
  const boxes = within(form).getAllByRole("textbox");
  return boxes[boxes.length - 1] as HTMLTextAreaElement;
}

/** Types `[[`, picks this card in the Comment mode, then its one comment. */
async function linkOwnComment(form: HTMLElement): Promise<string> {
  const box = boxOf(form);
  box.focus();
  typeInBox(box, "[[");
  await within(form).findByRole("combobox", { name: "Link to" });
  fireEvent.click(within(form).getByRole("tab", { name: "Comment" }));
  fireEvent.click(
    await within(form).findByRole("option", { name: /This card/ }),
  );
  fireEvent.click(
    await within(form).findByRole("option", { name: /On the host card/ }),
  );
  await waitFor(() => expect(shownLinks(form)).toHaveLength(1));
  return box.value;
}

describe("a comment linked on its own card", () => {
  it("names the card by its title in the comment box, never as 'this card'", async () => {
    const d = desk();
    panel(d.client);
    const form = commentForm();
    const text = await linkOwnComment(form);
    expect(text).toBe("Comment by planner on Host");
    expect(shownLinks(form)).toEqual(["Comment by planner on Host"]);
  });

  it("names the card by its title in the reply box too", async () => {
    const d = desk();
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    const text = await linkOwnComment(form);
    expect(text).toBe("Comment by planner on Host");
    expect(shownLinks(form)).toEqual(["Comment by planner on Host"]);
  });
});

describe("a picked link in the box (Rule Zero)", () => {
  it("shows as its words, marked, never as its Markdown; the text sent keeps the link", async () => {
    const d = desk();
    panel(d.client);
    const form = commentForm();
    const box = boxOf(form);
    typeInBox(box, "See ");
    await link(form, "Target card");
    expect(box.value).toBe("See Target card");
    expect(box.value).not.toContain("./ref/");
    expect(shownLinks(form)).toEqual(["Target card"]);
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    const sent = d.calls("hylla_card_comment")[0].request as {
      text: string;
      links?: unknown;
    };
    expect(sent.text).toBe("See [Target card](./ref/r1)");
    expect(sent.links).toEqual([
      { key: "r1", target: { kind: "card", id: TARGET } },
    ]);
  });

  it("turns to plain words once edited inside, and is sent with no link", async () => {
    const d = desk();
    panel(d.client);
    const form = commentForm();
    const box = boxOf(form);
    typeInBox(box, "See ");
    await link(form, "Target card");
    // One letter taken out of the link's words.
    fireEvent.change(box, {
      target: { value: "See Targt card", selectionStart: 9 },
    });
    expect(box.value).toBe("See Targt card");
    expect(shownLinks(form)).toEqual([]);
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    const sent = d.calls("hylla_card_comment")[0].request as {
      text: string;
      links?: unknown[];
    };
    expect(sent.text).toBe("See Targt card");
    expect(sent.links ?? []).toEqual([]);
  });
});

describe("what each form sends with a picked link", () => {
  it("a comment sends the link it picked", async () => {
    const d = desk();
    panel(d.client);
    const form = commentForm();
    typeInBox(boxOf(form), "See ");
    await link(form, "Target card");
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    expect(
      (d.calls("hylla_card_comment")[0].request as { links?: unknown }).links,
    ).toEqual([{ key: "r1", target: { kind: "card", id: TARGET } }]);
  });

  it("a reply sends the link it picked", async () => {
    const d = desk();
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    typeInBox(boxOf(form), "Like ");
    await link(form, "Target card");
    fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    await waitFor(() => expect(d.calls("hylla_card_answer")).toHaveLength(1));
    expect(
      (d.calls("hylla_card_answer")[0].request as { links?: unknown }).links,
    ).toEqual([{ key: "r1", target: { kind: "card", id: TARGET } }]);
  });

  it("a new card sends the link its Details picked", async () => {
    const d = desk();
    const columns: KanbanColumn[] = [
      { name: "todo", label: "To do", position: 10 },
    ];
    render(
      <NewCardPanel
        client={d.client}
        columns={columns}
        person="developer"
        recipientsDefault={["lead"]}
        onClose={vi.fn()}
        onCreated={vi.fn()}
      />,
    );
    const form = screen.getByTestId("kanban-new-card-form");
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Follow up" },
    });
    typeInBox(
      within(form).getByLabelText("Details") as HTMLTextAreaElement,
      "After ",
    );
    await link(form, "Target card");
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() => expect(d.calls("hylla_card_create")).toHaveLength(1));
    expect(
      (d.calls("hylla_card_create")[0].request as { links?: unknown }).links,
    ).toEqual([{ key: "r1", target: { kind: "card", id: TARGET } }]);
  });

  it("a kept comment keeps its links: after a reload a new pick takes a new key, and both are sent", async () => {
    const d = desk();
    panel(d.client);
    let form = commentForm();
    typeInBox(boxOf(form), "See ");
    await link(form, "Target card");
    // The app reloads: everything held in memory is gone.
    cleanup();
    panel(d.client);
    form = commentForm();
    const box = boxOf(form);
    expect(box.value).toBe("See Target card");
    expect(shownLinks(form)).toEqual(["Target card"]);
    typeInBox(box, " and ");
    await link(form, "Other card");
    expect(box.value).toBe("See Target card and Other card");
    expect(shownLinks(form)).toEqual(["Target card", "Other card"]);
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    expect(
      (d.calls("hylla_card_comment")[0].request as { text?: string }).text,
    ).toBe("See [Target card](./ref/r1) and [Other card](./ref/r2)");
    expect(
      (d.calls("hylla_card_comment")[0].request as { links?: unknown }).links,
    ).toEqual([
      { key: "r1", target: { kind: "card", id: TARGET } },
      { key: "r2", target: { kind: "card", id: OTHER } },
    ]);
  });
});
