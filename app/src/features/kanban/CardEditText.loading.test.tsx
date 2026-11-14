// @vitest-environment jsdom

import { DeviceDrafts, type StoreRecord } from "@/lib/deviceDrafts";
import {
  installDeviceDrafts,
  installedDeviceDrafts,
  NOT_OPENED_TITLE,
  reopenDeviceDrafts,
} from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readCardEdit } from "./cardEditDraft";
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
 * Words typed into a card's title and text while the recovery store is
 * still opening, or did not open, are the person's newest: they go into the
 * store once, when it can take them, whether or not the dialog or the card
 * is still open, and the dialog never says they are kept while they are not.
 */

const CARD = "hylla.work@main/card/idea";
const BOX = `card-edit/${encodeURIComponent(CARD)}`;
const BEGUN = JSON.stringify({
  version: "v7",
  title: "An idea",
  body: "first words",
});

const KEPT_WORDS = "Your unsaved changes from before are shown.";
const STALE_UNKEPT_WORDS =
  "This card changed on the other device, so your words were not saved. They are not kept on this device, only on this page.";
const STALE_KEPT_WORDS =
  "This card changed on the other device, so your words were not saved. They are kept on this device.";
const STALE_SAVING_WORDS =
  "This card changed on the other device, so your words were not saved. They are being kept on this device.";
const OLDER = {
  title: "Older words",
  body: "from an earlier session",
  begun: BEGUN,
};
const DRIFT =
  'the card\'s text changed since it was read, so card "hylla.work@main/card/idea" was not changed; reload and try again';

/** The recovery store, counting the writes of the card's box. */
class CountingStore extends MemoryRecoveryStore {
  writes = 0;
  override async recoveryWrite(record: StoreRecord) {
    if (record.key === BOX) this.writes += 1;
    return super.recoveryWrite(record);
  }
}

let toastError: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
  toastError = vi.spyOn(toast, "error").mockImplementation(() => "");
});
afterEach(() => {
  cleanup();
  clearMocks();
  // Nothing typed in one test is left in memory for the next.
  endPairing();
  reopenDeviceDrafts();
  installDeviceDrafts(null);
  vi.restoreAllMocks();
});

/**
 * The same, whose writes of the card's box wait while it is `shut`, and are
 * answered once it is released: refused when `failWith` is set by then.
 */
class GatedStore extends CountingStore {
  private gate: Promise<void> | null = null;
  private openGate = (): void => {};
  shut(): void {
    this.gate = new Promise((r) => {
      this.openGate = r;
    });
  }
  release(fail: Error | null = null): void {
    this.failWith = fail;
    this.gate = null;
    this.openGate();
  }
  override async recoveryWrite(record: StoreRecord) {
    if (record.key === BOX && this.gate !== null) await this.gate;
    return super.recoveryWrite(record);
  }
}

/** A store still opening, until `open`. */
function opening<S extends CountingStore = CountingStore>(
  store: S = new CountingStore() as S,
) {
  let answer = (): void => {};
  const answered = new Promise<void>((r) => {
    answer = r;
  });
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = async () => {
    await answered;
    return load();
  };
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  void drafts.load();
  const update = vi.spyOn(drafts, "update");
  return {
    store,
    drafts,
    /** Changes of the card's box the page made, refused ones not counted. */
    changes: () =>
      update.mock.calls.filter(
        ([key], i) => key === BOX && update.mock.results[i]?.type === "return",
      ).length,
    open: async () => {
      await act(async () => {
        answer();
        await drafts.load();
      });
      await flushed();
    },
  };
}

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

function panel(edit: Answer = SAVED) {
  const d = desktop({ hylla_card_edit: edit });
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

function openEdit() {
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

describe("words typed while the store is still opening", () => {
  it("go in once it opens, in one change of all three parts, and no more", async () => {
    const s = opening();
    panel();
    const dialog = openEdit();
    type(dialog, "Typed while opening", "words while opening");
    expect(s.changes()).toBe(0);
    await s.open();
    expect(s.changes()).toBe(1);
    expect(s.store.writes).toBe(1);
    expect(s.store.body(BOX)).toEqual({
      title: "Typed while opening",
      body: "words while opening",
      begun: BEGUN,
    });
    expect(shown(dialog)).toEqual([
      "Typed while opening",
      "words while opening",
    ]);
    await flushed();
    expect(s.changes()).toBe(1);
    expect(s.store.writes).toBe(1);
  });

  it("are kept when the dialog closes before it opens, and shown when it opens again", async () => {
    const s = opening();
    panel();
    let dialog = openEdit();
    type(dialog, "Closed early", "kept anyway");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    await s.open();
    expect(s.store.body(BOX)).toEqual({
      title: "Closed early",
      body: "kept anyway",
      begun: BEGUN,
    });
    expect(s.changes()).toBe(1);
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["Closed early", "kept anyway"]);
    expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
  });

  it("are shown from this page's memory when the dialog opens again before it opens", () => {
    opening();
    panel();
    let dialog = openEdit();
    type(dialog, "Still opening", "in memory");
    fireEvent.keyDown(dialog, { key: "Escape" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["Still opening", "in memory"]);
    expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
  });

  it("are kept when the card closes before it opens, and a new panel opens on them", async () => {
    const s = opening();
    panel();
    type(openEdit(), "Card closed", "still kept");
    cleanup();
    await s.open();
    expect(s.store.body(BOX)).toEqual({
      title: "Card closed",
      body: "still kept",
      begun: BEGUN,
    });
    expect(s.changes()).toBe(1);
    panel();
    const dialog = openEdit();
    expect(shown(dialog)).toEqual(["Card closed", "still kept"]);
    expect(within(dialog).getByText(KEPT_WORDS)).toBeTruthy();
  });

  it("then typed into again once it opened: one change per keystroke, the last words kept", async () => {
    const s = opening();
    panel();
    const dialog = openEdit();
    type(dialog, "First", "first words");
    await s.open();
    expect(s.changes()).toBe(1);
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Second" },
    });
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Third" },
    });
    expect(s.changes()).toBe(3);
    await flushed();
    expect(s.store.body(BOX)).toEqual({
      title: "Third",
      body: "first words",
      begun: BEGUN,
    });
  });

  it("are dropped on Cancel: nothing is written when it opens, and nothing is held", async () => {
    const s = opening();
    panel();
    let dialog = openEdit();
    type(dialog, "Thrown away", "never kept");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(readCardEdit(CARD)).toBeNull();
    await s.open();
    expect(s.changes()).toBe(0);
    expect(s.store.writes).toBe(0);
    expect(s.store.body(BOX)).toBeUndefined();
    expect(readCardEdit(CARD)).toBeNull();
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
  });

  it("are dropped when the pairing ends, never written into the next pairing's store", async () => {
    const s = opening();
    panel();
    const dialog = openEdit();
    type(dialog, "Signed out", "gone with it");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(readCardEdit(CARD)).not.toBeNull();
    // The sign-out, as the phone runs it; the next pairing starts before
    // the store has answered.
    act(() => endPairing());
    reopenDeviceDrafts();
    expect(readCardEdit(CARD)).toBeNull();
    await s.open();
    await flushed();
    expect(s.store.writes).toBe(0);
    expect(s.store.body(BOX)).toBeUndefined();
    expect(shown(openEdit())).toEqual(["An idea", "first words"]);
  });
});

describe("words that cannot be kept", () => {
  it("while the store never opens: said once, held on this page, and never called kept", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fail = () =>
      Promise.reject(new Error("the recovery store has not opened yet"));
    const drafts = new DeviceDrafts({
      recoveryLoad: fail,
      recoveryWrite: fail,
      recoveryDelete: fail,
      recoveryRemoveUnreadable: fail,
    });
    installDeviceDrafts(drafts);
    await drafts.load();
    const { rerender } = panel(() => {
      throw DRIFT;
    });
    let dialog = openEdit();
    type(dialog, "Not kept", "only here");
    fireEvent.change(within(dialog).getByLabelText("Text"), {
      target: { value: "only here, still" },
    });
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0][0]).toBe(NOT_OPENED_TITLE);
    fireEvent.keyDown(dialog, { key: "Escape" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["Not kept", "only here, still"]);
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    await act(async () => {
      fireEvent.click(
        within(
          screen.getByRole("dialog", { name: "Title and text" }),
        ).getByRole("button", { name: "Save" }),
      );
    });
    expect(screen.getByRole("alert").textContent).toBe(
      `${STALE_UNKEPT_WORDS} ${DRIFT}`,
    );
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("when the store refuses the write: said once, and never called kept", async () => {
    const store = new CountingStore();
    store.epoch = 1;
    store.failWith = new Error("disk full");
    installDeviceDrafts(DeviceDrafts.loaded(store, 1));
    const { rerender } = panel(() => {
      throw DRIFT;
    });
    const dialog = openEdit();
    type(dialog, "Disk full", "not on disk");
    await flushed();
    expect(installedDeviceDrafts()?.state(BOX).kind).toBe("not-kept");
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0][0]).toBe(
      "What you type here is not being kept",
    );
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByRole("alert").textContent).toBe(
      `${STALE_UNKEPT_WORDS} ${DRIFT}`,
    );
    expect(toastError).toHaveBeenCalledTimes(1);
  });
});

describe("a refused save says the words are kept only once the store answered", () => {
  /** A refused save while the card's box is still being written. */
  async function refusedWhileWriting() {
    const store = new GatedStore();
    store.epoch = 1;
    installDeviceDrafts(DeviceDrafts.loaded(store, 1));
    store.shut();
    const { rerender } = panel(() => {
      throw DRIFT;
    });
    const dialog = openEdit();
    type(dialog, "On its way", "not on disk yet");
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(installedDeviceDrafts()?.state(BOX).kind).toBe("saving");
    return { store, dialog };
  }

  it("while the write is on its way: being kept, then kept once it is answered", async () => {
    const { store, dialog } = await refusedWhileWriting();
    expect(within(dialog).getByRole("alert").textContent).toBe(
      `${STALE_SAVING_WORDS} ${DRIFT}`,
    );
    store.release();
    await flushed();
    expect(installedDeviceDrafts()?.state(BOX).kind).toBe("kept");
    expect(within(dialog).getByRole("alert").textContent).toBe(
      `${STALE_KEPT_WORDS} ${DRIFT}`,
    );
  });

  it("when the write on its way is refused: not kept, and said once", async () => {
    const { store, dialog } = await refusedWhileWriting();
    store.release(new Error("disk full"));
    await flushed();
    expect(installedDeviceDrafts()?.state(BOX).kind).toBe("not-kept");
    expect(within(dialog).getByRole("alert").textContent).toBe(
      `${STALE_UNKEPT_WORDS} ${DRIFT}`,
    );
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("once the write was answered: kept", async () => {
    const store = new CountingStore();
    store.epoch = 1;
    installDeviceDrafts(DeviceDrafts.loaded(store, 1));
    const { rerender } = panel(() => {
      throw DRIFT;
    });
    const dialog = openEdit();
    type(dialog, "On disk", "answered");
    await flushed();
    rerender({ ...draft(), version: "v8", body: "typed on the phone" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(within(dialog).getByRole("alert").textContent).toBe(
      `${STALE_KEPT_WORDS} ${DRIFT}`,
    );
  });
});

describe("held words whose write fails after the editor is gone", () => {
  it("are said once, and shown again from this page's memory, never called kept", async () => {
    const s = opening();
    panel();
    type(openEdit(), "Typed, then gone", "the write fails");
    cleanup();
    s.store.failWith = new Error("disk full");
    await s.open();
    expect(s.store.writes).toBe(1);
    expect(s.store.body(BOX)).toBeUndefined();
    expect(installedDeviceDrafts()?.state(BOX).kind).toBe("not-kept");
    const saidFull = () =>
      toastError.mock.calls.filter((call: unknown[]) => {
        const [title, options] = call as [
          unknown,
          { description?: string } | undefined,
        ];
        const description = options?.description;
        return (
          title === "What you type here is not being kept" &&
          description?.includes("disk full")
        );
      }).length;
    expect(saidFull()).toBe(1);
    // In the box's memory, which a refused write leaves as it was.
    expect(installedDeviceDrafts()?.read(BOX)).toEqual({
      title: "Typed, then gone",
      body: "the write fails",
      begun: BEGUN,
    });
    panel();
    const dialog = openEdit();
    expect(shown(dialog)).toEqual(["Typed, then gone", "the write fails"]);
    expect(dialog.textContent).not.toContain("kept on this device");
    await flushed();
    expect(saidFull()).toBe(1);
  });
});

describe("a throw-away while the store is still opening, over an older kept edit", () => {
  function olderKept() {
    const store = new CountingStore();
    store.epoch = 1;
    store.records.set(BOX, {
      key: BOX,
      generation: { epoch: 1, seq: 1 },
      body: OLDER,
    });
    return opening(store);
  }
  const deletes = (store: CountingStore) =>
    store.calls.filter((k) => k === BOX).length;

  it("Cancel deletes the older edit once the store opens, once", async () => {
    const s = olderKept();
    panel();
    let dialog = openEdit();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(readCardEdit(CARD)).toBeNull();
    await s.open();
    expect(s.store.body(BOX)).toBeUndefined();
    expect(deletes(s.store)).toBe(1);
    expect(s.store.writes).toBe(0);
    expect(readCardEdit(CARD)).toBeNull();
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
    await flushed();
    expect(deletes(s.store)).toBe(1);
  });

  it("words typed back to the card's delete the older edit once the store opens, once", async () => {
    const s = olderKept();
    panel();
    let dialog = openEdit();
    type(dialog, "Something else", "for a moment");
    type(dialog, "An idea", "first words");
    await s.open();
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    expect(s.store.body(BOX)).toBeUndefined();
    expect(deletes(s.store)).toBe(1);
    expect(s.store.writes).toBe(0);
    fireEvent.keyDown(dialog, { key: "Escape" });
    dialog = openEdit();
    expect(shown(dialog)).toEqual(["An idea", "first words"]);
    expect(within(dialog).queryByText(KEPT_WORDS)).toBeNull();
    await flushed();
    expect(deletes(s.store)).toBe(1);
  });

  it("is not carried into another store installed before the first opens", async () => {
    const s = olderKept();
    panel();
    fireEvent.click(within(openEdit()).getByRole("button", { name: "Cancel" }));
    cleanup();
    const next = new CountingStore();
    next.epoch = 1;
    next.records.set(BOX, {
      key: BOX,
      generation: { epoch: 1, seq: 1 },
      body: OLDER,
    });
    installDeviceDrafts(DeviceDrafts.loaded(next, 1));
    await s.open();
    await flushed();
    expect(deletes(next)).toBe(0);
    expect(next.body(BOX)).toEqual(OLDER);
    expect(deletes(s.store)).toBe(0);
  });
});
