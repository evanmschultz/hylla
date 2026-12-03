// @vitest-environment jsdom

/**
 * Putting a card under another card and taking it out, from the card's own
 * actions. The card, its menu and Hylla's own client run for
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
import { parentChoices } from "./board";
import { DraftBoard } from "./boardDraft.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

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

describe("the card's immediate sub-cards", () => {
  it("lists only its own children, each opening that card", () => {
    const p = card("p", "ready");
    const x = card("x", "done", "p");
    const g = card("g", "ready", "x");
    const gg = card("gg", "done", "g");
    const y = card("y", "ready", "p");
    open(p, [p, x, g, gg, y, card("other", "ready")]);
    const tree = screen.getByRole("list", { name: "Sub-cards of Card p" });
    const names = (list: HTMLElement) =>
      within(list)
        .getAllByRole("button", { name: /^Open / })
        .map((b) => b.getAttribute("aria-label"));
    expect(names(tree)).toEqual([
      "Open Card x, in Done",
      "Open Card y, in Ready",
    ]);
    expect(
      screen.queryByRole("list", { name: "Sub-cards of Card x" }),
    ).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Open Card x, in Done" }),
    );
    expect(pendingQuestion()).toMatchObject({ id: x.id, what: "card" });
  });

  it("an opened sub-card lists its own direct sub-cards, and so on down", () => {
    const p = card("p", "ready");
    const x = card("x", "done", "p");
    const g = card("g", "ready", "x");
    const gg = card("gg", "done", "g");
    const all = [p, x, g, gg];
    const names = (title: string) =>
      within(screen.getByRole("list", { name: `Sub-cards of ${title}` }))
        .getAllByRole("button", { name: /^Open / })
        .map((b) => b.getAttribute("aria-label"));
    open(x, all);
    expect(names("Card x")).toEqual(["Open Card g, in Ready"]);
    expect(screen.queryByRole("button", { name: /^Open Card gg/ })).toBeNull();
    cleanup();
    open(g, all);
    expect(names("Card g")).toEqual(["Open Card gg, in Done"]);
    cleanup();
    open(gg, all);
    expect(screen.queryByTestId("kanban-card-sub-cards")).toBeNull();
  });

  it("says each child's open questions, and names a child's state on its chip", () => {
    const p = card("p", "ready");
    const one = {
      ...card("one", "ready", "p"),
      questions: [{ id: "q1", answers: [] }],
    } as unknown as KanbanFreeCard;
    const two = {
      ...card("two", "done", "p"),
      questions: [
        { id: "q2", answers: [] },
        { id: "q3", answers: [] },
        { id: "q4", answers: [{}] },
      ],
    } as unknown as KanbanFreeCard;
    open(p, [p, one, two]);
    const tree = screen.getByRole("list", { name: "Sub-cards of Card p" });
    expect(
      within(tree).getByRole("button", {
        name: "Open Card one, in Ready, 1 open question",
      }),
    ).toBeTruthy();
    expect(
      within(tree).getByRole("button", {
        name: "Open Card two, in Done, 2 open questions",
      }),
    ).toBeTruthy();
    fireEvent.click(
      within(tree).getByRole("button", { name: "Expand Card one" }),
    );
    expect(
      tree.querySelector(`[data-tree-card="${one.id}"]`)?.textContent,
    ).toBe("In Ready · 1 open");
    // The list's one picker is drawn only while a row's chip opens it.
    expect(within(tree).queryByRole("combobox")).toBeNull();
    expect(
      [...tree.querySelectorAll("[data-card-state]")].map((s) => s.textContent),
    ).toEqual(["Ready", "Done"]);
  });

  it("says only where a quiet child is, and draws no section without children", () => {
    const p = card("p", "ready");
    const quiet = card("quiet", "done", "p");
    open(p, [p, quiet]);
    fireEvent.click(screen.getByRole("button", { name: "Expand Card quiet" }));
    expect(
      document.querySelector(`[data-tree-card="${quiet.id}"]`)?.textContent,
    ).toBe("In Done");
    cleanup();
    const lone = card("lone", "ready");
    open(lone, [lone]);
    expect(screen.queryByTestId("kanban-card-sub-cards")).toBeNull();
  });

  // A release card holds about 200 sub-cards on a board of 14 columns: a
  // picker per row drew 200 selects and 2,800 options on opening it.
  it("with 200 sub-cards draws one state picker, its own, and each row names its column on its chip and opens its card", async () => {
    const many: KanbanColumn[] = Array.from({ length: 14 }, (_, i) => ({
      name: `col${i}`,
      label: `Column ${i}`,
      position: i,
    }));
    const p = card("p", "col0");
    const kids = Array.from({ length: 200 }, (_, i) =>
      card(`kid${i}`, `col${i % 14}`, "p"),
    );
    const started = performance.now();
    render(
      <KanbanCardDetail
        card={p}
        columns={many}
        boardCards={[p, ...kids]}
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    const took = performance.now() - started;
    // A measure for the report, never a pass mark: machines differ.
    console.info(
      `render of an opened card with 200 sub-cards: ${took.toFixed(1)} ms, ${document.querySelectorAll("select").length} select, ${document.querySelectorAll("option").length} option`,
    );
    expect(document.querySelectorAll("select")).toHaveLength(1);
    expect(document.querySelectorAll("option")).toHaveLength(many.length);
    expect(screen.getByRole("combobox", { name: "State of Card p" })).toBe(
      document.querySelector("select"),
    );
    const tree = screen.getByRole("list", { name: "Sub-cards of Card p" });
    // Every row found in one pass: jsdom compiles each new selector, so a
    // lookup per card id is slow over 200 rows.
    const rows = new Map(
      Array.from(
        tree.querySelectorAll<HTMLElement>("[data-sub-card-row]"),
        (row) => [row.dataset.subCardRow, row],
      ),
    );
    expect(rows.size).toBe(kids.length);
    for (const [i, kid] of kids.entries()) {
      const where = `Column ${i % 14}`;
      const row = rows.get(kid.id) as HTMLElement;
      expect(row.querySelector("[data-card-state]")?.textContent).toBe(where);
      // Read by attribute: a role query per row costs seconds in jsdom. The
      // role queries below and in the tests above cover the same names.
      const opens = row.querySelector("[data-sub-card-id]") as HTMLElement;
      expect(opens.tagName).toBe("BUTTON");
      expect(opens.getAttribute("aria-label")).toBe(
        `Open ${kid.title}, in ${where}`,
      );
      const chip = row.querySelector("[data-state-chip]") as HTMLElement;
      expect(chip.tagName).toBe("BUTTON");
      expect(chip.getAttribute("aria-label")).toBe(
        `State of ${kid.title}: ${where}. Change`,
      );
    }
    const pickedAt = performance.now();
    // A row's picker is the list's one picker, for that row only.
    fireEvent.click(
      tree.querySelector(
        `[data-sub-card-row="${kids[3].id}"] [data-state-chip]`,
      ) as HTMLElement,
    );
    const picker = await screen.findByTestId("kanban-sub-card-move-to");
    console.info(
      `opening a row's picker: ${(performance.now() - pickedAt).toFixed(1)} ms`,
    );
    expect(
      within(picker).getAllByRole("button", { name: /^Column / }),
    ).toHaveLength(many.length);
    expect(document.querySelectorAll("select").length).toBeLessThanOrEqual(2);
    expect(document.querySelectorAll("option")).toHaveLength(many.length);
    fireEvent.keyDown(picker, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-sub-card-move-to")).toBeNull(),
    );
    const opener = within(
      tree.querySelector(`[data-sub-card-row="${kids[15].id}"]`) as HTMLElement,
    ).getByRole("button", { name: "Open Card kid15, in Column 1" });
    // A native button: Enter and Space press it once it holds focus.
    expect(opener.tagName).toBe("BUTTON");
    opener.focus();
    expect(document.activeElement).toBe(opener);
    fireEvent.click(opener);
    expect(pendingQuestion()).toMatchObject({ id: kids[15].id, what: "card" });
  });

  it("shows no tree for a card with no sub-cards", () => {
    const a = card("a", "ready");
    open(a, [a]);
    expect(screen.queryByRole("list", { name: /Sub-cards of/ })).toBeNull();
  });
});

describe("moving a sub-card from its row", () => {
  const p = card("p", "ready");
  const one = card("one", "ready", "p");
  const two = card("two", "done", "p");
  const rowOf = (c: KanbanFreeCard) =>
    document.querySelector(`[data-sub-card-row="${c.id}"]`) as HTMLElement;
  const chipOf = (c: KanbanFreeCard, where: string) =>
    within(rowOf(c)).getByRole("button", {
      name: `State of ${c.title}: ${where}. Change`,
    });
  const pick = async (column: string) => {
    const picker = await screen.findByTestId("kanban-sub-card-move-to");
    fireEvent.click(within(picker).getByRole("button", { name: column }));
  };
  const moved = (column: string) => () => ({
    card_id: one.id,
    version: "one-v2",
    column,
    archived: false,
  });

  it("moves it with the card's shown version, and focus goes back to its chip", async () => {
    desktop.hylla_card_move = moved("done");
    const { onMoved } = open(p, [p, one, two]);
    const chip = chipOf(one, "Ready");
    // A native button: Enter and Space press it once it holds focus.
    expect(chip.tagName).toBe("BUTTON");
    chip.focus();
    fireEvent.click(chip);
    const picker = await screen.findByTestId("kanban-sub-card-move-to");
    expect(picker.textContent).toContain("Move “Card one” to");
    // Its own column is ticked and cannot be chosen.
    expect(
      (
        within(picker).getByRole("button", {
          name: "Ready",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);
    await pick("Done");
    await waitFor(() => expect(onMoved).toHaveBeenCalledTimes(1));
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: one.id, card_version: "one-v1", column: "done" } },
    ]);
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-sub-card-move-to")).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(chip));
    await waitFor(() => expect(chip.getAttribute("aria-disabled")).toBeNull());
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("closes on Escape with nothing sent, and focus goes back to its chip", async () => {
    open(p, [p, one, two]);
    const chip = chipOf(two, "Done");
    chip.focus();
    fireEvent.click(chip);
    const picker = await screen.findByTestId("kanban-sub-card-move-to");
    fireEvent.keyDown(picker, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-sub-card-move-to")).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(chip));
    expect(sent).toEqual([]);
  });

  it("says a refused move on its row and keeps the state", async () => {
    // The desktop left the card where it was.
    desktop.hylla_card_move = moved("ready");
    open(p, [p, one, two]);
    fireEvent.click(chipOf(one, "Ready"));
    await pick("Done");
    const alert = await within(rowOf(one)).findByRole("alert");
    expect(alert.textContent).toBe(
      "Card not moved. Its state has not changed.",
    );
    expect(alert.dataset.tone).toBe("error");
    expect(chipOf(one, "Ready")).toBeTruthy();
    expect(within(rowOf(two)).queryByRole("alert")).toBeNull();
  });

  it("says a thrown move error on its row, and unlocks the chip", async () => {
    let refuse: (why: string) => void = () => {};
    desktop.hylla_card_move = () =>
      new Promise((_, reject) => {
        refuse = reject;
      });
    open(p, [p, one, two]);
    const chip = chipOf(one, "Ready");
    expect(chip.getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(chip);
    await pick("Done");
    await waitFor(() =>
      expect(chip.getAttribute("aria-disabled")).toBe("true"),
    );
    // A press while it moves opens nothing.
    fireEvent.click(chip);
    expect(screen.queryByTestId("kanban-sub-card-move-to")).toBeNull();
    refuse("Move refused");
    const alert = await within(rowOf(one)).findByRole("alert");
    expect(alert.textContent).toContain("Move refused");
    expect(alert.dataset.tone).toBe("error");
    expect(chip.getAttribute("aria-disabled")).toBeNull();
    expect(chipOf(one, "Ready")).toBe(chip);
  });

  it("clears an earlier failure when the next move starts", async () => {
    let calls = 0;
    desktop.hylla_card_move = () => {
      calls += 1;
      if (calls === 1) throw "Move refused";
      return new Promise(() => {});
    };
    open(p, [p, one, two]);
    fireEvent.click(chipOf(one, "Ready"));
    await pick("Done");
    await within(rowOf(one)).findByRole("alert");
    fireEvent.click(chipOf(one, "Ready"));
    await pick("Done");
    await waitFor(() => expect(calls).toBe(2));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("the opened card's top", () => {
  // The board's own state chip, inside the card's one bar.
  const header = (title: string) =>
    screen
      .getByRole("region", { name: title })
      .querySelector("[data-card-head-bar] [data-state-chip]");

  it("is the board's own header, with a breadcrumb to its parent", () => {
    const p = card("p", "ready");
    const kid = card("kid", "done", "p");
    const coloured = COLUMNS.map((c) =>
      c.name === "done" ? { ...c, colour: "green" } : c,
    );
    render(
      <KanbanCardDetail
        card={kid}
        columns={coloured}
        boardCards={[p, kid]}
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    // The top wears the card's column colour, as its board tile does.
    const top = screen
      .getByRole("region", { name: "Card kid" })
      .querySelector('[data-slot="card-header"]') as HTMLElement;
    expect(top.style.borderLeftColor).toBe(
      "var(--board-colour-green, var(--muted-foreground))",
    );
    expect(header("Card kid")).not.toBeNull();
    expect(
      screen.getByRole("combobox", { name: "State of Card kid" }),
    ).toBeTruthy();
    expect(
      screen.getByRole("navigation", { name: "Card breadcrumb" }).textContent,
    ).toContain("Card p");
  });

  it("shows a move from its state chip at once, and the next move sends the new version", async () => {
    const a = card("a", "ready");
    let version = 1;
    desktop.hylla_card_move = (args) => {
      version += 1;
      const { request } = args as { request: { column: string } };
      return {
        card_id: a.id,
        version: `a-v${version}`,
        column: request.column,
        archived: false,
      };
    };
    const { onMoved } = open(a, [a]);
    const chip = () =>
      screen.getByRole("combobox", {
        name: "State of Card a",
      }) as HTMLSelectElement;
    fireEvent.change(chip(), { target: { value: "done" } });
    await waitFor(() => expect(onMoved).toHaveBeenCalledTimes(1));
    // The board has not read the move yet: the chip and the bar show it anyway.
    await waitFor(() => expect(chip().value).toBe("done"));
    await waitFor(() => expect(chip().disabled).toBe(false));
    fireEvent.change(chip(), { target: { value: "ready" } });
    await waitFor(() => expect(onMoved).toHaveBeenCalledTimes(2));
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: a.id, card_version: "a-v1", column: "done" } },
      { request: { card_id: a.id, card_version: "a-v2", column: "ready" } },
    ]);
    // Both moves landed: the chip says nothing failed.
    expect(
      screen.queryByText("Card not moved. Its state has not changed."),
    ).toBeNull();
  });

  it("wears the colour of the column a move left it in, before the board reads it", async () => {
    const a = card("a", "ready");
    desktop.hylla_card_move = () => ({
      card_id: a.id,
      version: "a-v2",
      column: "done",
      archived: false,
    });
    const coloured = COLUMNS.map((c) =>
      c.name === "done" ? { ...c, colour: "green" } : c,
    );
    const onMoved = vi.fn();
    render(
      <KanbanCardDetail
        card={a}
        columns={coloured}
        boardCards={[a]}
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={onMoved}
      />,
    );
    const top = screen
      .getByRole("region", { name: "Card a" })
      .querySelector('[data-slot="card-header"]') as HTMLElement;
    expect(top.style.borderLeftColor).toBe("var(--muted-foreground)");
    fireEvent.change(
      screen.getByRole("combobox", { name: "State of Card a" }),
      {
        target: { value: "done" },
      },
    );
    await waitFor(() => expect(onMoved).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(top.style.borderLeftColor).toBe(
        "var(--board-colour-green, var(--muted-foreground))",
      ),
    );
  });

  it("names the state in words, with no chip to change, while writes are off", () => {
    const p = card("p", "ready");
    const kid = card("kid", "done", "p");
    render(
      <KanbanCardDetail
        card={p}
        columns={COLUMNS}
        boardCards={[p, kid]}
        writesOff="The desktop is out of reach."
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(
      screen
        .getByRole("region", { name: "Card p" })
        .querySelector("[data-card-state-row] [data-card-state]")?.textContent,
    ).toBe("Ready");
    // A sub-card's row names its state in plain words, with no chip to press.
    const row = document.querySelector(
      `[data-sub-card-row="${kid.id}"]`,
    ) as HTMLElement;
    expect(row.querySelector("[data-card-state]")?.textContent).toBe("Done");
    expect(
      within(row).queryByRole("button", { name: /^State of / }),
    ).toBeNull();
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
