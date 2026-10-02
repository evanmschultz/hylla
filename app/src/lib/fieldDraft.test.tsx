// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { stubDraftStorage } from "./fieldDraft.test-support";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError } }));

import {
  clearFieldDraft,
  fieldDraftKey,
  readFieldDraft,
  readFieldDraftsUnder,
  useFieldDraft,
  writeFieldDraft,
} from "./fieldDraft";

let store: Storage;
beforeEach(() => {
  store = stubDraftStorage();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  toastError.mockReset();
});

describe("fieldDraftKey", () => {
  it("keeps two fields apart even where an id holds the separator", () => {
    expect(fieldDraftKey("s", "a:b", "c")).not.toBe(
      fieldDraftKey("s", "a", "b:c"),
    );
    expect(fieldDraftKey("s", "a")).not.toBe(fieldDraftKey("t", "a"));
  });
});

describe("a kept field", () => {
  it("reads back what was written, under the app's own name", () => {
    writeFieldDraft("k", "half an answer");
    expect(readFieldDraft("k")).toBe("half an answer");
    expect(store.key(0)).toBe("hylla:field-draft:k");
    expect(store.length).toBe(1);
  });

  it("keeps nothing for an empty field, and nothing once cleared", () => {
    writeFieldDraft("k", "x");
    writeFieldDraft("k", "");
    expect(store.length).toBe(0);
    writeFieldDraft("k", "x");
    clearFieldDraft("k");
    expect(readFieldDraft("k")).toBe("");
  });
});

describe("readFieldDraftsUnder", () => {
  it("lists each field kept under a name, with the ids that follow it", () => {
    writeFieldDraft(fieldDraftKey("s", "card/k1", "q:1"), "first");
    writeFieldDraft(fieldDraftKey("s", "card/k1", "q2"), "second");
    expect(readFieldDraftsUnder(fieldDraftKey("s", "card/k1"))).toEqual([
      { ids: ["q:1"], text: "first" },
      { ids: ["q2"], text: "second" },
    ]);
  });

  it("leaves out a field whose name only starts the same", () => {
    writeFieldDraft(fieldDraftKey("s", "card/k10", "q1"), "on k10");
    writeFieldDraft(fieldDraftKey("s", "card/k1"), "on k1 itself");
    writeFieldDraft(fieldDraftKey("t", "card/k1", "q1"), "another surface");
    store.setItem(fieldDraftKey("s", "card/k1", "q1"), "not the app's own");
    expect(readFieldDraftsUnder(fieldDraftKey("s", "card/k1"))).toEqual([]);
  });

  // An empty list says nothing is kept; a store that throws has not said so.
  it("says the store could not be read, never that nothing is kept", () => {
    writeFieldDraft(fieldDraftKey("s", "card/k1", "q1"), "typed and kept");
    const key = store.key;
    store.key = () => {
      throw new Error("the store is locked");
    };
    expect(readFieldDraftsUnder(fieldDraftKey("s", "card/k1"))).toBe(null);
    store.key = key;
    store.getItem = () => {
      throw new Error("the store is locked");
    };
    expect(readFieldDraftsUnder(fieldDraftKey("s", "card/k1"))).toBe(null);
  });
});

describe("a device with no store", () => {
  it("reads nothing, and refuses to pretend a write was kept", () => {
    vi.stubGlobal("localStorage", undefined);
    expect(readFieldDraft("k")).toBe("");
    expect(readFieldDraftsUnder("k")).toBe(null);
    expect(() => writeFieldDraft("k", "x")).toThrow(/no local storage/);
  });
});

describe("useFieldDraft", () => {
  it("opens with the kept text, as a relaunch does", () => {
    writeFieldDraft("k", "typed before the app was killed");
    const { result } = renderHook(() => useFieldDraft("k"));
    expect(result.current[0]).toBe("typed before the app was killed");
  });

  it("keeps every change the moment it is made, with no timer to lose", () => {
    const { result, unmount } = renderHook(() => useFieldDraft("k"));
    act(() => result.current[1]("a"));
    expect(readFieldDraft("k")).toBe("a");
    act(() => result.current[1]("ab"));
    // Gone without warning, as a killed app is: the text is already kept.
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

  it("says so, once, when the text cannot be kept, and still holds it on screen", () => {
    store.setItem = () => {
      throw new Error("quota exceeded");
    };
    const { result } = renderHook(() => useFieldDraft("k"));
    act(() => result.current[1]("a"));
    act(() => result.current[1]("ab"));
    expect(result.current[0]).toBe("ab");
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0][0]).toBe(
      "What you type here is not being kept",
    );
    expect(String(toastError.mock.calls[0][1].description)).toContain(
      "quota exceeded",
    );
  });
});
