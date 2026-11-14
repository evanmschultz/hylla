// @vitest-environment jsdom

import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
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
    setAsideKept: (...args: Parameters<typeof actual.setAsideKept>) =>
      refuse.aside
        ? Promise.reject(new Error("the disk is full"))
        : actual.setAsideKept(...args),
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
    // Written once the aside is on disk, which the store answers in turn.
    await waitFor(() =>
      expect(store.body(fieldPlace(KEY).box)).toEqual({ text: "A new line" }),
    );
    expect(await drafts.flush()).toEqual([]);
  });

  // Nothing else may change the box, so typing on is what tries again.
  it("tries again as the person types on, once the kept words can be set aside", async () => {
    const { drafts, store, open } = await opensLater("The long kept body");
    const { result } = renderHook(() => useFieldDraft(KEY));
    act(() => result.current[1]("A new line"));
    refuse.aside = true;
    await act(open);
    refuse.aside = false;
    act(() => result.current[1]("A new line, and more"));

    expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual([
      "The long kept body",
    ]);
    await waitFor(() =>
      expect(store.body(fieldPlace(KEY).box)).toEqual({
        text: "A new line, and more",
      }),
    );
    expect(result.current[0]).toBe("A new line, and more");
    expect(await drafts.flush()).toEqual([]);
  });
});

describe("typed while opening, the kept words' aside on its way", () => {
  const isAside = (key: string) => key.startsWith("aside/");
  const settle = () => act(() => new Promise((r) => setTimeout(r, 0)));

  async function typedWhileOpening() {
    const s = await opensLater("The long kept body");
    s.store.holdIf = isAside;
    const writes = vi.spyOn(s.store, "recoveryWrite");
    const hook = renderHook(() => useFieldDraft(KEY));
    act(() => hook.result.current[1]("A new line"));
    await act(s.open);
    await settle();
    return { ...s, writes, result: hook.result };
  }

  it("writes nothing over the kept words until the aside is on disk, then writes the newest typed words", async () => {
    const { drafts, store, writes, result } = await typedWhileOpening();
    expect(store.heldCount).toBe(1);
    expect(result.current[0]).toBe("A new line");
    expect(drafts.read(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });
    // Typed on meanwhile: those words wait too, and no second aside is made.
    act(() => result.current[1]("A new line, and more"));
    await settle();
    expect(store.heldCount).toBe(1);
    expect(drafts.read(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });

    await act(async () => store.answerHeld());
    await waitFor(() =>
      expect(store.body(fieldPlace(KEY).box)).toEqual({
        text: "A new line, and more",
      }),
    );
    expect(result.current[0]).toBe("A new line, and more");
    expect(
      asidesOf(drafts, CARD)?.map(({ text, from }) => ({ text, from })),
    ).toEqual([{ text: "The long kept body", from: "kept-before-typing" }]);
    expect(await drafts.flush()).toEqual([]);
    // One aside, one write of the box: no listener wrote in a loop.
    expect(writes).toHaveBeenCalledTimes(2);
  });

  it("writes nothing over the kept words when the aside's write fails, and says the typed words are not kept", async () => {
    const { drafts, store, result } = await typedWhileOpening();
    await act(async () => store.answerHeld(new Error("the disk is full")));
    await settle();
    expect(result.current[0]).toBe("A new line");
    expect(drafts.read(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });
    expect(store.body(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });
    expect(toastError).toHaveBeenCalledWith(
      "What you type here is not being kept",
      expect.anything(),
    );
  });

  describe("the field moves to another box before the aside is on disk", () => {
    const OTHER = "hylla.work@main/card/other";
    const KEY_B = fieldDraftKey("board-comment", OTHER);
    const boxA = fieldPlace(KEY).box;
    const boxB = fieldPlace(KEY_B).box;

    /** Typed "A typed" while opening, the aside of "A kept" held, then moved to B and typed "B typed". */
    async function movedToB() {
      const s = await opensLater("A kept");
      s.store.holdIf = isAside;
      const writes = vi.spyOn(s.store, "recoveryWrite");
      const hook = renderHook(({ k }) => useFieldDraft(k), {
        initialProps: { k: KEY },
      });
      act(() => hook.result.current[1]("A typed"));
      await act(s.open);
      await settle();
      expect(s.store.heldCount).toBe(1);
      hook.rerender({ k: KEY_B });
      act(() => hook.result.current[1]("B typed"));
      return { ...s, writes, hook };
    }

    it("writes B's words at once, and A's once A's aside is on disk", async () => {
      const { drafts, store, writes, hook } = await movedToB();
      expect(hook.result.current[0]).toBe("B typed");
      expect(drafts.read(boxB)).toEqual({ text: "B typed" });
      expect(drafts.read(boxA)).toEqual({ text: "A kept" });

      await act(async () => store.answerHeld());
      await waitFor(() =>
        expect(store.body(boxA)).toEqual({ text: "A typed" }),
      );
      expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual(["A kept"]);
      expect(await drafts.flush()).toEqual([]);
      expect(store.body(boxB)).toEqual({ text: "B typed" });
      expect(hook.result.current[0]).toBe("B typed");
      // One aside, one write of each box: nothing wrote in a loop.
      expect(writes).toHaveBeenCalledTimes(3);
    });

    it("writes A's words once A's aside is on disk, though the field is gone", async () => {
      const { drafts, store, hook } = await movedToB();
      hook.unmount();
      await act(async () => store.answerHeld());
      await waitFor(() =>
        expect(store.body(boxA)).toEqual({ text: "A typed" }),
      );
      expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual(["A kept"]);
      expect(await drafts.flush()).toEqual([]);
      expect(store.body(boxB)).toEqual({ text: "B typed" });
    });

    it("writes nothing over A's kept words when A's aside fails, says so once, and keeps B", async () => {
      const { drafts, store, hook } = await movedToB();
      await act(async () => store.answerHeld(new Error("the disk is full")));
      await settle();
      expect(drafts.read(boxA)).toEqual({ text: "A kept" });
      // Only the failed aside is not on disk.
      expect((await drafts.flush()).every((k) => k.startsWith("aside/"))).toBe(
        true,
      );
      expect(store.body(boxA)).toEqual({ text: "A kept" });
      expect(store.body(boxB)).toEqual({ text: "B typed" });
      expect(hook.result.current[0]).toBe("B typed");
      expect(
        toastError.mock.calls.filter(
          ([title]) => title === "What you type here is not being kept",
        ),
      ).toHaveLength(1);
      // A's typed words still wait: the next change of A's box keeps them.
      store.holdIf = null;
      act(() => drafts.update(boxA, (was) => was));
      await waitFor(() =>
        expect(store.body(boxA)).toEqual({ text: "A typed" }),
      );
      expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toContain("A kept");
    });
  });

  it("clears the box for a send only once the kept words are on disk", async () => {
    const { drafts, store, result } = await typedWhileOpening();
    act(() => {
      result.current[2]();
      result.current[1]("");
    });
    await settle();
    expect(drafts.read(fieldPlace(KEY).box)).toEqual({
      text: "The long kept body",
    });
    await act(async () => store.answerHeld());
    await waitFor(() =>
      expect(store.body(fieldPlace(KEY).box)).toBeUndefined(),
    );
    expect(asidesOf(drafts, CARD)?.map((a) => a.text)).toEqual([
      "The long kept body",
    ]);
  });
});
