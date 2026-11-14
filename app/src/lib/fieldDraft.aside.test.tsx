// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DeviceDrafts } from "./deviceDrafts";
import {
  fieldDraftKey,
  fieldPlace,
  installDeviceDrafts,
  startDeviceDrafts,
  useFieldDraft,
} from "./fieldDraft";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";
import { asidesOf } from "./setAside";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError, dismiss: vi.fn() } }));

/** Set to make every aside fail, as a store that cannot take one does. */
const refuse = vi.hoisted(() => ({ aside: false }));
vi.mock("./setAside", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./setAside")>();
  return {
    ...actual,
    setAside: (...args: Parameters<typeof actual.setAside>) => {
      if (refuse.aside) throw new Error("the disk is full");
      return actual.setAside(...args);
    },
  };
});

/**
 * Words typed while this device's drafts were still opening never write over
 * what the store kept for the box: the kept words are set aside first, under
 * the box's card, and stay until the person discards them.
 */

afterEach(() => {
  refuse.aside = false;
  toastError.mockReset();
  cleanup();
  installDeviceDrafts(null);
});

const CARD = "hylla.work@main/card/opening";
const KEY = fieldDraftKey("board-comment", CARD);

/** A store that keeps `kept` for the box, and opens when `open` is called. */
async function opensLater(kept: string): Promise<{
  drafts: DeviceDrafts;
  store: MemoryRecoveryStore;
  open: () => Promise<void>;
}> {
  const store = new MemoryRecoveryStore();
  await store.recoveryWrite({
    key: fieldPlace(KEY).box,
    generation: { epoch: 1, seq: 1 },
    body: { text: kept },
  });
  let answer = (): void => {};
  const answered = new Promise<void>((r) => {
    answer = r;
  });
  const load = store.recoveryLoad.bind(store);
  store.recoveryLoad = async () => {
    await answered;
    return load();
  };
  const drafts = startDeviceDrafts(store, () => null);
  return {
    drafts,
    store,
    open: async () => {
      answer();
      await drafts.load();
    },
  };
}

describe("typed while the drafts were opening", () => {
  it("sets the kept words aside under the card, and keeps the typed ones", async () => {
    const { drafts, store, open } = await opensLater("The long kept body");
    const { result } = renderHook(() => useFieldDraft(KEY));
    act(() => result.current[1]("A new line"));
    await act(open);

    expect(result.current[0]).toBe("A new line");
    expect(
      asidesOf(drafts, CARD)?.map(({ text, from }) => ({ text, from })),
    ).toEqual([{ text: "The long kept body", from: "kept-before-typing" }]);
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace(KEY).box)).toEqual({ text: "A new line" });
  });

  it("sets nothing aside when the typed words are the kept ones", async () => {
    const { drafts, open } = await opensLater("Same words");
    const { result } = renderHook(() => useFieldDraft(KEY));
    act(() => result.current[1]("Same words"));
    await act(open);

    expect(result.current[0]).toBe("Same words");
    expect(asidesOf(drafts, CARD)).toEqual([]);
  });

  it("writes nothing over the kept words when they cannot be set aside, and keeps the typed ones on screen", async () => {
    const { drafts, store, open } = await opensLater("The long kept body");
    const { result } = renderHook(() => useFieldDraft(KEY));
    act(() => result.current[1]("A new line"));
    refuse.aside = true;
    await act(open);

    expect(result.current[0]).toBe("A new line");
    expect(asidesOf(drafts, CARD)).toEqual([]);
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });
    // Said as the words were typed, and still true: they are not kept.
    expect(toastError).toHaveBeenCalledWith(
      "What you type here is not being kept",
      expect.anything(),
    );
    // Kept as unkept: once the aside can be made, the next change of the box
    // keeps them.
    refuse.aside = false;
    act(() => drafts.update(fieldPlace(KEY).box, (was) => was));
    expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual([
      "The long kept body",
    ]);
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace(KEY).box)).toEqual({ text: "A new line" });
  });
});
