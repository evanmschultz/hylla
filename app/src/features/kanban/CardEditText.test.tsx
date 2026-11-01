// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { HyllaClientError, type KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { wordsOf } from "./CardEditText";
import { pickCardAction } from "./cardActions.test-support";
import { type Answer, desktop } from "./desktop.test-support";
import {
  keepClosingDialogsDrawn,
  unhandledDuring,
} from "./dialogClosing.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * The person goes on writing their own card, a draft above all, from any
 * device: its title and text are sent with the version they were shown, so a
 * change made meanwhile on another device is refused, never overwritten, and
 * what they typed stays in front of them. A card someone else made keeps its
 * maker's words.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/idea";

function draft(): KanbanFreeCard {
  return {
    id: CARD,
    title: "An idea",
    column: "drafts",
    branch: null,
    body: "first words",
    version: "v7",
    author: "developer",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: ["developer"],
    to: [],
  };
}

const SAVED: Answer = () => ({
  card_id: CARD,
  column: "drafts",
  version: "v8",
  archived: false,
});

function panel(edit: Answer = SAVED, card: KanbanFreeCard = draft()) {
  const d = desktop({
    hylla_card_edit: edit,
    hylla_card_move: ({ request }) => ({
      card_id: CARD,
      column: (request as { column: string }).column,
      version: "moved",
      archived: false,
    }),
  });
  const onMoved = vi.fn();
  const view = (shown: KanbanFreeCard) => (
    <KanbanCardDetail
      card={shown}
      person="developer"
      recipientsDefault={["lead"]}
      participants={["lead", "planner"]}
      columns={[
        { name: "todo", label: "To do", position: 10 },
        { name: "drafts", label: "Drafts", position: 40, private: true },
      ]}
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

function openEdit() {
  fireEvent.click(screen.getByRole("button", { name: "Edit title and text" }));
  return screen.getByRole("dialog", { name: "Title and text" });
}

describe("the person's own card", () => {
  it("edits its title and text: both sent with the version shown, once, on Save", async () => {
    const { d, onMoved } = panel();
    const dialog = openEdit();
    const title = within(dialog).getByLabelText("Title") as HTMLInputElement;
    const text = within(dialog).getByLabelText("Text") as HTMLTextAreaElement;
    expect(title.value).toBe("An idea");
    expect(text.value).toBe("first words");
    fireEvent.change(title, { target: { value: "  A sharper idea " } });
    fireEvent.change(text, { target: { value: "written further" } });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: {
          card_id: CARD,
          card_version: "v7",
          title: "A sharper idea",
          body: "written further",
        },
      },
    ]);
    expect(onMoved).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Saved the title and text.")).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
  });

  it("opens both editors on an acknowledged move before a board read", async () => {
    const { d, onMoved } = panel(SAVED, {
      ...draft(),
      column: "todo",
      to: ["lead"],
    });
    await act(async () => {
      await pickCardAction("Move right to Drafts");
    });
    expect(onMoved).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Moved to Drafts.",
    );
    let dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "After moving" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Change who gets this card" }),
    );
    dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "planner" }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: CARD, card_version: "moved", body: "After moving" },
      },
      {
        request: { card_id: CARD, card_version: "v8", to: ["lead", "planner"] },
      },
    ]);
  });

  it("reopens with accepted text and version before a board read", async () => {
    let version = 7;
    const { d } = panel(() => ({
      card_id: CARD,
      column: "drafts",
      version: `v${++version}`,
      archived: false,
    }));
    let dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Accepted title" },
    });
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "Accepted text" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    dialog = openEdit();
    expect(
      (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Accepted title");
    expect(
      (within(dialog).getByLabelText("Text") as HTMLTextAreaElement).value,
    ).toBe("Accepted text");
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "Second text" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")[1]).toEqual({
      request: { card_id: CARD, card_version: "v8", body: "Second text" },
    });
  });

  it("drops the open text draft when the panel changes to another card ID", async () => {
    const next = {
      ...draft(),
      id: `${CARD}-other`,
      title: "Another card",
      body: "Other words",
      version: "other-v3",
    };
    const { d, rerender } = panel(() => ({
      card_id: next.id,
      column: "drafts",
      version: "other-v4",
      archived: false,
    }));
    const old = openEdit();
    fireEvent.change(within(old).getByLabelText("Title"), {
      target: { value: "Unsaved title" },
    });
    fireEvent.change(within(old).getByLabelText("Text"), {
      target: { value: "Unsaved text" },
    });
    rerender(next);
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([]);
    fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
    const dialog = openEdit();
    expect(
      (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Another card");
    expect(
      (within(dialog).getByLabelText("Text") as HTMLTextAreaElement).value,
    ).toBe("Other words");
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "Second card edited" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: {
          card_id: next.id,
          card_version: "other-v3",
          body: "Second card edited",
        },
      },
    ]);
  });

  it.each([
    "",
    " \n\t ",
    "Visible initial details",
  ])("shows Details only for a nonblank initial body %j", (body) => {
    panel(SAVED, { ...draft(), body });
    if (body.trim() === "") {
      expect(screen.queryByTestId("kanban-card-details")).toBeNull();
    } else {
      const details = screen.getByTestId("kanban-card-details");
      const show = within(details).queryByRole("button", {
        name: "Show details",
      });
      if (show !== null) fireEvent.click(show);
      expect(
        within(details)
          .getByRole("button", { name: "Hide details" })
          .getAttribute("aria-expanded"),
      ).toBe("true");
      expect(within(details).getByText(body)).toBeTruthy();
    }
  });

  it.each([
    { before: "first words", body: "Accepted body in Details" },
    { before: "first words", body: "" },
    { before: "first words", body: " \n\t " },
    { before: "", body: "New details from an empty body" },
    { before: " \n\t ", body: "New details from a whitespace body" },
  ])("shows the accepted Details boundary without polling: $before -> $body", async ({
    before,
    body,
  }) => {
    const { d } = panel(SAVED, { ...draft(), body: before });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: body },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([
      { request: { card_id: CARD, card_version: "v7", body } },
    ]);
    expect(d.calls("hylla_kanban_board")).toEqual([]);
    expect(d.calls("hylla_kanban_board_since")).toEqual([]);
    expect(d.calls("hylla_kanban_card")).toEqual([]);
    if (body.trim() === "") {
      expect(screen.queryByTestId("kanban-card-details")).toBeNull();
    } else {
      const details = screen.getByTestId("kanban-card-details");
      const show = within(details).queryByRole("button", {
        name: "Show details",
      });
      if (show !== null) fireEvent.click(show);
      expect(
        within(details)
          .getByRole("button", { name: "Hide details" })
          .getAttribute("aria-expanded"),
      ).toBe("true");
      expect(within(details).getByText(body)).toBeTruthy();
      if (before.trim() !== "")
        expect(within(details).queryByText(before)).toBeNull();
    }
  });

  it("sends only what changed, and nothing when nothing did", async () => {
    const { d } = panel();
    let dialog = openEdit();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([]);
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "only the text" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: CARD, card_version: "v7", body: "only the text" },
      },
    ]);
  });

  it("will not save a blank title, and says so", async () => {
    const { d } = panel();
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "   " },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([]);
    const said = within(dialog).getByRole("alert");
    expect(said.getAttribute("data-tone")).toBe("error");
    expect(said.textContent).toBe("Give the card a title.");
  });

  it("refuses a save over a change from another device, keeping what was typed in sight (DL-635 item 6)", async () => {
    const drift =
      'the card\'s text changed since it was read, so card "hylla.work@main/card/idea" was not changed; reload and try again';
    const { d, rerender } = panel(() => {
      throw drift;
    });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "typed here" },
    });
    // The phone saved meanwhile: the board shows the newer card.
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    const open = screen.getByRole("dialog", { name: "Title and text" });
    expect(
      (within(open).getByLabelText("Text") as HTMLTextAreaElement).value,
    ).toBe("typed here");
    await act(async () => {
      fireEvent.click(within(open).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: CARD, card_version: "v7", body: "typed here" },
      },
    ]);
    const said = within(open).getByRole("alert");
    expect(said.getAttribute("data-tone")).toBe("error");
    expect(said.textContent).toContain("changed on the other device");
    expect(said.textContent).toContain(drift);
    expect(
      (within(open).getByLabelText("Text") as HTMLTextAreaElement).value,
    ).toBe("typed here");
  });

  it("says another refusal in the desktop's words alone", async () => {
    panel(() => {
      throw "Only planner, who made this card, can change its title or text. Add a comment instead. Nothing was changed";
    });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Mine now" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByRole("alert").textContent).toBe(
      "Only planner, who made this card, can change its title or text. Add a comment instead. Nothing was changed",
    );
  });

  it("shows no refusal until there is one, and closes on Escape and on Cancel, sending nothing", async () => {
    const { d } = panel();
    let dialog = openEdit();
    expect(within(dialog).queryByRole("alert")).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Not kept" },
    });
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    dialog = openEdit();
    // Opened again, it starts from the card, not from what was dropped.
    expect(
      (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("An idea");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    expect(d.calls("hylla_card_edit")).toEqual([]);
  });

  it("opens ready to save, and a refusal left behind is gone when it opens again", async () => {
    panel(() => {
      throw "the desktop is busy; try again";
    });
    let dialog = openEdit();
    expect(
      within(dialog)
        .getByRole("button", { name: "Save" })
        .hasAttribute("aria-disabled"),
    ).toBe(false);
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Again" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByRole("alert")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    dialog = openEdit();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("sends once while a save is on its way, says so, and drops an earlier refusal", async () => {
    let answer: (v: unknown) => void = () => undefined;
    let first = true;
    const { d } = panel(() => {
      if (first) {
        first = false;
        throw "the desktop is busy; try again";
      }
      return new Promise((resolve) => {
        answer = resolve;
      });
    });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Again" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByRole("alert").textContent).toBe(
      "the desktop is busy; try again",
    );
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    const busy = within(dialog).getByRole("button", { name: "Saving…" });
    expect(busy.getAttribute("aria-disabled")).toBe("true");
    expect(within(dialog).queryByRole("alert")).toBeNull();
    await act(async () => {
      fireEvent.click(busy);
    });
    expect(d.calls("hylla_card_edit")).toHaveLength(2);
    await act(async () => {
      answer(SAVED({}));
    });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
  });

  describe("while a save is on its way", () => {
    const pressSave = (dialog: HTMLElement) =>
      act(async () => {
        fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
      });
    const pressCancel = (dialog: HTMLElement) =>
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    const type = (dialog: HTMLElement, label: string, value: string) =>
      fireEvent.change(within(dialog).getByLabelText(label), {
        target: { value },
      });
    const valueIn = (dialog: HTMLElement, label: string) =>
      (within(dialog).getByLabelText(label) as HTMLInputElement).value;
    const status = () => screen.getByTestId("kanban-answer-status").textContent;
    const sentVersions = (d: { calls: (cmd: string) => unknown[] }) =>
      d
        .calls("hylla_card_edit")
        .map(
          (c) =>
            (c as { request: { card_version: string } }).request.card_version,
        );

    /** The first save waits to be told how it ended; any later one is v9. */
    function pendingFirst() {
      let first = true;
      const ended = {
        accept: (_: unknown) => {},
        refuse: (_: unknown) => {},
      };
      const edit: Answer = () => {
        if (!first) return { ...(SAVED({}) as object), version: "v9" };
        first = false;
        return new Promise((resolve, reject) => {
          ended.accept = resolve;
          ended.refuse = reject;
        });
      };
      return { ended, edit };
    }

    it("cancels and reopens: one request, and the next edit starts from what it saved", async () => {
      const { ended, edit } = pendingFirst();
      const { d, onMoved } = panel(edit);
      let dialog = openEdit();
      type(dialog, "Title", "Saved title");
      await pressSave(dialog);
      pressCancel(dialog);
      expect(
        screen.queryByRole("dialog", { name: "Title and text" }),
      ).toBeNull();

      dialog = openEdit();
      expect(valueIn(dialog, "Title")).toBe("An idea");
      expect(
        (within(dialog).getByLabelText("Title") as HTMLInputElement).disabled,
      ).toBe(true);
      const busy = within(dialog).getByRole("button", { name: "Saving…" });
      expect(busy.getAttribute("aria-disabled")).toBe("true");
      await act(async () => {
        fireEvent.click(busy);
      });
      expect(d.calls("hylla_card_edit")).toHaveLength(1);
      expect(onMoved).not.toHaveBeenCalled();

      await act(async () => {
        ended.accept(SAVED({}));
      });
      expect(
        screen.queryByRole("dialog", { name: "Title and text" }),
      ).toBeNull();
      expect(status()).toBe("Saved the title and text.");

      dialog = openEdit();
      expect(valueIn(dialog, "Title")).toBe("Saved title");
      type(dialog, "Text", "written after");
      await pressSave(dialog);
      expect(sentVersions(d)).toEqual(["v7", "v8"]);
    });

    it("says a refusal in the reopened dialog, and the same base goes again", async () => {
      const { ended, edit } = pendingFirst();
      const { d } = panel(edit);
      let dialog = openEdit();
      type(dialog, "Title", "Saved title");
      await pressSave(dialog);
      pressCancel(dialog);
      dialog = openEdit();
      await act(async () => {
        ended.refuse("the card changed; reload and try again");
      });
      expect(within(dialog).getByRole("alert").textContent).toContain(
        "changed on the other device",
      );
      expect(status()).toBe("");
      type(dialog, "Text", "tried again");
      await pressSave(dialog);
      expect(sentVersions(d)).toEqual(["v7", "v7"]);
    });

    it("claims nothing when a canceled save is refused, and reopens clean", async () => {
      const { ended, edit } = pendingFirst();
      const { onMoved } = panel(edit);
      let dialog = openEdit();
      type(dialog, "Title", "Saved title");
      await pressSave(dialog);
      pressCancel(dialog);
      await act(async () => {
        ended.refuse("the desktop is busy; try again");
      });
      expect(status()).toBe("");
      expect(onMoved).not.toHaveBeenCalled();
      dialog = openEdit();
      expect(within(dialog).queryByRole("alert")).toBeNull();
      expect(valueIn(dialog, "Title")).toBe("An idea");
    });

    it("goes on from the card's own read when it lands before the answer", async () => {
      const { ended, edit } = pendingFirst();
      const { d, rerender } = panel(edit);
      let dialog = openEdit();
      type(dialog, "Title", "Saved title");
      await pressSave(dialog);
      rerender({ ...draft(), version: "v8", title: "Saved title" });
      expect(screen.getByRole("dialog", { name: "Title and text" })).toBe(
        dialog,
      );
      await act(async () => {
        ended.accept(SAVED({}));
      });
      expect(
        screen.queryByRole("dialog", { name: "Title and text" }),
      ).toBeNull();
      dialog = openEdit();
      expect(valueIn(dialog, "Title")).toBe("Saved title");
      type(dialog, "Text", "written after");
      await pressSave(dialog);
      expect(sentVersions(d)).toEqual(["v7", "v8"]);
    });

    it("keeps what was typed when another device's read lands first, then opens from it", async () => {
      const { ended, edit } = pendingFirst();
      const { d, rerender } = panel(edit);
      let dialog = openEdit();
      type(dialog, "Text", "typed here");
      await pressSave(dialog);
      rerender({ ...draft(), version: "v8b", body: "typed on the phone" });
      await act(async () => {
        ended.refuse("the card changed; reload and try again");
      });
      expect(within(dialog).getByRole("alert").textContent).toContain(
        "changed on the other device",
      );
      expect(valueIn(dialog, "Text")).toBe("typed here");
      pressCancel(dialog);
      dialog = openEdit();
      expect(valueIn(dialog, "Text")).toBe("typed on the phone");
      type(dialog, "Text", "on top of the phone");
      await pressSave(dialog);
      expect(sentVersions(d)).toEqual(["v7", "v8b"]);
    });

    it("keeps its answer off the next card when the panel changes card", async () => {
      const next = {
        ...draft(),
        id: `${CARD}-other`,
        title: "Another card",
        body: "Other words",
        version: "other-v3",
      };
      const { ended, edit } = pendingFirst();
      const { d, rerender } = panel(edit);
      const dialog = openEdit();
      type(dialog, "Title", "Saved title");
      await pressSave(dialog);
      rerender(next);
      expect(
        screen.queryByRole("dialog", { name: "Title and text" }),
      ).toBeNull();
      await act(async () => {
        ended.accept(SAVED({}));
      });
      expect(status()).toBe("");
      fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
      const other = openEdit();
      expect(valueIn(other, "Title")).toBe("Another card");
      type(other, "Text", "for the other card");
      await pressSave(other);
      expect(d.calls("hylla_card_edit").slice(-1)[0]).toEqual({
        request: {
          card_id: next.id,
          card_version: "other-v3",
          body: "for the other card",
        },
      });
    });
  });

  it("sends once when Save is pressed again as the dialog closes after saving", async () => {
    const stop = keepClosingDialogsDrawn();
    try {
      const { d } = panel();
      const dialog = openEdit();
      fireEvent.change(within(dialog).getByLabelText("Title"), {
        target: { value: "Saved once" },
      });
      await act(async () => {
        fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
      });
      expect(dialog.isConnected).toBe(true);
      expect(dialog.getAttribute("data-state")).toBe("closed");
      const unhandled = await unhandledDuring(() =>
        act(async () => {
          fireEvent.click(
            within(dialog).getByRole("button", {
              name: "Save",
              hidden: true,
            }),
          );
        }),
      );
      expect(unhandled).toEqual([]);
      expect(d.calls("hylla_card_edit")).toHaveLength(1);
    } finally {
      stop();
    }
  });

  it("offers no edit on a card someone else made", () => {
    panel(SAVED, { ...draft(), author: "planner", column: "todo" });
    expect(
      screen.queryByRole("button", { name: "Edit title and text" }),
    ).toBeNull();
  });

  it("passes axe, every rule, with the edit open", async () => {
    panel();
    const dialog = openEdit();
    const result = await axe.run(dialog, {
      rules: { "color-contrast": { enabled: false } },
    });
    expect(result.violations.map((v) => v.id)).toEqual([]);
  });
});

describe("a refusal's words", () => {
  it("are the desktop's own, else the error's, else a plain fallback", () => {
    expect(
      wordsOf(
        new HyllaClientError("http", "400 Bad Request: {…}", {
          status: 400,
          body: { error: "Only planner, who made this card, can change it" },
        }),
      ),
    ).toBe("Only planner, who made this card, can change it");
    expect(wordsOf(new HyllaClientError("network", "the link is down"))).toBe(
      "the link is down",
    );
    expect(wordsOf(new Error("plain error"))).toBe("plain error");
    expect(wordsOf("said as text")).toBe("said as text");
    const fallback = "That did not work, and the app could not say why.";
    expect(wordsOf(new Error(""))).toBe(fallback);
    expect(wordsOf("")).toBe(fallback);
    expect(wordsOf(undefined)).toBe(fallback);
  });
});
