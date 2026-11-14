// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DeviceDrafts } from "./deviceDrafts";
import {
  MemoryRecoveryStore,
  stubDraftStorage,
} from "./fieldDraft.test-support";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError } }));

import {
  clearFieldDraft,
  deviceDrafts,
  fieldDraftKey,
  fieldPlace,
  installDeviceDrafts,
  readFieldDraft,
  readFieldDraftsUnder,
  useFieldDraft,
  writeFieldDraft,
  writeFieldDrafts,
} from "./fieldDraft";

let recovery: MemoryRecoveryStore;
beforeEach(() => {
  recovery = stubDraftStorage().recovery;
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  toastError.mockReset();
  installDeviceDrafts(null);
});

describe("fieldDraftKey", () => {
  it("keeps two fields apart even where an id holds the separator", () => {
    expect(fieldDraftKey("s", "a:b", "c")).not.toBe(
      fieldDraftKey("s", "a", "b:c"),
    );
    expect(fieldDraftKey("s", "a")).not.toBe(fieldDraftKey("t", "a"));
  });
});

describe("fieldPlace", () => {
  it("puts every field of one box in that one box", () => {
    const card = "hylla.work@main/card/c1";
    const text = fieldDraftKey("board-comment", card);
    const box = fieldPlace(text).box;
    expect(fieldPlace(fieldDraftKey("board-comment-to", card))).toEqual({
      box,
      part: "to",
    });
    expect(fieldPlace(fieldDraftKey("board-links", text))).toEqual({
      box,
      part: "links",
    });
    const answer = fieldDraftKey("board-answer", card, "q1");
    expect(fieldPlace(fieldDraftKey("board-answer-to", card, "q1")).box).toBe(
      fieldPlace(answer).box,
    );
    expect(fieldPlace(answer).box).not.toBe(box);
    const details = fieldDraftKey("board-new-card", "details");
    for (const part of ["title", "to"]) {
      expect(fieldPlace(fieldDraftKey("board-new-card", part)).box).toBe(
        fieldPlace(details).box,
      );
    }
    expect(fieldPlace(fieldDraftKey("board-links", details)).box).toBe(
      fieldPlace(details).box,
    );
    // A card's edit is one box of its own: its title, text and the card it
    // was typed over are kept together.
    const edit = `card-edit/${encodeURIComponent(card)}`;
    for (const part of ["title", "body", "begun"]) {
      expect(fieldPlace(fieldDraftKey("board-card-edit", card, part))).toEqual({
        box: edit,
        part,
      });
    }
  });
});

describe("a kept field", () => {
  it("reads back what was written, and the store keeps it once it answers", async () => {
    writeFieldDraft("k", "half an answer");
    expect(readFieldDraft("k")).toBe("half an answer");
    expect(await deviceDrafts().flush()).toEqual([]);
    expect(recovery.body(fieldPlace("k").box)).toEqual({
      text: "half an answer",
    });
  });

  it("keeps nothing for an empty field, and nothing once cleared", async () => {
    writeFieldDraft("k", "x");
    writeFieldDraft("k", "");
    await deviceDrafts().flush();
    expect(recovery.records.size).toBe(0);
    writeFieldDraft("k", "x");
    clearFieldDraft("k");
    await deviceDrafts().flush();
    expect(readFieldDraft("k")).toBe("");
    expect(recovery.records.size).toBe(0);
  });

  it("keeps a joined edit as one change of its box", async () => {
    const card = "c1";
    const text = fieldDraftKey("board-comment", card);
    writeFieldDrafts([
      [text, "see [Card](./ref/r1)"],
      [fieldDraftKey("board-links", text), '[{"key":"r1"}]'],
    ]);
    await deviceDrafts().flush();
    expect(recovery.records.get(fieldPlace(text).box)?.generation.seq).toBe(1);
    expect(() =>
      writeFieldDrafts([
        [text, "a"],
        [fieldDraftKey("board-comment", "other"), "b"],
      ]),
    ).toThrow(/more than one box/);
  });
});

describe("readFieldDraftsUnder", () => {
  it("lists each answer kept on a card, with the question that follows it", () => {
    writeFieldDraft(fieldDraftKey("board-answer", "card/k1", "q:1"), "first");
    writeFieldDraft(fieldDraftKey("board-answer", "card/k1", "q2"), "second");
    writeFieldDraft(fieldDraftKey("board-answer", "card/k10", "q1"), "on k10");
    expect(
      readFieldDraftsUnder(fieldDraftKey("board-answer", "card/k1"))?.sort(
        (a, b) => a.text.localeCompare(b.text),
      ),
    ).toEqual([
      { ids: ["q:1"], text: "first" },
      { ids: ["q2"], text: "second" },
    ]);
  });

  // An empty list says nothing is kept; a store still opening has not said so.
  it("says it cannot tell while the store is opening, never that nothing is kept", () => {
    installDeviceDrafts(new DeviceDrafts(new MemoryRecoveryStore()));
    expect(readFieldDraftsUnder(fieldDraftKey("board-answer", "card/k1"))).toBe(
      null,
    );
  });
});

describe("a page with no store", () => {
  it("reads nothing, and refuses to pretend a write was kept", () => {
    installDeviceDrafts(null);
    expect(readFieldDraft("k")).toBe("");
    expect(readFieldDraftsUnder("k")).toBe(null);
    expect(() => writeFieldDraft("k", "x")).toThrow(/not installed/);
  });
});

describe("useFieldDraft", () => {
  it("opens with the kept text, as a relaunch does", () => {
    writeFieldDraft("k", "typed before the app was killed");
    const { result } = renderHook(() => useFieldDraft("k"));
    expect(result.current[0]).toBe("typed before the app was killed");
  });

  it("shows the kept text once a store still opening answers", async () => {
    const store = new MemoryRecoveryStore();
    await store.recoveryWrite({
      key: fieldPlace("k").box,
      generation: { epoch: 1, seq: 1 },
      body: { text: "kept from before" },
    });
    const drafts = new DeviceDrafts(store);
    installDeviceDrafts(drafts);
    const { result } = renderHook(() => useFieldDraft("k"));
    expect(result.current[0]).toBe("");
    await act(() => drafts.load());
    expect(result.current[0]).toBe("kept from before");
  });

  it("keeps every change the moment it is made, with no timer to lose", () => {
    const { result, unmount } = renderHook(() => useFieldDraft("k"));
    act(() => result.current[1]("a"));
    expect(readFieldDraft("k")).toBe("a");
    act(() => result.current[1]("ab"));
    unmount();
    expect(readFieldDraft("k")).toBe("ab");
  });

  it("drops the kept text only when told it was sent", () => {
    const { result, unmount } = renderHook(() => useFieldDraft("k"));
    act(() => result.current[1]("ab"));
    unmount();
    const again = renderHook(() => useFieldDraft("k"));
    expect(again.result.current[0]).toBe("ab");
    act(() => again.result.current[2]());
    expect(readFieldDraft("k")).toBe("");
  });

  it("shows another field's own text when its key changes", () => {
    writeFieldDraft("one", "first");
    writeFieldDraft("two", "second");
    const { result, rerender } = renderHook(({ k }) => useFieldDraft(k), {
      initialProps: { k: "one" },
    });
    expect(result.current[0]).toBe("first");
    rerender({ k: "two" });
    expect(result.current[0]).toBe("second");
  });

  it("says so, once, when the text cannot be kept, and still holds it on screen", async () => {
    recovery.failWith = new Error("disk full");
    const { result } = renderHook(() => useFieldDraft("k"));
    act(() => result.current[1]("a"));
    act(() => result.current[1]("ab"));
    await act(() => deviceDrafts().flush());
    expect(result.current[0]).toBe("ab");
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0][0]).toBe(
      "What you type here is not being kept",
    );
    expect(String(toastError.mock.calls[0][1].description)).toContain(
      "disk full",
    );
  });
});
