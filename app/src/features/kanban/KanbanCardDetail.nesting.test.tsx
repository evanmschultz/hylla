// @vitest-environment jsdom

/**
 * Putting a card under another card and taking it out, from the card's own
 * actions (DL-665 item 3). The card, its menu and Hylla's own client run for
 * real; only the desktop answers, through Tauri's own IPC mock.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  createHyllaClient,
  type KanbanColumn,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { pendingQuestion } from "@/lib/questionLink";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftBoard } from "./boardDraft.test-support";
import { KanbanCardDetail, parentChoices } from "./KanbanCardDetail";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

let sent: { cmd: string; args: unknown }[] = [];
let desktop: Record<string, (args: unknown) => unknown> = {};

beforeEach(() => {
  stubDraftStorage();
  sent = [];
  desktop = {};
  mockWindows("main");
  // The box's draft, kept as the desktop keeps it, is no card change: kept
  // apart from what the card sent.
  const drafts = new DraftBoard().answers();
  mockIPC(
    (cmd, args) => {
      const draft = drafts[cmd];
      if (draft !== undefined) return draft(args as Record<string, unknown>);
      sent.push({ cmd, args });
      const answer = desktop[cmd];
      if (answer === undefined) throw `the test's desktop has no ${cmd}`;
      return answer(args);
    },
    { shouldMockEvents: true },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const COLUMNS: KanbanColumn[] = [
  { name: "ready", label: "Ready", position: 0 },
  { name: "done", label: "Done", position: 1 },
];

const card = (
  key: string,
  column: string,
  parent?: string,
): KanbanFreeCard => ({
  id: `hylla.work@main/card/${key}`,
  title: `Card ${key}`,
  column,
  branch: null,
  body: "",
  version: `${key}-v1`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(parent === undefined ? {} : { parent: `hylla.work@main/card/${parent}` }),
});

function open(shown: KanbanFreeCard, all: KanbanFreeCard[]) {
  const onMoved = vi.fn();
  render(
    <KanbanCardDetail
      card={shown}
      columns={COLUMNS}
      boardCards={all}
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={onMoved}
    />,
  );
  return { onMoved };
}

async function menu(): Promise<HTMLElement> {
  fireEvent.keyDown(screen.getByRole("button", { name: "Card actions" }), {
    key: "Enter",
  });
  return screen.findByRole("menu");
}

const description = (title: string) =>
  screen
    .getByRole("region", { name: title })
    .querySelector('[data-slot="card-description"]')?.textContent;

describe("putting a card under another", () => {
  it("offers every other card but its own sub-cards, finds by title, and sends only the parent", async () => {
    const a = card("a", "ready");
    const b = card("b", "done", "a");
    const c = card("c", "done", "b");
    const other = card("other", "ready");
    desktop.hylla_card_reparent = () => ({
      card_id: a.id,
      version: "a-v2",
      column: "ready",
      archived: false,
    });
    const { onMoved } = open(a, [a, b, c, other]);

    fireEvent.click(
      within(await menu()).getByRole("menuitem", { name: "Put under a card…" }),
    );
    const pick = await screen.findByTestId("kanban-card-parent-pick");
    // Its own sub-cards, at any depth, would make a loop: never offered.
    expect(
      within(pick)
        .getAllByRole("button")
        .filter((x) => x.hasAttribute("data-parent-choice"))
        .map((x) => x.getAttribute("data-parent-choice")),
    ).toEqual([other.id]);
    fireEvent.change(within(pick).getByLabelText("Find a card"), {
      target: { value: "nothing like it" },
    });
    expect(within(pick).getByRole("status").textContent).toBe(
      "No card has those words in its title.",
    );
    fireEvent.change(within(pick).getByLabelText("Find a card"), {
      target: { value: "OTHER" },
    });
    fireEvent.click(within(pick).getByRole("button", { name: /Card other/ }));

    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Put under “Card other”.",
      ),
    );
    expect(description("Card a")).toContain("under “Card other”");
    expect(sent).toEqual([
      {
        cmd: "hylla_card_reparent",
        args: {
          request: { card_id: a.id, card_version: "a-v1", parent_id: other.id },
        },
      },
    ]);
    expect(onMoved).toHaveBeenCalledTimes(1);
  });

  it("takes a card out from under its parent, and says so", async () => {
    const p = card("p", "ready");
    const kid = card("kid", "done", "p");
    desktop.hylla_card_reparent = () => ({
      card_id: kid.id,
      version: "kid-v2",
      column: "done",
      archived: false,
    });
    open(kid, [p, kid]);
    expect(description("Card kid")).toBe("In Done · under “Card p”");

    fireEvent.click(
      within(await menu()).getByRole("menuitem", {
        name: "Take out from under “Card p”",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Taken out from under “Card p”.",
      ),
    );
    expect(description("Card kid")).toBe("In Done");
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: kid.id, card_version: "kid-v1" } },
    ]);
  });

  // The board has not read either change yet: the card shows both, its new
  // parent kept through the move made right after.
  it("keeps a new parent shown through a move made before the board reads it", async () => {
    const a = card("a", "ready");
    const other = card("other", "ready");
    desktop.hylla_card_reparent = () => ({
      card_id: a.id,
      version: "a-v2",
      column: "ready",
      archived: false,
    });
    desktop.hylla_card_move = () => ({
      card_id: a.id,
      version: "a-v3",
      column: "done",
      archived: false,
    });
    open(a, [a, other]);
    fireEvent.click(
      within(await menu()).getByRole("menuitem", { name: "Put under a card…" }),
    );
    const pick = await screen.findByTestId("kanban-card-parent-pick");
    fireEvent.click(within(pick).getByRole("button", { name: /Card other/ }));
    await waitFor(() =>
      expect(description("Card a")).toBe("In Ready · under “Card other”"),
    );
    fireEvent.click(
      within(await menu()).getByRole("menuitem", {
        name: "Move right to Done",
      }),
    );
    await waitFor(() =>
      expect(description("Card a")).toBe("In Done · under “Card other”"),
    );
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: a.id, card_version: "a-v1", parent_id: other.id } },
      { request: { card_id: a.id, card_version: "a-v2", column: "done" } },
    ]);
  });

  it("keeps its parent shown when it moves column", async () => {
    const p = card("p", "ready");
    const kid = card("kid", "ready", "p");
    desktop.hylla_card_move = () => ({
      card_id: kid.id,
      version: "kid-v2",
      column: "done",
      archived: false,
    });
    open(kid, [p, kid]);
    fireEvent.click(
      within(await menu()).getByRole("menuitem", {
        name: "Move right to Done",
      }),
    );
    await waitFor(() =>
      expect(description("Card kid")).toBe("In Done · under “Card p”"),
    );
  });

  it("shows a refusal in an alert with the desktop's words, and keeps the card as it was", async () => {
    const a = card("a", "ready");
    const b = card("b", "ready");
    desktop.hylla_card_reparent = () => {
      throw "That card is already under this one, so this would make a loop. Nothing was changed.";
    };
    open(a, [a, b]);
    fireEvent.click(
      within(await menu()).getByRole("menuitem", { name: "Put under a card…" }),
    );
    const pick = await screen.findByTestId("kanban-card-parent-pick");
    fireEvent.click(within(pick).getByRole("button", { name: /Card b/ }));
    const alert = await screen.findByTestId("kanban-card-actions-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Parent not changed");
    expect(alert.textContent).toContain("would make a loop");
    expect(description("Card a")).toBe("In Ready");
  });

  it("counts a parent's sub-cards by column on its header", () => {
    const p = card("p", "ready");
    open(p, [
      p,
      card("x", "done", "p"),
      card("y", "done", "p"),
      card("z", "ready", "p"),
    ]);
    expect(description("Card p")).toBe(
      "In Ready · 3 sub-cards: 1 in Ready, 2 in Done",
    );
  });
});

describe("the card's whole tree", () => {
  it("lists every card under it at any depth, each opening that card (DL-684 item 6)", () => {
    const p = card("p", "ready");
    const x = card("x", "done", "p");
    const g = card("g", "ready", "x");
    const gg = card("gg", "done", "g");
    const y = card("y", "ready", "p");
    open(p, [p, x, g, gg, y, card("other", "ready")]);
    const tree = screen.getByRole("list", { name: "Sub-cards of Card p" });
    const names = (list: HTMLElement) =>
      within(list)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label"));
    expect(names(tree)).toEqual([
      "Open Card x, in Done",
      "Open Card g, in Ready",
      "Open Card gg, in Done",
      "Open Card y, in Ready",
    ]);
    // Each level is its own list, inside the row above it.
    const underX = screen.getByRole("list", { name: "Sub-cards of Card x" });
    expect(tree.contains(underX)).toBe(true);
    expect(names(underX)).toEqual([
      "Open Card g, in Ready",
      "Open Card gg, in Done",
    ]);
    fireEvent.click(
      screen.getByRole("button", { name: "Open Card gg, in Done" }),
    );
    expect(pendingQuestion()).toMatchObject({ id: gg.id, what: "card" });
  });

  it("shows no tree for a card with no sub-cards", () => {
    const a = card("a", "ready");
    open(a, [a]);
    expect(screen.queryByRole("list", { name: /Sub-cards of/ })).toBeNull();
  });
});

describe("parentChoices", () => {
  it("leaves out the card and everything under it, and ends on a stored loop", () => {
    const a = card("a", "ready", "c");
    const b = card("b", "ready", "a");
    const c = card("c", "ready", "b");
    const free = card("free", "ready");
    expect(parentChoices(a, [a, b, c, free]).map((x) => x.id)).toEqual([
      free.id,
    ]);
  });
});
