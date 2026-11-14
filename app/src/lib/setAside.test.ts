import { describe, expect, it } from "vitest";
import { DeviceDrafts } from "./deviceDrafts";
import { fieldDraftKey, fieldPlace } from "./fieldDraft";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";
import { asideOwner, asidesOf, discardAside, setAside } from "./setAside";

const CARD = "hylla.work@main/card/aside";
const OTHER = "hylla.work@main/card/other";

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

  it("sets nothing aside for blank words", () => {
    const { drafts } = loaded();
    expect(setAside(drafts, CARD, "", "box-text")).toBe(null);
    expect(setAside(drafts, CARD, "  \n", "box-text")).toBe(null);
    expect(asidesOf(drafts, CARD)).toEqual([]);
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
