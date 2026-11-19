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
  waitFor,
  within,
} from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A card's own recipients change after it is made, from the screen (DL-681
 * item 6): one change sent as data, `to` alone, which the desktop records
 * with a line in the thread naming who did it (DL-688 item 3).
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/to";

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Who gets this",
    column: "todo",
    branch: null,
    body: "",
    version: "v7",
    author: "developer",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: ["developer"],
    to: ["lead"],
  };
}

function panel(
  edit: Answer = () => ({
    card_id: CARD,
    column: "todo",
    version: "v8",
    archived: false,
  }),
  card: KanbanFreeCard = boardCard(),
  aliases: Record<string, string> = {},
) {
  const d = desktop({ hylla_card_edit: edit });
  const onMoved = vi.fn();
  const view = (shown: KanbanFreeCard) => (
    <KanbanCardDetail
      card={shown}
      person="developer"
      recipientsDefault={["lead"]}
      participants={["lead", "planner", "valv"]}
      aliases={aliases}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={onMoved}
    />
  );
  const rendered = render(view(card));
  fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
  return {
    d,
    onMoved,
    rerender: (next: KanbanFreeCard) => rendered.rerender(view(next)),
  };
}

function begin(): HTMLElement {
  fireEvent.click(
    screen.getByRole("button", { name: "Change who gets this card" }),
  );
  return screen.getByRole("dialog", { name: "Who gets this card" });
}

function ticked(dialog: HTMLElement, name: string): boolean {
  return (within(dialog).getByRole("checkbox", { name }) as HTMLInputElement)
    .checked;
}

describe("who a card goes to", () => {
  it("changes after it is made: ticked names are sent as `to` alone, once, on Save", async () => {
    const { d, onMoved } = panel();
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const group = screen.getByRole("group", { name: "Who gets this card" });
    const lead = within(group).getByRole("checkbox", { name: "lead" });
    expect((lead as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(group).getByRole("checkbox", { name: "planner" }));
    fireEvent.click(lead);
    await act(async () => {
      fireEvent.click(within(group).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      { request: { card_id: CARD, card_version: "v7", to: ["planner"] } },
    ]);
    expect(onMoved).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Now goes to planner.")).toBeTruthy();
    expect(
      screen.queryByRole("group", { name: "Who gets this card" }),
    ).toBeNull();
  });

  it("returns focus to the same trigger after a save, and a board read never takes it", async () => {
    const { rerender } = panel();
    const trigger = screen.getByRole("button", {
      name: "Change who gets this card",
    });
    fireEvent.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    rerender({ ...boardCard(), version: "v8", to: ["lead", "planner"] });
    expect(
      screen.getByRole("button", { name: "Change who gets this card" }),
    ).toBe(trigger);
    const toggle = screen.getByTestId("kanban-card-head-toggle");
    toggle.focus();
    rerender({ ...boardCard(), version: "v9", to: ["lead", "planner"] });
    expect(document.activeElement).toBe(toggle);
  });

  it("reopens with accepted recipients and version before a board read", async () => {
    let version = 7;
    const { d } = panel(() => ({
      card_id: CARD,
      column: "todo",
      version: `v${++version}`,
      archived: false,
    }));
    let dialog = begin();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "lead" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    dialog = begin();
    const lead = within(dialog).getByRole("checkbox", { name: "lead" });
    expect(ticked(dialog, "lead")).toBe(false);
    fireEvent.click(lead);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "v7", to: [] },
      { card_id: CARD, card_version: "v8", to: ["lead"] },
    ]);
  });

  it("keeps an open recipient draft and its base when a remote version arrives", async () => {
    const { d, rerender } = panel(() => {
      throw "the card changed; reload and try again";
    });
    const dialog = begin();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "valv" }));
    // The other device's names equal the draft: still a change from what the
    // person began on, so it is sent, on the version they were shown.
    rerender({ ...boardCard(), version: "v9", to: ["lead", "valv"] });
    expect(screen.getByRole("dialog", { name: "Who gets this card" })).toBe(
      dialog,
    );
    expect(ticked(dialog, "valv")).toBe(true);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "v7", to: ["lead", "valv"] },
    ]);
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "reload and try again",
    );
  });

  it("drops the open recipient draft when the panel changes to another card ID", async () => {
    const next = {
      ...boardCard(),
      id: `${CARD}-other`,
      version: "other-v3",
      to: ["planner"],
    };
    const { d, rerender } = panel(() => ({
      card_id: next.id,
      column: "todo",
      version: "other-v4",
      archived: false,
    }));
    fireEvent.click(within(begin()).getByRole("checkbox", { name: "valv" }));
    rerender(next);
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([]);
    fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
    const dialog = begin();
    expect(ticked(dialog, "lead")).toBe(false);
    expect(ticked(dialog, "planner")).toBe(true);
    expect(ticked(dialog, "valv")).toBe(false);
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "lead" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: next.id, card_version: "other-v3", to: ["planner", "lead"] },
    ]);
  });

  it("never offers the card's maker, by any of its names: a card never reaches who made it, and the desktop refuses it", () => {
    const edit: Answer = () => ({
      card_id: CARD,
      column: "todo",
      version: "v8",
      archived: false,
    });
    panel(edit, { ...boardCard(), author: "planner" });
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    let group = screen.getByRole("group", { name: "Who gets this card" });
    expect(
      within(group).queryByRole("checkbox", { name: "planner" }),
    ).toBeNull();
    expect(within(group).getByRole("checkbox", { name: "lead" })).toBeTruthy();
    cleanup();

    // Made under an older name of one now offered under its current name.
    panel(
      edit,
      { ...boardCard(), author: "orchestrator" },
      { orchestrator: "valv" },
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    group = screen.getByRole("group", { name: "Who gets this card" });
    expect(within(group).queryByRole("checkbox", { name: "valv" })).toBeNull();
    expect(
      within(group).getByRole("checkbox", { name: "planner" }),
    ).toBeTruthy();
  });

  it("saves nothing when nothing changed, and Cancel puts the names back", async () => {
    const { d } = panel();
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    let group = screen.getByRole("group", { name: "Who gets this card" });
    fireEvent.click(within(group).getByRole("checkbox", { name: "valv" }));
    fireEvent.click(within(group).getByRole("button", { name: "Cancel" }));
    expect(
      screen.queryByRole("group", { name: "Who gets this card" }),
    ).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    group = screen.getByRole("group", { name: "Who gets this card" });
    expect(
      (
        within(group).getByRole("checkbox", {
          name: "valv",
        }) as HTMLInputElement
      ).checked,
    ).toBe(false);
    await act(async () => {
      fireEvent.click(within(group).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([]);
  });

  it("says the desktop's refusal in its words, and keeps the names ticked", async () => {
    panel(() => {
      throw "No one here is called ghost. Pick from the list.";
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const group = screen.getByRole("group", { name: "Who gets this card" });
    fireEvent.click(within(group).getByRole("checkbox", { name: "valv" }));
    await act(async () => {
      fireEvent.click(within(group).getByRole("button", { name: "Save" }));
    });
    const said = within(group).getByRole("alert");
    expect(said.getAttribute("data-tone")).toBe("error");
    expect(said.textContent).toContain("No one here is called ghost");
    expect(
      (
        within(group).getByRole("checkbox", {
          name: "valv",
        }) as HTMLInputElement
      ).checked,
    ).toBe(true);
  });

  it.each([
    [
      {
        names: ["planner"],
        note: "nobody holds this name now; it is kept for the next agent that takes it",
      },
      "Now goes to lead and planner. planner: nobody holds this name now; it is kept for the next agent that takes it",
    ],
    [
      {
        names: [],
        note: "Hylla could not check who holds these names now; the message is stored",
      },
      "Now goes to lead and planner. Hylla could not check who holds these names now; the message is stored",
    ],
  ])("says what the core told of a name added that nobody holds, %j, in its own words", async (notHeld, said) => {
    panel(() => ({
      card_id: CARD,
      column: "todo",
      version: "v8",
      archived: false,
      not_held: notHeld,
    }));
    const dialog = begin();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    // On the card's status line, which a screen reader hears.
    const line = screen.getByTestId("kanban-answer-status");
    expect(line.getAttribute("role")).toBe("status");
    await waitFor(() => expect(line.textContent).toBe(said));
  });

  it("keeps a name the card goes to shown and ticked, though the board no longer offers it", () => {
    panel(undefined, { ...boardCard(), to: ["lead", "ended"] });
    const dialog = begin();
    expect(ticked(dialog, "ended")).toBe(true);
    expect(ticked(dialog, "lead")).toBe(true);
  });

  it("names the dialog and group with one visible title", () => {
    panel();
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    expect(within(dialog).getAllByText("Who gets this card")).toHaveLength(1);
    expect(
      within(dialog).getByRole("group", { name: "Who gets this card" }),
    ).toBeTruthy();
  });

  it("passes axe, every rule, with the names open", async () => {
    panel();
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const result = await axe.run(
      screen.getByRole("group", { name: "Who gets this card" }),
      { rules: { "color-contrast": { enabled: false } } },
    );
    expect(result.violations.map((v) => v.id)).toEqual([]);
  });
});
