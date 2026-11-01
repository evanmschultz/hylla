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

  it("sends only once when Save is clicked again while the request is pending", async () => {
    let answer: (value: unknown) => void = () => undefined;
    const { d, onMoved } = panel(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    const busy = within(dialog).getByRole("button", { name: "Saving…" });
    expect(busy.getAttribute("aria-disabled")).toBe("true");
    await act(async () => {
      fireEvent.click(busy);
    });
    const expected = [
      {
        request: { card_id: CARD, card_version: "v7", to: ["lead", "planner"] },
      },
    ];
    expect(d.calls("hylla_card_edit")).toEqual(expected);
    expect(onMoved).not.toHaveBeenCalled();
    await act(async () => {
      answer({ card_id: CARD, column: "todo", version: "v8", archived: false });
    });
    expect(d.calls("hylla_card_edit")).toEqual(expected);
    expect(onMoved).toHaveBeenCalledTimes(1);
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
  });

  it("saves an equal-size replacement even when one recipient stays", async () => {
    const { d } = panel(undefined, { ...boardCard(), to: ["lead", "planner"] });
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "valv" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      { request: { card_id: CARD, card_version: "v7", to: ["lead", "valv"] } },
    ]);
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
  });

  it.each([
    "Close",
    "Escape",
  ])("discards a recipient draft on %s and reopens from the card", (dismiss) => {
    const { d } = panel();
    const begin = () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Change who gets this card" }),
      );
      return screen.getByRole("dialog", { name: "Who gets this card" });
    };
    let dialog = begin();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "lead" }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "valv" }));
    if (dismiss === "Close") {
      fireEvent.click(
        within(dialog).getByRole("button", { name: "Close", exact: true }),
      );
    } else {
      fireEvent.keyDown(dialog, { key: "Escape" });
    }
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([]);
    dialog = begin();
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "lead",
        }) as HTMLInputElement
      ).checked,
    ).toBe(true);
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "valv",
        }) as HTMLInputElement
      ).checked,
    ).toBe(false);
    expect(d.calls("hylla_card_edit")).toEqual([]);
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
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const old = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(old).getByRole("checkbox", { name: "valv" }));
    rerender(next);
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([]);
    fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "lead",
        }) as HTMLInputElement
      ).checked,
    ).toBe(false);
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "planner",
        }) as HTMLInputElement
      ).checked,
    ).toBe(true);
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "valv",
        }) as HTMLInputElement
      ).checked,
    ).toBe(false);
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "lead" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: {
          card_id: next.id,
          card_version: "other-v3",
          to: ["planner", "lead"],
        },
      },
    ]);
  });

  it("keeps an open recipient draft and its base when a remote version arrives", async () => {
    const { d, rerender } = panel(() => {
      throw "the card changed; reload and try again";
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "valv" }));
    // Remote recipients equal the local draft: this is still an edit against
    // the captured base, not a no-op against the new read.
    rerender({ ...boardCard(), version: "v9", to: ["lead", "valv"] });
    expect(screen.getByRole("dialog", { name: "Who gets this card" })).toBe(
      dialog,
    );
    expect(
      (
        within(dialog).getByRole("checkbox", {
          name: "valv",
        }) as HTMLInputElement
      ).checked,
    ).toBe(true);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      { request: { card_id: CARD, card_version: "v7", to: ["lead", "valv"] } },
    ]);
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "reload and try again",
    );
  });

  it("reopens with accepted recipients and version before a board read", async () => {
    let version = 7;
    const { d } = panel(() => ({
      card_id: CARD,
      column: "todo",
      version: `v${++version}`,
      archived: false,
    }));
    const begin = () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Change who gets this card" }),
      );
      return screen.getByRole("dialog", { name: "Who gets this card" });
    };
    let dialog = begin();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "lead" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    dialog = begin();
    const lead = within(dialog).getByRole("checkbox", { name: "lead" });
    expect((lead as HTMLInputElement).checked).toBe(false);
    fireEvent.click(lead);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      { request: { card_id: CARD, card_version: "v7", to: [] } },
      { request: { card_id: CARD, card_version: "v8", to: ["lead"] } },
    ]);
  });

  it("returns focus to the stable trigger after saving without stealing it on a poll", async () => {
    const { rerender } = panel();
    const oldTrigger = screen.getByRole("button", {
      name: "Change who gets this card",
    });
    fireEvent.click(oldTrigger);
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    rerender({ ...boardCard(), version: "v8", to: ["lead", "planner"] });
    const newTrigger = screen.getByRole("button", {
      name: "Change who gets this card",
    });
    expect(newTrigger).toBe(oldTrigger);
    await waitFor(() => expect(document.activeElement).toBe(newTrigger));
    const toggle = screen.getByTestId("kanban-card-head-toggle");
    toggle.focus();
    rerender({ ...boardCard(), version: "v9", to: ["lead", "planner"] });
    expect(document.activeElement).toBe(toggle);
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
    expect(
      screen.queryByRole("dialog", { name: "Who gets this card" }),
    ).toBeNull();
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
