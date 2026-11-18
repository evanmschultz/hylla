// @vitest-environment jsdom

import { installDeviceDrafts, installedDeviceDrafts } from "@/lib/fieldDraft";
import type { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { asidesOf } from "@/lib/setAside";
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
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type KeptEdit, keepCardEdit, readCardEdit } from "./cardEditDraft";
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { keptBefore, SHUT } from "./shutStore.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A card's title-and-text edit kept from an earlier run, while this device's
 * drafts are shut as the dialog opens: the dialog cannot show it, so no
 * button pressed then deletes it, and words typed then never go over it
 * unless it is set aside first, where the card lists it.
 */

const CARD = "hylla.work@main/card/idea";
const BOX = `card-edit/${encodeURIComponent(CARD)}`;
const BEGUN = { version: "v7", title: "An idea", body: "first words" };
const OLDER: KeptEdit = {
  title: "Older words",
  body: "from an earlier session",
  begun: BEGUN,
};
const OLDER_BODY = {
  title: OLDER.title,
  body: OLDER.body,
  begun: JSON.stringify(BEGUN),
};
const OLDER_TEXT = "Older words\n\nfrom an earlier session";

const KEPT_WORDS = "Your unsaved changes from before are shown.";
const ASIDE_LINE =
  "Text kept from before, set aside when you typed here while your drafts were still opening.";

beforeEach(() => {
  vi.spyOn(toast, "error").mockImplementation(() => "");
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  clearMocks();
  // Nothing held in one test is left in memory for the next.
  endPairing();
  installedDeviceDrafts()?.reopen();
  installDeviceDrafts(null);
  vi.restoreAllMocks();
});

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

function panel() {
  const d = desktop({ hylla_card_edit: SAVED });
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
      onMoved={vi.fn()}
    />
  );
  const rendered = render(view(draft()));
  fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
  return {
    d,
    rerender: (next: KanbanFreeCard) => rendered.rerender(view(next)),
  };
}

function openEdit(): HTMLElement {
  fireEvent.click(screen.getByRole("button", { name: "Edit title and text" }));
  return screen.getByRole("dialog", { name: "Title and text" });
}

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

async function press(dialog: HTMLElement, name: string): Promise<void> {
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name }));
  });
}

async function flushed(): Promise<void> {
  await act(async () => {
    await installedDeviceDrafts()?.flush();
  });
}

const keeping = () => keptBefore(() => keepCardEdit(CARD, OLDER));

/** The edit from before is still in its box, and shown as kept. */
async function stillKept(store: MemoryRecoveryStore): Promise<void> {
  await flushed();
  expect(store.body(BOX)).toEqual(OLDER_BODY);
  expect(readCardEdit(CARD)).toEqual(OLDER);
  expect(asidesOf(installedDeviceDrafts(), CARD)).toEqual([]);
  const dialog = openEdit();
  expect(shown(dialog)).toEqual([OLDER.title, OLDER.body]);
  expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
}

for (const [state, shut] of SHUT) {
  describe(`an edit kept from before, the drafts ${state} as the dialog opens`, () => {
    it("Cancel with nothing typed leaves it kept", async () => {
      const store = await keeping();
      const open = await shut(store);
      panel();
      const dialog = openEdit();
      expect(shown(dialog)).toEqual(["An idea", "first words"]);
      await press(dialog, "Cancel");
      await open();
      await stillKept(store);
    });

    it("Save with nothing changed leaves it kept", async () => {
      const store = await keeping();
      const open = await shut(store);
      const { d } = panel();
      await press(openEdit(), "Save");
      expect(d.calls("hylla_card_edit")).toHaveLength(0);
      await open();
      await stillKept(store);
    });

    it("Discard of words held on this page leaves it kept", async () => {
      const store = await keeping();
      const open = await shut(store);
      panel();
      let dialog = openEdit();
      type(dialog, "Typed here", "held on this page");
      fireEvent.keyDown(dialog, { key: "Escape" });
      dialog = openEdit();
      expect(shown(dialog)).toEqual(["Typed here", "held on this page"]);
      await press(dialog, "Discard them");
      expect(shown(dialog)).toEqual(["An idea", "first words"]);
      await press(dialog, "Cancel");
      await open();
      await stillKept(store);
    });

    it("words typed back to the card's leave it kept, and shown once the drafts open", async () => {
      const store = await keeping();
      const open = await shut(store);
      panel();
      const dialog = openEdit();
      type(dialog, "Something else", "for a moment");
      type(dialog, "An idea", "first words");
      await open();
      await waitFor(() =>
        expect(shown(dialog)).toEqual([OLDER.title, OLDER.body]),
      );
      expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
      fireEvent.keyDown(dialog, { key: "Escape" });
      await stillKept(store);
    });

    it("a successful Save sends the new words and leaves it kept, offered as changed since", async () => {
      const store = await keeping();
      const open = await shut(store);
      const { d, rerender } = panel();
      const dialog = openEdit();
      type(dialog, "Saved title", "saved words");
      await press(dialog, "Save");
      await waitFor(() => expect(d.calls("hylla_card_edit")).toHaveLength(1));
      expect(
        screen.queryByRole("dialog", { name: "Title and text" }),
      ).toBeNull();
      rerender({
        ...draft(),
        version: "v8",
        title: "Saved title",
        body: "saved words",
      });
      await open();
      await stillKept(store);
      expect(
        screen.getByText(
          "This card changed since you typed this. Saving puts your text in place of the new one.",
        ),
      ).toBeTruthy();
    });

    it("words typed meanwhile set it aside, listed on the card, then are kept", async () => {
      const store = await keeping();
      const open = await shut(store);
      panel();
      const dialog = openEdit();
      type(dialog, "Typed while shut", "the newest words");
      await open();
      await flushed();
      expect(store.body(BOX)).toEqual({
        title: "Typed while shut",
        body: "the newest words",
        begun: JSON.stringify(BEGUN),
      });
      const asides = asidesOf(installedDeviceDrafts(), CARD) ?? [];
      expect(asides.map((a) => [a.text, a.from])).toEqual([
        [OLDER_TEXT, "kept-before-typing"],
      ]);
      // On disk, not in this page alone.
      expect(
        [...store.records.keys()].filter((k) => k.startsWith("aside/")),
      ).toHaveLength(1);
      expect(shown(dialog)).toEqual(["Typed while shut", "the newest words"]);
      fireEvent.keyDown(dialog, { key: "Escape" });
      await waitFor(() => expect(screen.getByText(ASIDE_LINE)).toBeTruthy());
      expect(
        screen
          .getAllByRole("textbox")
          .some((t) => (t as HTMLTextAreaElement).value === OLDER_TEXT),
      ).toBe(true);
    });
  });
}

describe("words typed while shut, the edit from before on its way aside", () => {
  const asideWrites = (key: string) => key.startsWith("aside/");

  it("Cancel meanwhile deletes only once it is on disk", async () => {
    const store = await keeping();
    store.holdIf = asideWrites;
    const open = await SHUT[0][1](store);
    panel();
    const dialog = openEdit();
    type(dialog, "Typed while shut", "then thrown away");
    await open();
    expect(store.heldCount).toBe(1);
    await press(dialog, "Cancel");
    expect(store.body(BOX)).toEqual(OLDER_BODY);
    await act(async () => store.answerHeld());
    await flushed();
    expect(store.body(BOX)).toBeUndefined();
    expect(
      (asidesOf(installedDeviceDrafts(), CARD) ?? []).map((a) => a.text),
    ).toEqual([OLDER_TEXT]);
  });

  it("a failed aside writes nothing over it, and the words stay held", async () => {
    const store = await keeping();
    store.holdIf = asideWrites;
    const open = await SHUT[0][1](store);
    panel();
    const dialog = openEdit();
    type(dialog, "Typed while shut", "not over it");
    await open();
    await act(async () => store.answerHeld(new Error("disk full")));
    await flushed();
    expect(store.body(BOX)).toEqual(OLDER_BODY);
    expect(asidesOf(installedDeviceDrafts(), CARD)).toEqual([]);
    expect(readCardEdit(CARD)).toEqual({
      title: "Typed while shut",
      body: "not over it",
      begun: BEGUN,
    });
    // Typing on tries again.
    store.holdIf = null;
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "not over it, still" },
    });
    await flushed();
    await flushed();
    expect(store.body(BOX)).toEqual({
      title: "Typed while shut",
      body: "not over it, still",
      begun: JSON.stringify(BEGUN),
    });
    expect(
      (asidesOf(installedDeviceDrafts(), CARD) ?? []).map((a) => a.text),
    ).toEqual([OLDER_TEXT]);
  });
});

describe("an edit kept from before, the drafts open", () => {
  it("Discard them, pressed on it shown, deletes it", async () => {
    const store = await keeping();
    const open = await SHUT[0][1](store);
    await open();
    panel();
    const dialog = openEdit();
    expect(shown(dialog)).toEqual([OLDER.title, OLDER.body]);
    await press(dialog, "Discard them");
    await flushed();
    expect(store.body(BOX)).toBeUndefined();
    expect(readCardEdit(CARD)).toBeNull();
    expect(asidesOf(installedDeviceDrafts(), CARD)).toEqual([]);
  });

  it("shown once the drafts open on a dialog opened shut, Discard them deletes it", async () => {
    const store = await keeping();
    const open = await SHUT[0][1](store);
    panel();
    const dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    await open();
    await waitFor(() =>
      expect(shown(dialog)).toEqual([OLDER.title, OLDER.body]),
    );
    await press(dialog, "Discard them");
    await flushed();
    expect(store.body(BOX)).toBeUndefined();
  });
});
