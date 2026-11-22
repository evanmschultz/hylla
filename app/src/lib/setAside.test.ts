import type { LinkRequest } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { DeviceDrafts } from "./deviceDrafts";
import { fieldDraftKey, fieldPlace } from "./fieldDraft";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";
import {
  asideOwner,
  asidesOf,
  discardAside,
  setAside,
  setAsideKept,
} from "./setAside";

const CARD = "hylla.work@main/card/aside";
const OTHER = "hylla.work@main/card/other";
const LINK: LinkRequest = { key: "a", target: { kind: "card", id: OTHER } };

function loaded(): { drafts: DeviceDrafts; store: MemoryRecoveryStore } {
  const store = new MemoryRecoveryStore();
  store.epoch = 1;
  return { drafts: DeviceDrafts.loaded(store, 1), store };
}

/** A store whose load has not answered: every box is paused. */
function opening(): DeviceDrafts {
  const store = new MemoryRecoveryStore();
  store.recoveryLoad = () => new Promise(() => {});
  const drafts = new DeviceDrafts(store);
  void drafts.load();
  return drafts;
}

describe("setAside", () => {
  it("keeps the words as a box of their own, listed under their owner until discarded", async () => {
    const { drafts, store } = loaded();
    const key = setAside(drafts, CARD, "The long main body", "board-version");
    setAside(drafts, OTHER, "Another card's words", "box-text");
    expect(key).not.toBe(null);
    expect(asidesOf(drafts, CARD)).toEqual([
      { key, text: "The long main body", from: "board-version" },
    ]);
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(key ?? "")).toEqual({
      text: "The long main body",
      from: "board-version",
    });

    discardAside(drafts, key ?? "");
    expect(asidesOf(drafts, CARD)).toEqual([]);
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(key ?? "")).toBeUndefined();
    expect(asidesOf(drafts, OTHER)).toHaveLength(1);
  });

  it("keeps two asides of one owner apart, oldest first", () => {
    const { drafts } = loaded();
    setAside(drafts, CARD, "first", "box-text");
    setAside(drafts, CARD, "first", "box-text");
    setAside(drafts, CARD, "second", "board-version");
    expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual([
      "first",
      "first",
      "second",
    ]);
  });

  it.each([
    "",
    "  \n",
  ])("keeps editor copy %j through reload without changing board blank handling", async (text) => {
    const { drafts, store } = loaded();
    const owner = "editor//w/note.txt";
    const key = await setAsideKept(
      drafts,
      owner,
      text,
      "box-text",
      "editor-copy",
    );
    expect(key).not.toBeNull();
    expect(await setAsideKept(drafts, CARD, text, "box-text")).toBeNull();
    // Ownership spelling alone must not opt a board caller into editor semantics.
    expect(
      await setAsideKept(drafts, "editor/board-card", text, "box-text"),
    ).toBeNull();
    const reopened = new DeviceDrafts(store);
    await reopened.load();
    expect(asidesOf(reopened, owner, "editor-copy")).toEqual([
      { key, text, from: "box-text" },
    ]);
    expect(asidesOf(reopened, CARD)).toEqual([]);
    expect(asidesOf(reopened, "editor/board-card")).toEqual([]);
  });

  it("sets nothing aside for blank words", () => {
    const { drafts } = loaded();
    expect(setAside(drafts, CARD, "", "box-text")).toBe(null);
    expect(setAside(drafts, CARD, "  \n", "box-text")).toBe(null);
    expect(asidesOf(drafts, CARD)).toEqual([]);
  });

  it("keeps a whole dropped draft: its text, recipients and links", async () => {
    const { drafts, store } = loaded();
    const key = setAside(
      drafts,
      CARD,
      { text: "See [the plan](./ref/a)", to: ["planner", "fe"], links: [LINK] },
      "box-text",
    );
    expect(asidesOf(drafts, CARD)).toEqual([
      {
        key,
        text: "See [the plan](./ref/a)",
        from: "box-text",
        to: ["planner", "fe"],
        links: [LINK],
      },
    ]);
    expect(await drafts.flush()).toEqual([]);
    // Each part as the box's own copy keeps it (`keptRecipients.ts`, `keptLinks.ts`).
    expect(store.body(key ?? "")).toEqual({
      text: "See [the plan](./ref/a)",
      from: "box-text",
      to: JSON.stringify({ names: ["planner", "fe"], seen: null }),
      links: JSON.stringify([LINK]),
    });
  });

  it("keeps links with no text, and nothing for recipients alone", () => {
    const { drafts } = loaded();
    const key = setAside(
      drafts,
      CARD,
      { text: "", to: [], links: [LINK] },
      "box-text",
    );
    expect(key).not.toBe(null);
    expect(
      setAside(drafts, CARD, { text: " ", to: ["planner"] }, "box-text"),
    ).toBe(null);
    expect(asidesOf(drafts, CARD)).toEqual([
      { key, text: "", from: "box-text", links: [LINK] },
    ]);
  });

  it("reads an aside that holds only its text and where it came from", () => {
    const key = `aside/${encodeURIComponent(CARD)}/old`;
    const store = new MemoryRecoveryStore();
    store.epoch = 1;
    const drafts = DeviceDrafts.loaded(store, 1, [
      {
        key,
        generation: { epoch: 1, seq: 1 },
        body: { text: "Kept by an earlier build", from: "board-version" },
      },
    ]);
    expect(asidesOf(drafts, CARD)).toEqual([
      { key, text: "Kept by an earlier build", from: "board-version" },
    ]);
  });

  it("throws, keeping nothing, while the store is opening or none is installed", () => {
    const drafts = opening();
    expect(() => setAside(drafts, CARD, "words", "box-text")).toThrow(
      "still opening",
    );
    expect(() => setAside(null, CARD, "words", "box-text")).toThrow();
  });

  it("cannot list while the store cannot be read, which is not none", () => {
    expect(asidesOf(opening(), CARD)).toBe(null);
    expect(asidesOf(null, CARD)).toBe(null);
  });

  it("goes with every other box when a pairing ends", async () => {
    const { drafts, store } = loaded();
    setAside(drafts, CARD, "set aside", "box-text");
    drafts.update(fieldPlace(fieldDraftKey("board-comment", CARD)).box, () => ({
      text: "typed",
    }));
    expect(await drafts.flush()).toEqual([]);
    expect(store.records.size).toBe(2);
    expect(await drafts.forgetAll()).toEqual([]);
    expect(store.records.size).toBe(0);
    expect(asidesOf(drafts, CARD)).toEqual([]);
  });

  it("is removed at the end of a pairing though this page could not read it at its load", async () => {
    const store = new MemoryRecoveryStore();
    store.epoch = 1;
    const first = DeviceDrafts.loaded(store, 1);
    setAside(first, CARD, "set aside on an earlier launch", "box-text");
    expect(await first.flush()).toEqual([]);
    const later = DeviceDrafts.loaded(store, 2);
    expect(await later.forgetAll()).toEqual([]);
    expect(store.records.size).toBe(0);
  });
});

describe("setAsideKept", () => {
  const isAside = (key: string) => key.startsWith("aside/");
  /** Lets every answer the store gave run on. */
  const settle = () => new Promise((r) => setTimeout(r, 0));

  it("answers only once the store has the words on disk", async () => {
    const { drafts, store } = loaded();
    store.holdIf = isAside;
    let key: string | null | undefined;
    void setAsideKept(drafts, CARD, "Words to keep", "box-text").then((k) => {
      key = k;
    });
    await settle();
    expect(store.heldCount).toBe(1);
    expect(key).toBeUndefined();

    store.answerHeld();
    await settle();
    expect(key).toMatch(/^aside\//);
    expect(store.body(key ?? "")).toEqual({
      text: "Words to keep",
      from: "box-text",
    });
  });

  it("fails when the store fails the write, so the caller drops nothing", async () => {
    const { drafts, store } = loaded();
    store.holdIf = isAside;
    const kept = setAsideKept(drafts, CARD, "Words to keep", "box-text");
    let failed: unknown = null;
    kept.catch((e) => {
      failed = e;
    });
    await settle();
    expect(failed).toBe(null);
    store.answerHeld(new Error("the disk is full"));
    await expect(kept).rejects.toThrow("the disk is full");
  });

  it("lists nothing for words it failed to keep, so a retry keeps one copy", async () => {
    const { drafts, store } = loaded();
    store.holdIf = isAside;
    const kept = setAsideKept(drafts, CARD, "Words to keep", "box-text");
    kept.catch(() => {});
    await settle();
    store.answerHeld(new Error("the disk is full"));
    await expect(kept).rejects.toThrow("the disk is full");
    expect(asidesOf(drafts, CARD)).toEqual([]);

    store.holdIf = null;
    const key = await setAsideKept(drafts, CARD, "Words to keep", "box-text");
    expect(await drafts.flush()).toEqual([]);
    expect(asidesOf(drafts, CARD)).toEqual([
      { key, text: "Words to keep", from: "box-text" },
    ]);
    expect([...store.records.keys()].filter(isAside)).toEqual([key]);
  });

  it("fails when the store keeps a newer copy of the box", async () => {
    const { drafts, store } = loaded();
    store.recoveryWrite = async () => ({
      kind: "stale",
      kept: { epoch: 9, seq: 1 },
    });
    await expect(
      setAsideKept(drafts, CARD, "Words to keep", "box-text"),
    ).rejects.toThrow("newer copy");
  });

  it("fails at once while the store is opening, and answers null for blank words", async () => {
    await expect(
      setAsideKept(opening(), CARD, "words", "box-text"),
    ).rejects.toThrow("still opening");
    await expect(
      setAsideKept(null, CARD, "words", "box-text"),
    ).rejects.toThrow();
    const { drafts } = loaded();
    await expect(setAsideKept(drafts, CARD, "  ", "box-text")).resolves.toBe(
      null,
    );
  });

  it("fails while the store keeps nothing, as after a pairing's end", async () => {
    const { drafts } = loaded();
    await drafts.forgetAll();
    await expect(
      setAsideKept(drafts, CARD, "words", "box-text"),
    ).rejects.toThrow();
  });
});

describe("asideOwner", () => {
  it("is the card for a card's comment and answer boxes, and the box for any other", () => {
    const comment = fieldPlace(fieldDraftKey("board-comment", CARD)).box;
    const answer = fieldPlace(
      fieldDraftKey("board-answer", CARD, "hylla.work@main/question/q"),
    ).box;
    expect(asideOwner(comment)).toBe(CARD);
    expect(asideOwner(answer)).toBe(CARD);
    expect(asideOwner("new-card")).toBe("new-card");
    expect(asideOwner(fieldPlace("k").box)).toBe("field/k");
  });
});
