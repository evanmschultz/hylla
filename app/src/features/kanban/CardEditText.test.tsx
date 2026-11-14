// @vitest-environment jsdom

import {
  forgetDeviceDrafts,
  installedDeviceDrafts,
  reopenDeviceDrafts,
} from "@/lib/fieldDraft";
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

let view: ReturnType<typeof stubDraftStorage>;
beforeEach(() => {
  view = stubDraftStorage();
});
afterEach(() => {
  cleanup();
  clearMocks();
  reopenDeviceDrafts();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/idea";

const KEPT_WORDS = "Your unsaved changes from before are shown.";
const CHANGED_WORDS =
  "This card changed since you typed this. Saving puts your text in place of the new one.";
const STALE_WORDS =
  "This card changed on the other device, so your words were not saved. They are kept on this device.";

/** What the recovery store holds on disk for this card's edit. */
function kept(): Record<string, unknown> | undefined {
  return view.recovery.body(`card-edit/${encodeURIComponent(CARD)}`);
}

/** Once every write and delete the page made has reached the store. */
async function flushed(): Promise<void> {
  await act(async () => {
    await installedDeviceDrafts()?.flush();
  });
}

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

  it("refuses a save over a change from another device, keeping what was typed in sight and on the device (DL-635 item 6)", async () => {
    const drift =
      'the card\'s text changed since it was read, so card "hylla.work@main/card/idea" was not changed; reload and try again';
    let refuse = true;
    const { d, rerender } = panel((request) => {
      if (refuse) throw drift;
      return SAVED(request);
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
    expect(said.textContent).toBe(`${STALE_WORDS} ${drift}`);
    expect(said.textContent).not.toContain("copy them");
    expect(
      (within(open).getByLabelText("Text") as HTMLTextAreaElement).value,
    ).toBe("typed here");
    await flushed();
    expect(kept()?.body).toBe("typed here");
    // Told now, the person may put their text over the newer card.
    expect(within(open).getByText(CHANGED_WORDS)).toBeTruthy();
    refuse = false;
    await act(async () => {
      fireEvent.click(within(open).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")[1]).toEqual({
      request: { card_id: CARD, card_version: "v8", body: "typed here" },
    });
    await flushed();
    expect(kept()).toBeUndefined();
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
      target: { value: "Kept on Escape" },
    });
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    dialog = openEdit();
    // Escape may be an accident: opened again, it shows what was typed.
    expect(
      (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Kept on Escape");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    // Cancel throws it away: opened again, it starts from the card.
    dialog = openEdit();
    expect(
      (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("An idea");
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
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

  it("reopens with accepted text and version before a board read", async () => {
    let version = 7;
    const { d } = panel(() => ({
      card_id: CARD,
      column: "drafts",
      version: `v${++version}`,
      archived: false,
    }));
    let dialog = openEdit();
    type(dialog, "Accepted title", "Accepted text");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["Accepted title", "Accepted text"]);
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "Second text" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")[1]).toEqual({
      request: { card_id: CARD, card_version: "v8", body: "Second text" },
    });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
  });

  it("does not say the card changed when a board read brings the person's own save", async () => {
    // As the desktop does: a save on any version but the newest is refused.
    let version = 7;
    const { d, rerender } = panel(({ request }) => {
      if ((request as { card_version: string }).card_version !== `v${version}`)
        throw "the card changed since it was read; reload and try again";
      return {
        card_id: CARD,
        column: "drafts",
        version: `v${++version}`,
        archived: false,
      };
    });
    let dialog = openEdit();
    type(dialog, "An idea", "Saved once");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    dialog = openEdit();
    type(dialog, "An idea", "Saved twice");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    // The board's read of the first save lands after the second.
    rerender({ ...draft(), version: "v8", body: "Saved once" });
    expect(screen.queryByText(CHANGED_WORDS)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "v7", body: "Saved once" },
      { card_id: CARD, card_version: "v8", body: "Saved twice" },
    ]);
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
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "moved", body: "After moving" },
      { card_id: CARD, card_version: "v8", to: ["lead", "planner"] },
    ]);
  });

  it("shows the saved title and text in the header and Details with no board read", async () => {
    const { d } = panel();
    const dialog = openEdit();
    type(dialog, "A saved title", "Saved details");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_kanban_board")).toEqual([]);
    expect(d.calls("hylla_kanban_card")).toEqual([]);
    expect(screen.getByTestId("kanban-card-head-toggle").textContent).toBe(
      "A saved title",
    );
    const details = screen.getByTestId("kanban-card-details");
    expect(details.textContent).toContain("Saved details");
    expect(details.textContent).not.toContain("first words");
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

/** Types into the open dialog's two boxes. */
function type(dialog: HTMLElement, title: string, text: string): void {
  fireEvent.change(within(dialog).getByLabelText("Title"), {
    target: { value: title },
  });
  fireEvent.change(within(dialog).getByLabelText("Text"), {
    target: { value: text },
  });
}

function shown(dialog: HTMLElement): [string, string] {
  return [
    (within(dialog).getByLabelText("Title") as HTMLInputElement).value,
    (within(dialog).getByLabelText("Text") as HTMLTextAreaElement).value,
  ];
}

describe("what is typed is kept on this device until it is saved or thrown away", () => {
  it("keeps it through Escape, the close button, and the card closing, and says so when it opens again", async () => {
    const { d } = panel();
    let dialog = openEdit();
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
    type(dialog, "A kept title", "kept words");
    fireEvent.keyDown(dialog, { key: "Escape" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["A kept title", "kept words"]);
    expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
    // The close button, as a press outside, closes through the dialog itself.
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    // On disk, so a reload or the app closing keeps it too.
    await flushed();
    expect(kept()).toEqual({
      title: "A kept title",
      body: "kept words",
      begun: JSON.stringify({
        version: "v7",
        title: "An idea",
        body: "first words",
      }),
    });
    // The card closes, or another is opened: a new panel reads it back.
    cleanup();
    panel();
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["A kept title", "kept words"]);
    expect(d.calls("hylla_card_edit")).toEqual([]);
  });

  it("keeps each card's apart", () => {
    panel();
    type(openEdit(), "For this card", "first words");
    cleanup();
    panel(SAVED, { ...draft(), id: `${CARD}-2`, title: "Another" });
    expect(shown(openEdit())).toEqual(["Another", "first words"]);
  });

  it("throws it away on Discard them, showing the card's text", async () => {
    panel();
    let dialog = openEdit();
    type(dialog, "Thrown away", "soon gone");
    fireEvent.keyDown(dialog, { key: "Escape" });
    dialog = openEdit();
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Discard them" }),
    );
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
    await flushed();
    expect(kept()).toBeUndefined();
  });

  it("deletes it once saved, and keeps nothing that matches the card", async () => {
    const { rerender } = panel();
    let dialog = openEdit();
    type(dialog, "An idea", "saved words");
    await flushed();
    expect(kept()).toBeDefined();
    // Typed back to the card's own words: nothing to keep.
    type(dialog, "An idea", "first words");
    await flushed();
    expect(kept()).toBeUndefined();
    type(dialog, "An idea", "saved words");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await flushed();
    expect(kept()).toBeUndefined();
    rerender({ ...draft(), version: "v8", body: "saved words" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "saved words"]);
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
  });

  it("over a card changed since, says so before any save, shows the card now, and saves over it only then", async () => {
    const { d, rerender } = panel();
    let dialog = openEdit();
    type(dialog, "An idea", "typed here");
    fireEvent.keyDown(dialog, { key: "Escape" });
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "typed here"]);
    expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
    expect(within(dialog).getByText(CHANGED_WORDS)).toBeTruthy();
    const now = within(dialog).getByText("Show the card now");
    fireEvent.click(now);
    expect(within(dialog).getByText("typed on the phone")).toBeTruthy();
    const result = await axe.run(dialog, {
      rules: { "color-contrast": { enabled: false } },
    });
    expect(result.violations.map((v) => v.id)).toEqual([]);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: CARD, card_version: "v8", body: "typed here" },
      },
    ]);
    await flushed();
    expect(kept()).toBeUndefined();
  });

  // The words go over the newer card; a field the person never changed is
  // not theirs to put back over what someone else wrote.
  it("over a card changed since, sends only the field the person changed", async () => {
    const { d, rerender } = panel();
    let dialog = openEdit();
    type(dialog, "A new title", draft().body);
    fireEvent.keyDown(dialog, { key: "Escape" });
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    dialog = openEdit();
    expect(within(dialog).getByText(CHANGED_WORDS)).toBeTruthy();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: CARD, card_version: "v8", title: "A new title" },
      },
    ]);
  });

  // The save was refused before the board showed the newer card: the notice
  // comes as that card arrives, and the next Save is the one that goes over.
  it("refused before the newer card arrives, says so as it arrives and saves over it on the next Save", async () => {
    const drift =
      'the card\'s text changed since it was read, so card "hylla.work@main/card/idea" was not changed; reload and try again';
    let refuse = true;
    const { d, rerender } = panel((request) => {
      if (refuse) throw drift;
      return SAVED(request);
    });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "typed here" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).queryByText(CHANGED_WORDS)).toBeNull();
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    expect(within(dialog).getByText(CHANGED_WORDS)).toBeTruthy();
    refuse = false;
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "v7", body: "typed here" },
      { card_id: CARD, card_version: "v8", body: "typed here" },
    ]);
  });

  // Told of one newer card, the person is not thereby told of the next: a
  // save goes over only the version whose notice they were shown.
  it("told of a newer card, is refused again when a still newer one arrives, and told of that one", async () => {
    const drift =
      'the card\'s text changed since it was read, so card "hylla.work@main/card/idea" was not changed; reload and try again';
    let refuse = true;
    const { d, rerender } = panel((request) => {
      if (refuse) throw drift;
      return SAVED(request);
    });
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "typed here" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    expect(within(dialog).getByText(CHANGED_WORDS)).toBeTruthy();
    rerender({ ...draft(), version: "v9", body: "typed on the tablet" });
    expect(within(dialog).queryByText(CHANGED_WORDS)).toBeNull();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByText(CHANGED_WORDS)).toBeTruthy();
    refuse = false;
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit").map((c) => c.request)).toEqual([
      { card_id: CARD, card_version: "v7", body: "typed here" },
      { card_id: CARD, card_version: "v7", body: "typed here" },
      { card_id: CARD, card_version: "v9", body: "typed here" },
    ]);
  });

  it("deletes it when the card's text already matches it", async () => {
    const { rerender } = panel();
    let dialog = openEdit();
    type(dialog, "An idea", "same on both");
    fireEvent.keyDown(dialog, { key: "Escape" });
    rerender({ ...draft(), version: "v8", body: "same on both" });
    dialog = openEdit();
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
    expect(within(dialog).queryByText(CHANGED_WORDS)).toBeNull();
    await flushed();
    expect(kept()).toBeUndefined();
  });

  it("is deleted with every other draft when the phone signs out", async () => {
    panel();
    const dialog = openEdit();
    type(dialog, "Signed out", "gone with it");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await flushed();
    expect(kept()).toBeDefined();
    await act(async () => {
      await forgetDeviceDrafts();
    });
    expect(kept()).toBeUndefined();
    reopenDeviceDrafts();
    expect(shown(openEdit())).toEqual(["An idea", "first words"]);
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
