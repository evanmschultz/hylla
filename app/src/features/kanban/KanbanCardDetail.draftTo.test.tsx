// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import { installDeviceDrafts } from "@/lib/fieldDraft";
import {
  installUnopenedDrafts,
  MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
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
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { commentToKey, keepRecipients, readKept } from "./keptRecipients";
import { openPinnedBox } from "./pinnedBox.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A comment draft another device left names whom it goes to. Once the box
 * shows its words, a Send carries its recipients, never the card's own.
 */

// React says so when one part sets another's state while it draws.
let said: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
  stubDraftStorage();
  said = vi.spyOn(console, "error");
});
afterEach(() => {
  const midDraw = said.mock.calls.filter((c: unknown[]) =>
    String(c[0]).includes("while rendering a different component"),
  );
  said.mockRestore();
  expect(midDraw).toEqual([]);
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/draft-to";
const ME = "developer";
const ORCH = "orchestrator";
const PICKED = ["planner", "builder"];
const WORDS = "Begun on the phone";

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Draft recipients",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: ORCH,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [{ id: "c-planner", author: "planner", body: "Planned it." }],
    questions: [],
    outcomes: [],
    writers: [ORCH, "planner"],
    to: [],
  };
}

function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

const form = () => screen.getByTestId("kanban-comment-form");
const box = () => within(form()).getByRole("textbox") as HTMLTextAreaElement;

/** The names on the comment box's chips, in order. */
function chips(): string[] {
  const to = within(form()).getByRole("group", { name: "To" });
  return [...to.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

/** This device's drafts still opening; the returned call lets them open. */
function opening(store = new MemoryRecoveryStore()): () => Promise<void> {
  let answer = (): void => {};
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = () =>
    new Promise((r) => {
      answer = () => r(load());
    });
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  const loaded = drafts.load();
  return async () => {
    await act(async () => {
      answer();
      await loaded;
    });
  };
}

/** A store that keeps `names` as the card's comment To from an earlier run. */
async function storeKeeping(names: string[]): Promise<MemoryRecoveryStore> {
  const store = new MemoryRecoveryStore();
  const earlier = new DeviceDrafts(store);
  installDeviceDrafts(earlier);
  await earlier.load();
  keepRecipients(commentToKey(CARD), names, null);
  await earlier.flush();
  return store;
}

/**
 * This device's drafts did not open; the returned call tries again, as the
 * notice's "Try again" does, and they open.
 */
async function unopened(): Promise<() => Promise<void>> {
  const store = new MemoryRecoveryStore();
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = () =>
    Promise.reject(new Error("the disk is unreadable"));
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  await drafts.load();
  store.recoveryLoad = load;
  return async () => {
    await act(async () => {
      await drafts.retry();
    });
  };
}

/** Takes `name` off the box's To and puts `add` on, as the person does. */
async function pickByHand(off: string, add: string): Promise<void> {
  fireEvent.click(
    within(form()).getByRole("button", { name: `Remove ${off}` }),
  );
  fireEvent.keyDown(
    within(form()).getByRole("button", { name: "Add recipient" }),
    { key: "Enter" },
  );
  fireEvent.click(
    within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
      name: add,
    }),
  );
  fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
}

async function send(): Promise<void> {
  await act(async () => {
    fireEvent.click(
      within(form()).getByRole("button", { name: "Send comment" }),
    );
  });
}

/**
 * The card open, the board holding a draft of `WORDS` to `PICKED`, or none.
 * Returns whom each send went to, and how often the board's draft was read.
 */
function opened(withDraft = true) {
  const board = new DraftBoard();
  if (withDraft) board.put({ card_id: CARD }, WORDS, PICKED);
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  });
  const page = (shown: KanbanFreeCard) => (
    <>
      <Watch client={d.client} />
      <KanbanCardDetail
        card={shown}
        person={ME}
        recipientsDefault={[ORCH]}
        participants={[ORCH, ...PICKED, ME]}
        client={d.client}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />
    </>
  );
  const view = render(page(card()));
  openPinnedBox();
  const sentTo = () =>
    d
      .calls("hylla_card_comment")
      .map((c) => (c.request as { to: string[] }).to);
  sentTo.reads = () => d.calls("hylla_draft_get").length;
  /** The words of each send. */
  sentTo.texts = () =>
    d
      .calls("hylla_card_comment")
      .map((c) => (c.request as { text: string }).text);
  /** Opens `shown` in the same panel, as picking another card does. */
  sentTo.show = (shown: KanbanFreeCard) => {
    view.rerender(page(shown));
    openPinnedBox();
  };
  return sentTo;
}

/** Sends the box once the draft's words show, and says whom it went to. */
async function sendOnceShown(sentTo: () => string[][]): Promise<string[][]> {
  await waitFor(() => expect(box().value).toBe(WORDS));
  await send();
  await waitFor(() => expect(sentTo()).toHaveLength(1));
  return sentTo();
}

/** Lets the store open, and waits for the box to read the board again. */
async function openStore(
  open: () => Promise<void>,
  sentTo: ReturnType<typeof opened>,
): Promise<void> {
  const before = sentTo.reads();
  await open();
  await waitFor(() => expect(sentTo.reads()).toBeGreaterThan(before));
  await act(async () => {});
}

for (const build of ["desktop", "phone"] as const) {
  describe(`a board draft's recipients (${build})`, () => {
    beforeEach(() => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
    });

    it("this device's drafts open: Send carries the draft's To", async () => {
      expect(await sendOnceShown(opened())).toEqual([PICKED]);
    });

    it("this device's drafts still opening: Send carries the draft's To", async () => {
      // The page starts opening its store as it loads; a card opened at once
      // reads the board's draft before that store answers.
      const open = opening();
      const sent = await sendOnceShown(opened());
      await open();
      expect(sent).toEqual([PICKED]);
    });

    it("this device's drafts did not open: Send carries the draft's To", async () => {
      await installUnopenedDrafts("the disk is unreadable");
      expect(await sendOnceShown(opened())).toEqual([PICKED]);
    });

    it("this device's drafts open after the draft shows: its To stays", async () => {
      const open = opening();
      const sentTo = opened();
      await waitFor(() => expect(box().value).toBe(WORDS));
      expect(chips()).toEqual(PICKED);
      await openStore(open, sentTo);
      await waitFor(() => expect(box().value).toBe(WORDS));
      expect(chips()).toEqual(PICKED);
      expect(await sendOnceShown(sentTo)).toEqual([PICKED]);
    });

    it("this device's drafts did not open, then do: the draft and its To show", async () => {
      const open = await unopened();
      const sentTo = opened();
      await waitFor(() => expect(box().value).toBe(WORDS));
      await openStore(open, sentTo);
      await waitFor(() => expect(box().value).toBe(WORDS));
      expect(chips()).toEqual(PICKED);
      expect(await sendOnceShown(sentTo)).toEqual([PICKED]);
    });
  });

  describe(`words typed over a board draft (${build})`, () => {
    beforeEach(() => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
    });

    const MORE = `${WORDS}, and more`;

    /** Sends what the box holds; whom and what each send carried. */
    async function sendTyped(sentTo: ReturnType<typeof opened>) {
      expect(box().value).toBe(MORE);
      await send();
      await waitFor(() => expect(sentTo()).toHaveLength(1));
      return { to: sentTo(), texts: sentTo.texts() };
    }

    it("this device's drafts open: the draft's To goes with the typed words", async () => {
      const sentTo = opened();
      await waitFor(() => expect(box().value).toBe(WORDS));
      fireEvent.change(box(), { target: { value: MORE } });
      expect(chips()).toEqual(PICKED);
      expect(await sendTyped(sentTo)).toEqual({ to: [PICKED], texts: [MORE] });
    });

    const paused = [
      ["still opening", async () => opening()],
      ["did not open", unopened],
    ] as const;
    for (const [state, pause] of paused) {
      it(`this device's drafts ${state}, then open: the draft's To stays with the typed words`, async () => {
        const open = await pause();
        const sentTo = opened();
        await waitFor(() => expect(box().value).toBe(WORDS));
        expect(chips()).toEqual(PICKED);
        fireEvent.change(box(), { target: { value: MORE } });
        await openStore(open, sentTo);
        expect(chips()).toEqual(PICKED);
        expect(await sendTyped(sentTo)).toEqual({
          to: [PICKED],
          texts: [MORE],
        });
      });
    }
  });

  describe(`a To set while this device's drafts open (${build})`, () => {
    beforeEach(() => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
    });

    async function typed(): Promise<ReturnType<typeof opened>> {
      const sentTo = opened(false);
      await waitFor(() => expect(sentTo.reads()).toBe(1));
      fireEvent.change(box(), { target: { value: WORDS } });
      return sentTo;
    }

    it("a recipient picked by hand shows and is what Send carries", async () => {
      opening();
      const sentTo = await typed();
      await pickByHand(ORCH, "builder");
      expect(chips()).toEqual(["builder"]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder"]]);
    });

    it("Respond addresses the box to the comment's author", async () => {
      opening();
      const sentTo = await typed();
      fireEvent.click(
        screen.getByRole("button", { name: "Respond to planner" }),
      );
      expect(chips()).toEqual(["planner"]);
      expect(await sendOnceShown(sentTo)).toEqual([["planner"]]);
    });

    it("Respond all addresses the box to everyone else who wrote", async () => {
      opening();
      const sentTo = await typed();
      fireEvent.click(
        screen.getByRole("button", { name: `Respond all: ${ORCH}, planner` }),
      );
      expect(chips()).toEqual([ORCH, "planner"]);
      expect(await sendOnceShown(sentTo)).toEqual([[ORCH, "planner"]]);
    });

    it("a hand pick stays once the drafts open", async () => {
      const open = opening();
      const sentTo = await typed();
      await pickByHand(ORCH, "builder");
      await openStore(open, sentTo);
      expect(chips()).toEqual(["builder"]);
      // Kept now, so the card opened again keeps it too.
      expect(readKept(commentToKey(CARD))?.names).toEqual(["builder"]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder"]]);
    });

    // The store holds a To from an earlier run. The default shown before it
    // opens was no pick of the person's, so typing takes the kept To away
    // from nobody: it shows once read, and is what is sent.
    it("words typed before the drafts open take no To kept from before away", async () => {
      const open = opening(await storeKeeping(["builder"]));
      const sentTo = await typed();
      expect(chips()).toEqual([ORCH]);
      await openStore(open, sentTo);
      expect(box().value).toBe(WORDS);
      await waitFor(() => expect(chips()).toEqual(["builder"]));
      expect(readKept(commentToKey(CARD))?.names).toEqual(["builder"]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder"]]);
    });

    // Nothing typed: the To kept from the earlier run shows once it is read.
    it("with nothing typed, the To kept from before shows once the drafts open", async () => {
      const open = opening(await storeKeeping(["builder"]));
      const sentTo = opened(false);
      await waitFor(() => expect(sentTo.reads()).toBe(1));
      expect(chips()).toEqual([ORCH]);
      await openStore(open, sentTo);
      await waitFor(() => expect(chips()).toEqual(["builder"]));
    });

    it("a hand pick stays with its card: another card shows its own", async () => {
      opening();
      const sentTo = await typed();
      await pickByHand(ORCH, "builder");
      sentTo.show({ ...card(), id: `${CARD}-other`, title: "Another" });
      await waitFor(() => expect(chips()).toEqual([ORCH]));
      sentTo.show(card());
      await waitFor(() => expect(chips()).toEqual(["builder"]));
    });

    it("a hand pick on a card left while the drafts open is kept on return", async () => {
      const open = opening();
      const sentTo = await typed();
      await pickByHand(ORCH, "builder");
      sentTo.show({ ...card(), id: `${CARD}-other`, title: "Another" });
      await open();
      await waitFor(() => expect(chips()).toEqual([ORCH]));
      // Kept as the drafts open, though its card is not shown.
      expect(readKept(commentToKey(CARD))?.names).toEqual(["builder"]);
      sentTo.show(card());
      await waitFor(() => expect(chips()).toEqual(["builder"]));
      expect(readKept(commentToKey(CARD))?.names).toEqual(["builder"]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder"]]);
    });

    it("a hand pick over a board draft is what Send carries", async () => {
      opening();
      const sentTo = opened();
      await waitFor(() => expect(box().value).toBe(WORDS));
      await pickByHand("planner", ORCH);
      expect(chips()).toEqual(["builder", ORCH]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder", ORCH]]);
    });

    // Rare: once the store opens, the box reads the board's copy again and
    // takes its words and To over the pick, as nothing of the box was kept
    // meanwhile. What shows is what Send carries. Declared skip:
    // turn back on and fix once the feature is built; card
    // edge-a-recipient-picked-over-a-board-draft-while-the-draft-store-is-closed-is-lost-when-it-opens-2026-11-15
    it.skip("a hand pick over a board draft stays once the drafts open", async () => {
      const open = opening();
      const sentTo = opened();
      await waitFor(() => expect(box().value).toBe(WORDS));
      await pickByHand("planner", ORCH);
      expect(chips()).toEqual(["builder", ORCH]);
      await openStore(open, sentTo);
      await waitFor(() => expect(box().value).toBe(WORDS));
      expect(chips()).toEqual(["builder", ORCH]);
      expect(await sendOnceShown(sentTo)).toEqual([["builder", ORCH]]);
    });
  });
}
